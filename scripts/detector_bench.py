#!/usr/bin/env python3
"""Benchmark the fake-lossless detector on your own lossless library.

    cargo build --release -p overtone-audio --example detector_bench
    uv run --directory scripts --locked python detector_bench.py inventory --source ~/Music/Lossless --work ~/bench
    uv run --directory scripts --locked python detector_bench.py genuine --work ~/bench --label now
    uv run --directory scripts --locked python detector_bench.py run --work ~/bench --label now --split heldout --sources 200
    uv run --directory scripts --locked python detector_bench.py report --work ~/bench --label now --split heldout

Needs ffmpeg, lame, oggenc (vorbis-tools) and mpcenc (musepack). Your files are
only read, to clone them into the work folder. Nothing outside the work folder
is written. The work folder holds your file paths, so keep it private.

`inventory` lists the lossless files and splits them into a development and a
held-out set, so that no recording or album is in both. `genuine` scores the
files themselves. `run` makes fake lossless, fake bitrate and control files
from a sample of one split, scores them and deletes them, a few sources at a
time. All three skip what a previous run finished.

See engineering/spikes/lossless-detector-benchmark.md.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import random
import re
import shutil
import subprocess
import sys
import unicodedata
from collections import Counter, defaultdict
from collections.abc import Callable, Iterable, Iterator, Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import detector_bench_stats as stats
import detector_bench_variants as recipes

Row = dict[str, Any]

LOSSLESS_EXTENSIONS = {".flac", ".wav", ".aif", ".aiff", ".ape", ".m4a"}
LOSSLESS_CODECS = ("flac", "alac", "ape", "wavpack", "tta")
# Lossy files worth scoring as they are, for the fake bitrate rules.
LOSSY_EXTENSIONS = {".mp3", ".m4a"}
LOSSY_CODECS = ("mp3", "aac")
# Below this declared bitrate a file doesn't claim to be high quality.
LOSSY_MIN_KBPS = 224
# Files beside the audio that record where it came from.
EVIDENCE_EXTENSIONS = {".log", ".ffp", ".md5", ".cue"}
SOUNDBOARD = re.compile(r"\b(sbd|soundboard|dat master)\b", re.IGNORECASE)
# A folder with more lossless files than this is a collection, not an album.
ALBUM_MAX_FILES = 40
MIN_SECONDS = 60.0
MAX_THREADS = 4
GIB = 1024**3


def log(message: str) -> None:
    print(message, file=sys.stderr, flush=True)


# --- Inventory ----------------------------------------------------------------


def normalize(text: str) -> str:
    """Lower case letters and digits, without bracketed or trailing version
    names, so that two versions of a recording get one key."""
    text = unicodedata.normalize("NFKD", text).casefold()
    text = re.sub(r"^\s*(?:\d{1,3}\s*[.)_-]+\s*|\d{2}\s+)", "", text)
    text = re.sub(r"[(\[{][^)\]}]*[)\]}]", " ", text)
    text = re.sub(
        r"\s-\s[^-]*\b(mix|edit|remaster(ed)?|version|remix|vip)\b.*$", "", text
    )
    return "".join(c for c in text if c.isalnum())


def recording_key(artist: str, title: str, stem: str) -> str:
    if not title:
        artist, _, title = stem.rpartition(" - ")
    first = re.split(
        r"\s*(?:,|&|;|/|\bx\b|\bfeat\.?|\bft\.?|\bvs\.?)\s*", artist, maxsplit=1
    )
    return f"{normalize(first[0])}|{normalize(title)}"


def provenance(path: Path, root: Path, evidence: set[Path], comment: str) -> str:
    """How much the file's origin is known, without asking the detector."""
    folders = [
        p for p in (path.parent, path.parent.parent) if p != root and root in p.parents
    ]
    if any(folder in evidence or SOUNDBOARD.search(folder.name) for folder in folders):
        return "documented"
    if "bandcamp" in comment.casefold():
        return "store"
    return "unverified"


def assign_splits(sources: list[Row], seed: int, calibrated: set[str]) -> None:
    """Joins files that share a recording key or an album folder, and puts each
    group whole into "dev" or "heldout". Groups holding a recording the
    detector was calibrated on go to "dev"."""
    parent: dict[str, str] = {}

    def find(node: str) -> str:
        while parent.setdefault(node, node) != node:
            parent[node] = parent[parent[node]]
            node = parent[node]
        return node

    folders = Counter(str(Path(s["path"]).parent) for s in sources)
    for source in sources:
        node = find("key:" + source["key"])
        folder = str(Path(source["path"]).parent)
        if folders[folder] <= ALBUM_MAX_FILES:
            parent[find("folder:" + folder)] = node
    members: defaultdict[str, list[Row]] = defaultdict(list)
    for source in sources:
        members[find("key:" + source["key"])].append(source)
    for group in members.values():
        name = min(s["key"] + "\0" + s["path"] for s in group)
        digest = hashlib.sha256(f"{seed}\0{name}".encode()).hexdigest()
        split = "dev" if int(digest[:8], 16) % 2 == 0 else "heldout"
        if any(s["key"] in calibrated for s in group):
            split = "dev"
        for source in group:
            source["cluster"] = digest[:12]
            source["split"] = split


def clone(source: Path, target: Path) -> None:
    """A copy-on-write clone where the file system has one, else a copy."""
    if platform.system() == "Darwin":
        done = subprocess.run(
            ["cp", "-c", str(source), str(target)], capture_output=True
        )
        if done.returncode == 0:
            unlock(target)
            return
    shutil.copyfile(source, target)


def unlock(copy: Path) -> None:
    """Clears the file flags `cp -c` carries over, so that the clone of a file
    locked in Finder can be deleted. Only ever called on a clone."""
    # macOS and BSD only.
    chflags = getattr(os, "chflags", None)
    if chflags is not None:
        chflags(copy, 0)


def probe(ffprobe: str, path: Path, lossy: bool = False) -> Row | None:
    """What ffprobe says about a lossless file, or with `lossy` about an MP3
    or AAC file. `None` for anything else."""
    done = subprocess.run(
        [
            ffprobe,
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
            str(path),
        ],
        capture_output=True,
        text=True,
    )
    if done.returncode != 0:
        return None
    try:
        data = json.loads(done.stdout)
        stream = data["streams"][0]
        codec = stream["codec_name"]
        lossless = codec in LOSSLESS_CODECS or codec.startswith("pcm_")
        kbps = int(stream.get("bit_rate") or 0) // 1000
        if (codec not in LOSSY_CODECS) if lossy else (not lossless):
            return None
        tags = {k.casefold(): v for k, v in data["format"].get("tags", {}).items()}
        bits = int(
            stream.get("bits_per_raw_sample") or stream.get("bits_per_sample") or 16
        )
        return {
            "codec": codec,
            "sample_rate": int(stream["sample_rate"]),
            "bits": bits,
            "kbps": kbps,
            "channels": int(stream["channels"]),
            "seconds": float(
                data["format"].get("duration") or stream.get("duration") or 0
            ),
            "artist": tags.get("artist", ""),
            "title": tags.get("title", ""),
            "comment": tags.get("comment", ""),
        }
    except (KeyError, IndexError, ValueError):
        return None


def stratum(source: Row) -> str:
    rate = source["sample_rate"]
    rate_class = (
        "44.1"
        if rate == 44_100
        else "48"
        if rate == 48_000
        else "hi-res"
        if rate > 48_000
        else "other"
    )
    bits = "16" if source["bits"] <= 16 else "24+"
    return f"{source['folder']}/{rate_class}/{bits}"


def list_files(root: Path, extensions: set[str]) -> tuple[list[Path], set[Path]]:
    """The audio files with these extensions, and the folders holding
    evidence of where their files came from."""
    candidates: list[Path] = []
    evidence: set[Path] = set()
    for folder, _, names in os.walk(root):
        for name in sorted(names):
            path = Path(folder) / name
            suffix = path.suffix.casefold()
            if suffix in extensions and not name.startswith("._"):
                candidates.append(path)
            elif suffix in EVIDENCE_EXTENSIONS:
                evidence.add(path.parent)
    return sorted(candidates), evidence


def probe_all(
    candidates: Sequence[Path],
    evidence: set[Path],
    root: Path,
    work: Path,
    ffprobe: str,
    lossy: bool,
) -> list[Row]:
    """Probes a clone of each file."""
    log(f"Probing {len(candidates)} candidate files")

    def read(numbered: tuple[int, Path]) -> Row | None:
        number, path = numbered
        copy = work / "tmp" / f"probe-{number}{path.suffix.casefold()}"
        try:
            clone(path, copy)
            found = probe(ffprobe, copy, lossy)
        except OSError:
            found = None
        finally:
            copy.unlink(missing_ok=True)
        if found is None:
            return None
        relative = path.relative_to(root)
        return found | {
            "id": hashlib.sha256(str(relative).encode()).hexdigest()[:12],
            "path": str(path),
            "folder": relative.parts[0] if len(relative.parts) > 1 else "(loose)",
            "key": recording_key(found.pop("artist"), found.pop("title"), path.stem),
            "provenance": provenance(path, root, evidence, found.pop("comment")),
        }

    with ThreadPoolExecutor(MAX_THREADS) as pool:
        return [row for row in pool.map(read, enumerate(candidates)) if row]


def follow_splits(files: list[Row], lossless: Sequence[Row], seed: int) -> None:
    """Puts each lossy file in the split of the lossless recording or album it
    shares, so that neither leaks across, and splits the rest by itself."""
    by_key = {s["key"]: (s["split"], s["cluster"]) for s in lossless}
    by_folder = {
        str(Path(s["path"]).parent): (s["split"], s["cluster"]) for s in lossless
    }
    rest = []
    for item in files:
        found = by_key.get(item["key"]) or by_folder.get(str(Path(item["path"]).parent))
        if found:
            item["split"], item["cluster"] = found
        else:
            rest.append(item)
    assign_splits(rest, seed, set())


def inventory(args: argparse.Namespace, tools: Mapping[str, str]) -> None:
    root = args.source.expanduser().resolve()
    work = prepare_work(args.work, root)
    if args.lossy:
        lossless = read_jsonl(work / "inventory.jsonl")
        if not lossless:
            raise SystemExit("Run `inventory` without --lossy first")
        candidates, evidence = list_files(root, LOSSY_EXTENSIONS)
        found = probe_all(candidates, evidence, root, work, tools["ffprobe"], True)
        files = [f for f in found if f["kbps"] >= LOSSY_MIN_KBPS]
        follow_splits(files, lossless, args.seed)
        write_jsonl(work / "lossy.jsonl", files)
        by = Counter((f["split"], f["codec"]) for f in files)
        log(f"{len(files)} lossy files at {LOSSY_MIN_KBPS}+ kbps: {dict(by)}")
        return
    candidates, evidence = list_files(root, LOSSLESS_EXTENSIONS)
    sources = probe_all(candidates, evidence, root, work, tools["ffprobe"], False)
    calibrated: set[str] = set()
    if args.calibrated:
        for path in args.calibrated.expanduser().rglob("*"):
            if path.suffix.casefold() in LOSSLESS_EXTENSIONS | {".mp3"}:
                calibrated.add(recording_key("", "", path.stem))
    assign_splits(sources, args.seed, calibrated)
    write_jsonl(work / "inventory.jsonl", sources)
    (work / "inventory-meta.json").write_text(
        json.dumps(
            {"seed": args.seed, "root": str(root), "candidates": len(candidates)}
        )
    )
    by = Counter((s["split"], s["provenance"]) for s in sources)
    log(f"{len(sources)} lossless files: {dict(sorted(by.items()))}")


def sample(sources: Sequence[Row], split: str, seed: int, count: int) -> list[Row]:
    """The first `count` sources of a seeded order that takes one file per
    recording and keeps every stratum's share. A larger count extends the
    sample of a smaller one."""
    eligible = [
        s for s in sources if s["split"] == split and s["seconds"] >= MIN_SECONDS
    ]
    one_per_key: dict[str, Row] = {}
    ordered = sorted(
        eligible,
        key=lambda s: hashlib.sha256(f"{seed}\0{s['id']}".encode()).hexdigest(),
    )
    for source in ordered:
        one_per_key.setdefault(source["key"], source)
    strata: defaultdict[str, list[Row]] = defaultdict(list)
    for source in one_per_key.values():
        strata[stratum(source)].append(source)
    merged: list[tuple[float, str, Row]] = []
    for name, members in strata.items():
        random.Random(f"{seed}/{split}/{name}").shuffle(members)
        merged += [(i / len(members), name, member) for i, member in enumerate(members)]
    merged.sort(key=lambda item: (item[0], item[1], item[2]["id"]))
    return [member for _, _, member in merged[:count]]


def unused(sources: Sequence[Row], work: Path, labels: Sequence[str]) -> list[Row]:
    """The sources in no group that the runs `labels` made variants from, for a
    fresh held-out sample once an earlier one has been looked at."""
    cluster = {s["id"]: s["cluster"] for s in sources}
    spent: set[str] = set()
    for label in labels:
        rows = read_jsonl(work / "results" / label / "variants.jsonl")
        if not rows:
            raise SystemExit(f"No variants were scored as {label}")
        spent |= {cluster[r["source"]] for r in rows if r["source"] in cluster}
    return [s for s in sources if s["cluster"] not in spent]


# --- Scoring ------------------------------------------------------------------


def write_jsonl(path: Path, rows: Iterable[Row], mode: str = "w") -> None:
    with path.open(mode, encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")


def read_jsonl(path: Path) -> list[Row]:
    if not path.exists():
        return []
    rows = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                # A run killed while appending leaves a partial last line.
                continue
    return rows


def prepare_work(work: Path, source_root: Path | None) -> Path:
    work = work.expanduser().resolve()
    if source_root and (work == source_root or source_root in work.parents):
        raise SystemExit("The work folder must not be inside the source folder")
    (work / "tmp").mkdir(parents=True, exist_ok=True)
    return work


def check_disk(work: Path, min_free_gib: float) -> None:
    free = shutil.disk_usage(work).free / GIB
    if free < min_free_gib:
        raise SystemExit(
            f"Stopping: {free:.0f} GiB free, under the {min_free_gib:.0f} GiB floor"
        )


def find_tools(required: Sequence[str], optional: Sequence[str] = ()) -> dict[str, str]:
    tools = {}
    missing = []
    for name in (*required, *optional):
        found = shutil.which(name)
        if found:
            tools[name] = found
        elif name in required:
            missing.append(name)
    if missing:
        raise SystemExit(f"Missing: {', '.join(missing)}")
    return tools


def first_line(command: Sequence[str], containing: str = "") -> str:
    done = subprocess.run(command, capture_output=True, text=True, errors="replace")
    text = re.sub(r"\x1b\[[0-9;]*m", "", f"{done.stdout}\n{done.stderr}")
    lines = [
        line.strip()
        for line in text.splitlines()
        if line.strip() and containing in line
    ]
    return lines[0] if lines else "unknown"


def versions(tools: Mapping[str, str]) -> dict[str, str]:
    flags = {"ffmpeg": "-version", "lame": "--version", "oggenc": "--version"}
    found = {
        name: first_line([tools[name], flag])
        for name, flag in flags.items()
        if name in tools
    }
    if "mpcenc" in tools:
        # It prints a banner above its help; the version is in the banner.
        found["mpcenc"] = first_line([tools["mpcenc"]], "Encoder")
    if "afconvert" in tools:
        found["afconvert"] = f"macOS {platform.mac_ver()[0]}"
    return found


def driver_path(args: argparse.Namespace) -> Path:
    if args.driver:
        return Path(args.driver)
    built = (
        Path(__file__).resolve().parent.parent
        / "target/release/examples/detector_bench"
    )
    if not built.exists():
        raise SystemExit(
            "Build it first: cargo build --release -p overtone-audio --example detector_bench"
        )
    return built


Scorer = Callable[[Sequence[tuple[str, Path]], str], list[Row]]


def make_scorer(driver: Path, work: Path, label: str, threads: int) -> Scorer:
    """Scores `(id, path)` pairs with the Rust driver, keeping the records it
    saves for `rejudge`."""
    records = work / "results" / label / "records"
    records.mkdir(parents=True, exist_ok=True)

    def score(jobs: Sequence[tuple[str, Path]], batch: str) -> list[Row]:
        # Per label, so that two runs can share a work folder.
        scratch = work / "tmp" / label
        scratch.mkdir(parents=True, exist_ok=True)
        listing = scratch / "list.tsv"
        listing.write_text(
            "".join(f"{ident}\t{path}\n" for ident, path in jobs), encoding="utf-8"
        )
        rows = scratch / "rows.jsonl"
        subprocess.run(
            [
                "nice",
                "-n",
                "5",
                str(driver),
                "score",
                str(listing),
                str(rows),
                str(records / f"{batch}.bin"),
                str(threads),
            ],
            check=True,
        )
        return read_jsonl(rows)

    return score


def batches(items: Sequence[Row], size: int) -> Iterator[Sequence[Row]]:
    for start in range(0, len(items), size):
        yield items[start : start + size]


def source_fields(source: Row) -> Row:
    """What a result row says about the file it came from."""
    return {
        key: source[key] for key in ("cluster", "split", "folder", "provenance")
    } | {
        "source_rate": source["sample_rate"],
        "source_bits": source["bits"],
        "source_codec": source["codec"],
    }


def score_genuine(
    sources: Sequence[Row],
    work: Path,
    label: str,
    scorer: Scorer,
    batch_size: int,
    min_free: float,
    name: str = "genuine",
) -> None:
    """Scores whole files as they are, into `results/<label>/<name>.jsonl`."""
    results = work / "results" / label / f"{name}.jsonl"
    results.parent.mkdir(parents=True, exist_ok=True)
    done = {row["source"] for row in read_jsonl(results)}
    todo = [s for s in sources if s["id"] not in done]
    log(f"{len(todo)} files to score, {len(done)} done")
    for number, batch in enumerate(batches(todo, batch_size)):
        check_disk(work, min_free)
        folder = work / "tmp" / label / name
        folder.mkdir(parents=True, exist_ok=True)
        jobs = []
        for source in batch:
            copy = folder / f"{source['id']}{Path(source['path']).suffix.casefold()}"
            try:
                clone(Path(source["path"]), copy)
            except OSError as error:
                log(f"Could not clone {source['id']}: {error}")
                continue
            jobs.append((source["id"], copy))
        scored = scorer(jobs, f"{name}-{batch[0]['id']}")
        by_id = {s["id"]: s for s in batch}
        write_jsonl(
            results,
            (
                row | source_fields(by_id[row["id"]]) | {"source": row["id"]}
                for row in scored
            ),
            "a",
        )
        shutil.rmtree(folder)
        log(
            f"batch {number + 1}: {min((number + 1) * batch_size, len(todo))}/{len(todo)}"
        )


# --- Variants -----------------------------------------------------------------


def excerpt_command(
    ffmpeg: str, source: Path, target: Path, seconds: float, total: float, bits: int
) -> list[str]:
    start = 0.3 * total if total > seconds / 0.7 else max(0.0, total - seconds)
    return [
        ffmpeg, "-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-threads", "1",
        "-ss", f"{start:.3f}", "-t", f"{seconds}", "-i", str(source),
        "-map", "0:a:0", "-map_metadata", "-1", "-ac", "2",
        "-c:a", "pcm_s24le" if bits > 16 else "pcm_s16le", str(target),
    ]  # fmt: skip


def run_quietly(command: Sequence[str]) -> bool:
    done = subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL)
    if done.returncode != 0:
        log(
            f"{Path(command[0]).name} failed: {done.stderr.decode(errors='replace')[-300:]}"
        )
    return done.returncode == 0


def generate(
    source: Row,
    folder: Path,
    tools: Mapping[str, str],
    wanted: Sequence[recipes.Variant],
    seconds: float,
    run: Callable[[Sequence[str]], bool] = run_quietly,
) -> list[tuple[recipes.Variant, Path]]:
    """Makes each variant of a source in `folder`. Variants that start with
    the same stages share the files those make."""
    folder.mkdir(parents=True, exist_ok=True)
    original = folder / f"original{Path(source['path']).suffix.casefold()}"
    clone(Path(source["path"]), original)
    reference = folder / "reference.wav"
    if not run(
        excerpt_command(
            tools["ffmpeg"],
            original,
            reference,
            seconds,
            source["seconds"],
            source["bits"],
        )
    ):
        return []
    original.unlink()
    made: list[tuple[recipes.Variant, Path]] = []
    # What each chain of stages made, or None if it failed.
    built: dict[tuple[recipes.Stage, ...], Path | None] = {}
    for variant in wanted:
        current = reference
        for depth, stage in enumerate(variant.stages):
            prefix = variant.stages[: depth + 1]
            last = depth == len(variant.stages) - 1
            # A variant's own decode is saved in its container and never
            # shared: a later stage may need the same decode as a WAV.
            final_decode = last and stage.tool == "pcm"
            if final_decode:
                container = recipes.container_for(source["id"], variant.name)
                target = folder / f"{variant.name}.{container}"
            elif prefix in built:
                cached = built[prefix]
                if cached is None:
                    break
                if not last:
                    current = cached
                    continue
                target = folder / f"{variant.name}{cached.suffix}"
                os.link(cached, target)
                made.append((variant, target))
                break
            else:
                ext = "wav" if stage.tool == "pcm" else stage.ext
                digest = hashlib.sha256(repr(prefix).encode()).hexdigest()[:16]
                target = folder / f"{variant.name if last else 'step-' + digest}.{ext}"
            ok = run(recipes.command(stage, tools, str(current), str(target)))
            if not final_decode:
                built[prefix] = target if ok else None
            if not ok:
                break
            current = target
            if last:
                made.append((variant, target))
    return made


def score_variants(
    sources: Sequence[Row],
    work: Path,
    label: str,
    scorer: Scorer,
    tools: Mapping[str, str],
    seconds: float,
    select: re.Pattern[str],
    batch_size: int,
    min_free: float,
    threads: int,
    run: Callable[[Sequence[str]], bool] = run_quietly,
    also: Mapping[str, Scorer] | None = None,
) -> None:
    """Makes and scores the variants of `sources`. `also` scores the same
    files under further labels, to compare two builds of the analyzer."""
    scorers = {label: scorer, **(also or {})}
    finished = []
    for name in scorers:
        results = work / "results" / name / "variants.jsonl"
        results.parent.mkdir(parents=True, exist_ok=True)
        finished.append({(r["source"], r["variant"]) for r in read_jsonl(results)})
    done = set.intersection(*finished)

    def wanted(source: Row) -> list[recipes.Variant]:
        shape = recipes.SourceShape(source["sample_rate"], min(source["bits"], 24))
        return [
            v
            for v in recipes.variants(shape, tools)
            if select.search(v.name) and (source["id"], v.name) not in done
        ]

    todo = [(s, wanted(s)) for s in sources]
    todo = [(s, w) for s, w in todo if w]
    log(f"{len(todo)} sources to do, {len(sources) - len(todo)} done")
    with ThreadPoolExecutor(threads) as pool:
        for start in range(0, len(todo), batch_size):
            batch = todo[start : start + batch_size]
            check_disk(work, min_free)
            folder = work / "tmp" / label / "variants"
            shutil.rmtree(folder, ignore_errors=True)

            def make(
                item: tuple[Row, list[recipes.Variant]], into: Path = folder
            ) -> list[tuple[recipes.Variant, Path]]:
                source, chosen = item
                return generate(
                    source, into / source["id"], tools, chosen, seconds, run
                )

            made = list(pool.map(make, batch))
            jobs = []
            info: dict[str, Row] = {}
            for (source, _), files in zip(batch, made, strict=True):
                for variant, path in files:
                    ident = f"{source['id']}/{variant.name}"
                    jobs.append((ident, path))
                    info[ident] = source_fields(source) | {
                        "source": source["id"],
                        "variant": variant.name,
                        "family": variant.family,
                        "codec": variant.codec,
                        "kbps": variant.kbps,
                    }
            for (name, score), had in zip(scorers.items(), finished, strict=True):
                todo_here = [j for j in jobs if tuple(j[0].split("/")) not in had]
                if not todo_here:
                    continue
                rows = score(todo_here, f"variants-{batch[0][0]['id']}")
                write_jsonl(
                    work / "results" / name / "variants.jsonl",
                    (row | info[row["id"]] for row in rows),
                    "a",
                )
            shutil.rmtree(folder, ignore_errors=True)
            log(f"{min(start + batch_size, len(todo))}/{len(todo)} sources")


# --- Report -------------------------------------------------------------------


def load(
    work: Path, label: str, split: str, verdicts: Path | None = None
) -> tuple[list[Row], list[Row]]:
    """The genuine and variant rows of a run, for one split or "all". With
    `verdicts`, rows take their verdicts from a `rejudge` of saved records."""
    folder = work / "results" / label
    new: dict[str, Row] = {}
    if verdicts:
        new = {row["id"]: row for row in read_jsonl(verdicts)}

    def read(name: str) -> list[Row]:
        rows = []
        for row in read_jsonl(folder / name):
            if split != "all" and row["split"] != split:
                continue
            update = new.get(row["id"])
            if update:
                row |= {
                    k: update[k]
                    for k in (
                        "verdict",
                        "spectral_verdict",
                        "confidence",
                        "cutoff_hz",
                        "reason",
                    )
                }
            rows.append(row)
        return rows

    return read("genuine.jsonl"), read("variants.jsonl")


def by_variant(rows: Sequence[Row], family: str) -> list[tuple[str, list[Row]]]:
    groups: defaultdict[str, list[Row]] = defaultdict(list)
    for row in rows:
        if row["family"] == family:
            groups[row["variant"]].append(row)
    order = list(recipes.CODECS)
    return sorted(
        groups.items(),
        key=lambda item: (
            order.index(item[0]) if item[0] in order else len(order),
            item[0],
        ),
    )


def grouped(rows: Sequence[Row], key: str) -> list[tuple[str, list[Row]]]:
    groups: defaultdict[str, list[Row]] = defaultdict(list)
    for row in rows:
        groups[str(row[key])].append(row)
    return sorted(groups.items())


def render(genuine: Sequence[Row], variants: Sequence[Row]) -> str:
    fakes = [
        r
        for r in variants
        if r["family"] in ("upsampled", "transcode", "disguised", "fake_bitrate")
    ]
    negatives = [
        r
        for r in variants
        if r["family"] in ("genuine", "genuine_control", "honest_lossy")
    ]
    out = []
    out.append("## Summary\n")
    families = [
        f
        for f in ("transcode", "disguised", "upsampled", "fake_bitrate")
        if any(r["family"] == f for r in fakes)
    ]
    out.append(
        stats.fake_table(
            [(f, [r for r in fakes if r["family"] == f]) for f in families]
            + ([("all fakes", fakes)] if fakes else [])
        )
    )
    tiers = [("all genuine files", list(genuine))] + [
        (f"full files, {name}", rows) for name, rows in grouped(genuine, "provenance")
    ]
    controls = [
        (f, [r for r in negatives if r["family"] == f])
        for f in ("genuine", "genuine_control", "honest_lossy")
    ]
    out.append("\n## Genuine files and honest encodes\n")
    out.append(stats.genuine_table([(n, r) for n, r in tiers + controls if r]))
    for family, title in (
        ("transcode", "Fake lossless"),
        ("disguised", "Disguised"),
        ("upsampled", "Upsampled"),
        ("fake_bitrate", "Fake bitrate"),
    ):
        groups = by_variant(variants, family)
        if not groups:
            continue
        out.append(f"\n## {title}\n")
        out.append(stats.fake_table(groups))
        out.append(f"\n### {title}: what flagged them\n")
        out.append(stats.signal_table(groups))
        out.append(f"\n### {title}: what the reason says\n")
        out.append(stats.reason_table(groups))
    for family, title in (
        ("genuine_control", "Genuine controls"),
        ("honest_lossy", "Honest lossy encodes"),
    ):
        groups = by_variant(variants, family)
        if groups:
            out.append(f"\n## {title}\n")
            out.append(stats.genuine_table(groups))
    lossless = [r for r in fakes if r["family"] == "transcode"]
    real = list(genuine)
    for key, title in (
        ("folder", "Genre folder"),
        ("provenance", "Source provenance"),
        ("source_rate", "Source sample rate"),
        ("source_bits", "Source bit depth"),
        ("source_codec", "Source codec"),
    ):
        if not any(r.get(key) is not None for r in lossless + real):
            continue
        out.append(f"\n## {title}\n")
        rows = []
        names = sorted({str(r[key]) for r in lossless + real if r.get(key) is not None})
        for name in names:
            fake = [r for r in lossless if str(r.get(key)) == name]
            gen = [r for r in real if str(r.get(key)) == name]
            rows.append(
                [
                    name,
                    stats.share_of(fake, lambda r: r["verdict"] == "pass").text()
                    if fake
                    else "n/a",
                    stats.share_of(gen, stats.flagged).text() if gen else "n/a",
                    stats.share_of(gen, lambda r: r["verdict"] == "suspect").text()
                    if gen
                    else "n/a",
                ]
            )
        out.append(
            stats.table(
                (title, "Transcodes missed", "Genuine flagged", "Genuine Suspect"), rows
            )
        )
    return "".join(out)


def render_lossy(rows: Sequence[Row]) -> str:
    """How many of your own high-bitrate MP3 and AAC files are flagged."""
    if not rows:
        return ""
    return "\n## Your own high-bitrate lossy files\n" + stats.genuine_table(
        [("MP3 and AAC", list(rows))]
    )


def report(args: argparse.Namespace) -> None:
    work = args.work.expanduser().resolve()
    genuine, variants = load(work, args.label, args.split, args.verdicts)
    sources = {
        s["id"]: s
        for name in ("inventory.jsonl", "lossy.jsonl")
        for s in read_jsonl(work / name)
    }
    meta = work / "results" / args.label / "meta.json"
    header = f"# Detector benchmark: {args.label}, {args.split}\n\n"
    if meta.exists():
        header += "```json\n" + meta.read_text() + "\n```\n\n"
    used = {r["source"] for r in variants}
    header += f"{len(genuine)} genuine files scored in full, {len(used)} sources made into {len(variants)} files.\n\n"
    lossy = [
        row
        for row in read_jsonl(work / "results" / args.label / "lossy.jsonl")
        if args.split in ("all", row["split"])
    ]
    sys.stdout.write(header + render(genuine, variants) + render_lossy(lossy))
    suspicious = [
        f"{row['verdict']}\t{row['provenance']}\t{sources.get(row['source'], {}).get('path', row['source'])}\t{row.get('reason', '')}"
        for row in [*genuine, *lossy]
        if stats.flagged(row)
    ]
    (work / f"suspicious-{args.label}-{args.split}.tsv").write_text(
        "\n".join(suspicious) + "\n", encoding="utf-8"
    )


# --- Command line -------------------------------------------------------------


def write_meta(work: Path, label: str, tools: Mapping[str, str], extra: Row) -> None:
    folder = work / "results" / label
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / "meta.json"
    meta = json.loads(path.read_text()) if path.exists() else {}
    meta.update(extra)
    meta["encoders"] = versions(tools)
    path.write_text(json.dumps(meta, indent=2))


def parser() -> argparse.ArgumentParser:
    top = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    commands = top.add_subparsers(dest="command", required=True)

    def add(name: str) -> argparse.ArgumentParser:
        command = commands.add_parser(name)
        command.add_argument("--work", type=Path, required=True)
        return command

    listing = add("inventory")
    listing.add_argument("--source", type=Path, required=True)
    listing.add_argument(
        "--calibrated",
        type=Path,
        help="files the detector was tuned on; kept out of the held-out set",
    )
    listing.add_argument("--seed", type=int, default=1)
    listing.add_argument(
        "--lossy",
        action="store_true",
        help="list the high-bitrate MP3 and AAC files too, after a first run",
    )
    for name in ("genuine", "run"):
        command = add(name)
        command.add_argument("--label", required=True)
        command.add_argument("--driver")
        command.add_argument(
            "--threads",
            type=int,
            default=MAX_THREADS,
            choices=range(1, MAX_THREADS + 1),
        )
        command.add_argument("--min-free-gib", type=float, default=30.0)
        command.add_argument(
            "--split", choices=("dev", "heldout", "all"), default="all"
        )
        command.add_argument(
            "--batch", type=int, default=64 if name == "genuine" else 8
        )
        if name == "genuine":
            command.add_argument(
                "--sources", type=int, help="score a stratified sample of this size"
            )
            command.add_argument(
                "--lossy",
                action="store_true",
                help="score the files listed by `inventory --lossy`",
            )
        if name == "run":
            command.add_argument("--sources", type=int, required=True)
            command.add_argument(
                "--excerpt",
                type=float,
                default=75.0,
                help="seconds of each source used",
            )
            command.add_argument(
                "--also",
                action="append",
                default=[],
                metavar="LABEL=DRIVER",
                help="score the same files with another build too",
            )
            command.add_argument(
                "--skip-used",
                action="append",
                default=[],
                metavar="LABEL",
                help="leave out every group an earlier run made variants from",
            )
            command.add_argument(
                "--variants",
                default="",
                help="only variants whose name matches this regex",
            )
    summary = add("report")
    summary.add_argument("--label", required=True)
    summary.add_argument(
        "--split", choices=("dev", "heldout", "all"), default="heldout"
    )
    summary.add_argument(
        "--verdicts", type=Path, help="output of `detector_bench rejudge`"
    )
    return top


def main(argv: Sequence[str] | None = None) -> None:
    args = parser().parse_args(argv)
    if args.command == "report":
        report(args)
        return
    if args.command == "inventory":
        inventory(args, find_tools(("ffprobe",)))
        return
    meta_path = args.work.expanduser() / "inventory-meta.json"
    if not meta_path.exists():
        raise SystemExit("Run `inventory` first")
    meta = json.loads(meta_path.read_text())
    work = prepare_work(args.work, Path(meta["root"]))
    sources = read_jsonl(work / "inventory.jsonl")
    scorer = make_scorer(driver_path(args), work, args.label, args.threads)
    if args.command == "genuine":
        name = "genuine"
        if args.lossy:
            name = "lossy"
            sources = read_jsonl(work / "lossy.jsonl")
        if args.split != "all":
            sources = [s for s in sources if s["split"] == args.split]
        if args.sources:
            if args.split == "all":
                raise SystemExit("`--sources` needs --split dev or heldout")
            sources = sample(sources, args.split, meta["seed"], args.sources)
        tools = find_tools(("ffmpeg",))
        write_meta(work, args.label, tools, {"seed": meta["seed"]})
        score_genuine(
            sources, work, args.label, scorer, args.batch, args.min_free_gib, name
        )
        return
    if args.split == "all":
        raise SystemExit("`run` needs --split dev or heldout")
    tools = find_tools(recipes.REQUIRED_TOOLS, recipes.OPTIONAL_TOOLS)
    sources = unused(sources, work, args.skip_used)
    chosen = sample(sources, args.split, meta["seed"], args.sources)
    write_meta(
        work,
        args.label,
        tools,
        {
            "seed": meta["seed"],
            "excerpt_seconds": args.excerpt,
            f"{args.split}_sources": len(chosen),
        },
    )
    also = {}
    for pair in args.also:
        name, _, driver = pair.partition("=")
        also[name] = make_scorer(Path(driver), work, name, args.threads)
        write_meta(work, name, tools, {"seed": meta["seed"]})
    score_variants(
        chosen,
        work,
        args.label,
        scorer,
        tools,
        args.excerpt,
        re.compile(args.variants),
        args.batch,
        args.min_free_gib,
        args.threads,
        also=also,
    )


if __name__ == "__main__":
    main()
