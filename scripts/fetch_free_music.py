#!/usr/bin/env python3
"""Download a small set of openly licensed music from the Internet Archive.

Contributors without a music collection need audio to try Overtone against.
This picks individual tracks (not whole albums) from Creative Commons and
public-domain netlabel releases, verifies each download against the checksum
the Archive publishes, and records the title, artist, licence, and source URL
of every track in `manifest.json`.

It only ever adds files. It never overwrites or deletes anything: a file that
already exists at a destination path is left alone and skipped, downloads go
through a temporary file and are linked into place only if the name is free,
and it refuses to write inside the folders AGENTS.md protects (~/Music and the
DJ software databases). Rerunning is safe and only fetches what is missing.

By default it keeps to licences that allow adaptations (no NoDerivatives),
because Overtone's tagging, convert, and repair features modify files.

Usage, from the repository root:

    uv run --directory scripts --locked python fetch_free_music.py --dry-run
    uv run --directory scripts --locked python fetch_free_music.py --count 40

The default destination is `local/free-music/internet-archive/`, which Git
ignores. See engineering/scripts.md.
"""

from __future__ import annotations

import argparse
import hashlib
import itertools
import json
import os
import re
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path, PurePosixPath
from typing import Any, BinaryIO, Protocol

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_DEST = REPO_ROOT / "local" / "free-music" / "internet-archive"
MANIFEST_NAME = "manifest.json"

# Identifies the tool to the Archive without naming any person.
USER_AGENT = (
    "overtone-dev-fixtures/1.0 (open-source DJ library; development test audio)"
)

DEFAULT_SUBJECTS = (
    "techno",
    "house",
    "electro",
    "breakbeat",
    "drum and bass",
    "dub",
    "downtempo",
    "ambient",
    "idm",
    "experimental",
)
DEFAULT_LICENSES = ("by", "by-sa", "by-nc", "by-nc-sa", "cc0", "public-domain")
ALL_LICENSES = (*DEFAULT_LICENSES, "by-nd", "by-nc-nd")

# The Archive's file `format` labels for each format this script accepts.
FORMAT_LABELS = {
    "flac": frozenset({"Flac"}),
    "mp3": frozenset({"MP3", "VBR MP3"}),
}

MIN_SECONDS = 90.0
MAX_SECONDS = 15 * 60.0
MIN_BYTES = 1_000_000


class Archive(Protocol):
    """The three things this script asks of the Internet Archive."""

    def search(self, query: str, rows: int) -> list[str]: ...

    def metadata(self, identifier: str) -> dict[str, Any]: ...

    def download(self, url: str, out: BinaryIO) -> None: ...


class HttpArchive:
    """The live Archive, reached through its documented search, metadata, and download URLs."""

    def __init__(self, delay: float = 1.0, retries: int = 4) -> None:
        self.delay = delay
        self.retries = retries

    def _open(self, url: str) -> Any:
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        for attempt in range(self.retries + 1):
            try:
                return urllib.request.urlopen(request, timeout=60)
            except urllib.error.HTTPError as error:
                retryable = error.code == 429 or error.code >= 500
                if not retryable or attempt == self.retries:
                    raise
                wait = float(error.headers.get("Retry-After") or 0) or 2.0 ** (
                    attempt + 1
                )
            except urllib.error.URLError:
                if attempt == self.retries:
                    raise
                wait = 2.0 ** (attempt + 1)
            time.sleep(wait)
        raise RuntimeError("unreachable")

    def search(self, query: str, rows: int) -> list[str]:
        params = urllib.parse.urlencode(
            [
                ("q", query),
                ("fl[]", "identifier"),
                ("sort[]", "downloads desc"),
                ("rows", str(rows)),
                ("output", "json"),
            ]
        )
        with self._open(f"https://archive.org/advancedsearch.php?{params}") as response:
            payload = json.load(response)
        return [str(doc["identifier"]) for doc in payload["response"]["docs"]]

    def metadata(self, identifier: str) -> dict[str, Any]:
        url = f"https://archive.org/metadata/{urllib.parse.quote(identifier, safe='')}"
        with self._open(url) as response:
            payload = json.load(response)
        if not isinstance(payload, dict):
            return {}
        return payload

    def download(self, url: str, out: BinaryIO) -> None:
        with self._open(url) as response:
            while chunk := response.read(1 << 20):
                out.write(chunk)


@dataclass(frozen=True)
class Candidate:
    identifier: str
    name: str
    format: str
    size: int
    md5: str
    length: float | None
    title: str
    artist: str
    album: str
    license_url: str
    license: str

    @property
    def source_url(self) -> str:
        quoted = urllib.parse.quote(self.name)
        return f"https://archive.org/download/{urllib.parse.quote(self.identifier)}/{quoted}"

    @property
    def item_url(self) -> str:
        return f"https://archive.org/details/{urllib.parse.quote(self.identifier)}"


def first_text(value: object) -> str:
    """Archive fields are a string or a list of strings; return the first as text."""
    if isinstance(value, list):
        value = value[0] if value else ""
    return "" if value is None else str(value).strip()


def parse_length(value: object) -> float | None:
    """Parse a file length given as seconds or as `m:ss` or `h:mm:ss`."""
    text = first_text(value)
    if not text:
        return None
    try:
        if ":" in text:
            seconds = 0.0
            for part in text.split(":"):
                seconds = seconds * 60 + float(part)
            return seconds
        return float(text)
    except ValueError:
        return None


def license_code(url: str) -> str | None:
    """Reduce a Creative Commons URL to a short code, or None if it is not one."""
    if "creativecommons.org/publicdomain/zero/" in url:
        return "cc0"
    if "creativecommons.org/publicdomain/" in url:
        return "public-domain"
    match = re.search(r"creativecommons\.org/licenses/([a-z-]+)/", url)
    if match is None:
        return None
    code = match.group(1)
    if code == "publicdomain":
        return "public-domain"
    return code if code in ALL_LICENSES else None


def safe_name(name: str) -> str | None:
    """A single safe file name from an Archive file path, or None if nothing usable is left."""
    base = PurePosixPath(name.replace("\\", "/")).name
    base = re.sub(r"[\x00-\x1f/:]", "_", base).strip().lstrip(".")
    if not base or len(base.encode()) > 200:
        return None
    return base


def build_query(
    subjects: Sequence[str], collection: str, formats: Sequence[str]
) -> str:
    subject_clause = " OR ".join(f'subject:("{subject}")' for subject in subjects)
    clauses = [
        f"collection:({collection})",
        "mediatype:(audio)",
        "licenseurl:(*creativecommons.org*)",
        f"({subject_clause})",
    ]
    if "flac" in formats and "mp3" not in formats:
        clauses.append("format:(Flac)")
    return " AND ".join(clauses)


def select_files(
    identifier: str,
    meta: dict[str, Any],
    formats: Sequence[str],
    allowed_licenses: Sequence[str],
    max_file_bytes: int,
) -> list[Candidate]:
    """The tracks of one item that fit the format, licence, size, and length limits."""
    item = meta.get("metadata")
    files = meta.get("files")
    if not isinstance(item, dict) or not isinstance(files, list) or meta.get("is_dark"):
        return []
    license_url = first_text(item.get("licenseurl"))
    code = license_code(license_url)
    if code is None or code not in allowed_licenses:
        return []
    labels = {label for fmt in formats for label in FORMAT_LABELS[fmt]}
    artist = first_text(item.get("creator"))
    album = first_text(item.get("title"))
    candidates = []
    for entry in files:
        if not isinstance(entry, dict):
            continue
        fmt = first_text(entry.get("format"))
        name = first_text(entry.get("name"))
        if fmt not in labels or not name or safe_name(name) is None:
            continue
        # A derived MP3 is a transcode of the original, so it says nothing
        # about real MP3 files. A FLAC derived from a WAV is still lossless.
        if fmt != "Flac" and first_text(entry.get("source")) != "original":
            continue
        try:
            size = int(first_text(entry.get("size")))
        except ValueError:
            continue
        length = parse_length(entry.get("length"))
        if not MIN_BYTES <= size <= max_file_bytes:
            continue
        if length is not None and not MIN_SECONDS <= length <= MAX_SECONDS:
            continue
        candidates.append(
            Candidate(
                identifier=identifier,
                name=name,
                format=fmt,
                size=size,
                md5=first_text(entry.get("md5")),
                length=length,
                title=first_text(entry.get("title")) or PurePosixPath(name).stem,
                artist=first_text(entry.get("creator")) or artist,
                album=album,
                license_url=license_url,
                license=code,
            )
        )
    return sorted(candidates, key=lambda candidate: candidate.name)


def pick_evenly[T](items: Sequence[T], count: int) -> list[T]:
    """`count` items spread across the sequence, so one album is not all openers."""
    if count <= 0 or not items:
        return []
    if count >= len(items):
        return list(items)
    step = len(items) / count
    return [items[int(index * step)] for index in range(count)]


def protected_roots(home: Path) -> list[Path]:
    return [
        home / "Music",
        home / "Library" / "Application Support" / "Serato",
        home / "Library" / "Pioneer",
        home / "Documents" / "Native Instruments",
    ]


def check_destination(dest: Path, home: Path) -> None:
    """Refuse to write into the real music library or DJ software data."""
    resolved = dest.resolve()
    for root in protected_roots(home):
        root = root.resolve()
        if resolved == root or root in resolved.parents:
            raise SystemExit(
                f"error: refusing to write inside {root}; use a folder under local/"
            )
    if resolved.exists() and not resolved.is_dir():
        raise SystemExit(f"error: {resolved} exists and is not a folder")


def load_manifest(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {"tracks": []}
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise SystemExit(
            f"error: cannot read {path} ({error}). Move it aside and rerun; "
            "it is not overwritten."
        ) from error
    if not isinstance(manifest, dict) or not isinstance(manifest.get("tracks"), list):
        raise SystemExit(
            f"error: {path} is not a manifest this script wrote; not overwriting it"
        )
    return manifest


def save_manifest(path: Path, manifest: dict[str, Any]) -> None:
    """Replace our own manifest atomically, after load_manifest merged what was there."""
    descriptor, temp = tempfile.mkstemp(
        dir=path.parent, prefix=".manifest-", suffix=".tmp"
    )
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as out:
            json.dump(manifest, out, indent=2, ensure_ascii=False)
            out.write("\n")
        os.replace(temp, path)
    except BaseException:
        Path(temp).unlink(missing_ok=True)
        raise


def file_digest(path: Path, algorithm: str) -> str:
    digest = hashlib.new(algorithm)
    with path.open("rb") as handle:
        while chunk := handle.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def fetch_one(archive: Archive, candidate: Candidate, dest: Path) -> str | None:
    """Download into a temporary file, verify it, and link it into place.

    Returns the SHA-256 on success, or None when something already sits at
    `dest` (nothing is overwritten). Raises ValueError for a checksum or size
    mismatch; the temporary file is always removed.
    """
    dest.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temp_name = tempfile.mkstemp(
        dir=dest.parent, prefix=".fetch-", suffix=".part"
    )
    temp = Path(temp_name)
    try:
        with os.fdopen(descriptor, "wb") as out:
            archive.download(candidate.source_url, out)
        if temp.stat().st_size != candidate.size:
            raise ValueError(
                f"size {temp.stat().st_size} does not match the expected {candidate.size}"
            )
        if candidate.md5 and file_digest(temp, "md5") != candidate.md5:
            raise ValueError("MD5 does not match the checksum the Archive publishes")
        try:
            os.link(temp, dest)  # fails if the name is taken, so nothing is replaced
        except FileExistsError:
            return None
        return file_digest(dest, "sha256")
    finally:
        temp.unlink(missing_ok=True)


def run(
    args: argparse.Namespace,
    archive: Archive,
    sleep: Callable[[float], None] = time.sleep,
    home: Path | None = None,
) -> int:
    dest_root = Path(args.dest)
    check_destination(dest_root, home or Path.home())
    manifest_path = dest_root / MANIFEST_NAME
    manifest = load_manifest(manifest_path)

    tracks: list[dict[str, Any]] = [
        t for t in manifest["tracks"] if isinstance(t, dict)
    ]
    present = [t for t in tracks if (dest_root / str(t.get("path", ""))).is_file()]
    known = {(t.get("identifier"), t.get("file")) for t in present}
    needed = args.count - len(present)
    print(f"{len(present)} tracks already downloaded; target is {args.count}.")
    if needed <= 0:
        print("Nothing to do.")
        return 0

    per_subject = max(20, args.count)
    lists = []
    for subject in args.subject:
        lists.append(
            archive.search(
                build_query([subject], args.collection, args.format), per_subject
            )
        )
        sleep(args.delay)
    seen: set[str] = set()
    identifiers: list[str] = []
    for identifier in itertools.chain.from_iterable(itertools.zip_longest(*lists)):
        if identifier and identifier not in seen:
            seen.add(identifier)
            identifiers.append(identifier)

    max_file = int(args.max_file_mb * 1_000_000)
    budget = int(args.max_total_mb * 1_000_000) - sum(
        int(t.get("size", 0)) for t in present
    )
    fetched = 0
    skipped_existing = 0
    for identifier in identifiers[: args.max_items]:
        if fetched >= needed or budget <= 0:
            break
        meta = archive.metadata(identifier)
        sleep(args.delay)
        candidates = [
            c
            for c in select_files(identifier, meta, args.format, args.license, max_file)
            if (c.identifier, c.name) not in known
        ]
        for candidate in pick_evenly(candidates, min(args.per_item, needed - fetched)):
            name = safe_name(candidate.name)
            assert name is not None
            relative = f"{identifier}/{name}"
            target = dest_root / relative
            if candidate.size > budget:
                continue
            if target.exists():
                skipped_existing += 1
                print(f"skip   {relative} (already exists; left untouched)")
                continue
            label = f"{candidate.artist or '?'} - {candidate.title} [{candidate.format}, {candidate.size / 1e6:.1f} MB, {candidate.license}]"
            if args.dry_run:
                print(f"would  {relative}  {label}")
                fetched += 1
                budget -= candidate.size
                continue
            try:
                sha256 = fetch_one(archive, candidate, target)
            except (ValueError, urllib.error.URLError, OSError) as error:
                print(f"fail   {relative}: {error}", file=sys.stderr)
                sleep(args.delay)
                continue
            if sha256 is None:
                skipped_existing += 1
                print(f"skip   {relative} (appeared during download; left untouched)")
                continue
            tracks = [t for t in tracks if t.get("path") != relative]
            tracks.append(
                {
                    "path": relative,
                    "identifier": identifier,
                    "file": candidate.name,
                    "title": candidate.title,
                    "artist": candidate.artist,
                    "album": candidate.album,
                    "format": candidate.format,
                    "size": candidate.size,
                    "length_seconds": candidate.length,
                    "md5": candidate.md5,
                    "sha256": sha256,
                    "license": candidate.license,
                    "license_url": candidate.license_url,
                    "item_url": candidate.item_url,
                    "source_url": candidate.source_url,
                    "downloaded_at": datetime.now(UTC).isoformat(timespec="seconds"),
                }
            )
            manifest = {"source": "https://archive.org", "tracks": tracks}
            save_manifest(manifest_path, manifest)
            fetched += 1
            budget -= candidate.size
            print(f"ok     {relative}  {label}")
            sleep(args.delay)

    verb = "would download" if args.dry_run else "downloaded"
    print(
        f"{verb} {fetched} tracks; {skipped_existing} skipped because the file already existed."
    )
    if fetched < needed:
        print(
            f"Found fewer than the {needed} requested; widen --subject, --license, or --max-items."
        )
    return 0


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__.split("\n\n")[0] if __doc__ else None
    )
    parser.add_argument(
        "--count", type=int, default=40, help="tracks to have in total (default 40)"
    )
    parser.add_argument(
        "--per-item",
        type=int,
        default=2,
        help="most tracks from one release (default 2)",
    )
    parser.add_argument(
        "--format", nargs="+", choices=sorted(FORMAT_LABELS), default=["flac"]
    )
    parser.add_argument(
        "--subject",
        nargs="+",
        default=list(DEFAULT_SUBJECTS),
        help="Archive subject tags",
    )
    parser.add_argument(
        "--collection",
        default="netlabels",
        help="Archive collection (default netlabels)",
    )
    parser.add_argument(
        "--license",
        nargs="+",
        choices=ALL_LICENSES,
        default=list(DEFAULT_LICENSES),
        help="allowed licences (default: those that allow adaptations)",
    )
    parser.add_argument(
        "--dest", type=Path, default=DEFAULT_DEST, help=f"default {DEFAULT_DEST}"
    )
    parser.add_argument("--max-file-mb", type=float, default=120.0)
    parser.add_argument("--max-total-mb", type=float, default=3000.0)
    parser.add_argument(
        "--max-items", type=int, default=80, help="most releases to inspect"
    )
    parser.add_argument(
        "--delay", type=float, default=1.0, help="seconds between requests"
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="list what would be downloaded"
    )
    return parser.parse_args(argv)


def main(argv: Iterable[str] | None = None) -> int:
    args = parse_args(list(argv) if argv is not None else None)
    return run(args, HttpArchive())


if __name__ == "__main__":
    raise SystemExit(main())
