"""Offline tests for fetch_free_music.py: a fake Archive stands in for the network."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any, BinaryIO

import pytest

import fetch_free_music as ffm

AUDIO = b"fLaC" + b"\x00" * 1_500_000
MD5 = hashlib.md5(AUDIO).hexdigest()


def file_entry(name: str, **overrides: str) -> dict[str, str]:
    entry = {
        "name": name,
        "format": "Flac",
        "source": "original",
        "size": str(len(AUDIO)),
        "md5": MD5,
        "length": "240.5",
        "title": name.removesuffix(".flac"),
    }
    entry.update(overrides)
    return entry


def item_meta(license_url: str, files: list[dict[str, str]]) -> dict[str, Any]:
    return {
        "metadata": {
            "title": "An EP",
            "creator": "An Artist",
            "licenseurl": license_url,
        },
        "files": files,
    }


BY = "http://creativecommons.org/licenses/by/4.0/"
NO_DERIVS = "http://creativecommons.org/licenses/by-nc-nd/3.0/"


class FakeArchive:
    def __init__(
        self, items: dict[str, dict[str, Any]], payload: bytes = AUDIO
    ) -> None:
        self.items = items
        self.payload = payload
        self.downloads: list[str] = []

    def search(self, query: str, rows: int) -> list[str]:
        return list(self.items)

    def metadata(self, identifier: str) -> dict[str, Any]:
        return self.items[identifier]

    def download(self, url: str, out: BinaryIO) -> None:
        self.downloads.append(url)
        out.write(self.payload)


def args_for(dest: Path, *extra: str) -> Any:
    return ffm.parse_args(
        ["--dest", str(dest), "--delay", "0", "--subject", "techno", *extra]
    )


def run(dest: Path, archive: FakeArchive, home: Path, *extra: str) -> int:
    return ffm.run(args_for(dest, *extra), archive, sleep=lambda _: None, home=home)


@pytest.mark.parametrize(
    ("url", "code"),
    [
        ("http://creativecommons.org/licenses/by-nc-sa/3.0/", "by-nc-sa"),
        ("https://creativecommons.org/licenses/by/4.0/", "by"),
        ("http://creativecommons.org/publicdomain/zero/1.0/", "cc0"),
        ("http://creativecommons.org/licenses/publicdomain/", "public-domain"),
        ("http://creativecommons.org/publicdomain/mark/1.0/", "public-domain"),
        ("http://example.com/all-rights-reserved", None),
        ("", None),
    ],
)
def test_license_code(url: str, code: str | None) -> None:
    assert ffm.license_code(url) == code


@pytest.mark.parametrize(
    ("name", "expected"),
    [
        ("01 Track.flac", "01 Track.flac"),
        ("../../etc/passwd", "passwd"),
        ("disc1/02 Track.flac", "02 Track.flac"),
        ("..\\evil.flac", "evil.flac"),
        (".hidden.flac", "hidden.flac"),
        ("a:b.flac", "a_b.flac"),
        ("..", None),
        ("", None),
    ],
)
def test_safe_name(name: str, expected: str | None) -> None:
    assert ffm.safe_name(name) == expected


@pytest.mark.parametrize(
    ("value", "seconds"),
    [
        ("240.5", 240.5),
        ("4:05", 245.0),
        ("1:02:03", 3723.0),
        ("", None),
        ("n/a", None),
        (None, None),
    ],
)
def test_parse_length(value: object, seconds: float | None) -> None:
    assert ffm.parse_length(value) == seconds


def test_build_query_asks_for_flac_only_when_mp3_is_not_wanted() -> None:
    assert "format:(Flac)" in ffm.build_query(["techno"], "netlabels", ["flac"])
    assert "format:(Flac)" not in ffm.build_query(
        ["techno"], "netlabels", ["flac", "mp3"]
    )


def test_select_files_applies_the_limits() -> None:
    files = [
        file_entry("ok.flac"),
        file_entry("short.flac", length="30"),
        file_entry("long.flac", length="5000"),
        file_entry("tiny.flac", size="1000"),
        file_entry("huge.flac", size=str(500_000_000)),
        file_entry("derived.mp3", format="VBR MP3", source="derivative"),
        file_entry("cover.jpg", format="JPEG"),
    ]
    picked = ffm.select_files(
        "id", item_meta(BY, files), ["flac"], ffm.DEFAULT_LICENSES, 120_000_000
    )
    assert [c.name for c in picked] == ["ok.flac"]
    assert picked[0].license == "by"
    assert picked[0].artist == "An Artist"


def test_select_files_rejects_licences_that_are_not_allowed() -> None:
    meta = item_meta(NO_DERIVS, [file_entry("a.flac")])
    assert ffm.select_files("id", meta, ["flac"], ffm.DEFAULT_LICENSES, 10**9) == []
    assert len(ffm.select_files("id", meta, ["flac"], ffm.ALL_LICENSES, 10**9)) == 1


def test_select_files_keeps_original_mp3_but_not_derived_mp3() -> None:
    files = [
        file_entry("orig.mp3", format="MP3"),
        file_entry("derived.mp3", format="VBR MP3", source="derivative"),
    ]
    picked = ffm.select_files(
        "id", item_meta(BY, files), ["mp3"], ffm.DEFAULT_LICENSES, 10**9
    )
    assert [c.name for c in picked] == ["orig.mp3"]


def test_pick_evenly_spreads_across_the_list() -> None:
    assert ffm.pick_evenly(list(range(10)), 2) == [0, 5]
    assert ffm.pick_evenly([1, 2], 5) == [1, 2]
    assert ffm.pick_evenly([], 3) == []


def test_refuses_protected_destinations(tmp_path: Path) -> None:
    music = tmp_path / "Music"
    music.mkdir()
    with pytest.raises(SystemExit, match="refusing"):
        ffm.check_destination(music / "sub", tmp_path)
    with pytest.raises(SystemExit, match="refusing"):
        ffm.check_destination(tmp_path / "Library" / "Pioneer" / "rekordbox", tmp_path)
    ffm.check_destination(tmp_path / "repo" / "local" / "free-music", tmp_path)


def test_download_writes_files_and_manifest(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive(
        {"rel1": item_meta(BY, [file_entry("a.flac"), file_entry("b.flac")])}
    )
    assert run(dest, archive, tmp_path, "--count", "2") == 0

    assert (dest / "rel1" / "a.flac").read_bytes() == AUDIO
    manifest = json.loads((dest / "manifest.json").read_text())
    assert [t["path"] for t in manifest["tracks"]] == ["rel1/a.flac", "rel1/b.flac"]
    track = manifest["tracks"][0]
    assert track["license"] == "by"
    assert track["sha256"] == hashlib.sha256(AUDIO).hexdigest()
    assert track["source_url"] == "https://archive.org/download/rel1/a.flac"
    assert not list(dest.rglob("*.part"))


def test_never_overwrites_a_file_the_user_already_has(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    mine = dest / "rel1" / "a.flac"
    mine.parent.mkdir(parents=True)
    mine.write_bytes(b"my own recording")
    unrelated = dest / "notes.txt"
    unrelated.write_text("keep me")

    archive = FakeArchive({"rel1": item_meta(BY, [file_entry("a.flac")])})
    assert run(dest, archive, tmp_path, "--count", "1") == 0

    assert mine.read_bytes() == b"my own recording"
    assert unrelated.read_text() == "keep me"
    assert archive.downloads == []
    assert not (dest / "manifest.json").exists()


def test_rerun_is_a_no_op_once_the_target_is_met(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive(
        {"rel1": item_meta(BY, [file_entry("a.flac"), file_entry("b.flac")])}
    )
    run(dest, archive, tmp_path, "--count", "2")
    archive.downloads.clear()

    assert run(dest, archive, tmp_path, "--count", "2") == 0
    assert archive.downloads == []


def test_raising_the_count_adds_only_new_tracks(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive(
        {
            "rel1": item_meta(BY, [file_entry("a.flac")]),
            "rel2": item_meta(BY, [file_entry("b.flac")]),
        }
    )
    run(dest, archive, tmp_path, "--count", "1")
    run(dest, archive, tmp_path, "--count", "2")

    manifest = json.loads((dest / "manifest.json").read_text())
    assert sorted(t["path"] for t in manifest["tracks"]) == [
        "rel1/a.flac",
        "rel2/b.flac",
    ]
    assert archive.downloads.count("https://archive.org/download/rel1/a.flac") == 1


def test_a_bad_checksum_is_discarded(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive(
        {"rel1": item_meta(BY, [file_entry("a.flac")])}, payload=b"x" * len(AUDIO)
    )
    assert run(dest, archive, tmp_path, "--count", "1") == 0

    assert not (dest / "rel1" / "a.flac").exists()
    assert not list(dest.rglob("*.part"))
    assert not (dest / "manifest.json").exists()


def test_dry_run_downloads_nothing_and_creates_nothing(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive({"rel1": item_meta(BY, [file_entry("a.flac")])})
    assert run(dest, archive, tmp_path, "--count", "1", "--dry-run") == 0
    assert archive.downloads == []
    assert not dest.exists()


def test_a_manifest_it_did_not_write_is_left_alone(tmp_path: Path) -> None:
    dest = tmp_path / "local" / "free-music"
    dest.mkdir(parents=True)
    foreign = dest / "manifest.json"
    foreign.write_text("not json at all")
    archive = FakeArchive({"rel1": item_meta(BY, [file_entry("a.flac")])})

    with pytest.raises(SystemExit, match="not overwritten"):
        run(dest, archive, tmp_path, "--count", "1")
    assert foreign.read_text() == "not json at all"
    assert archive.downloads == []


def test_path_traversal_in_an_archive_file_name_stays_inside_the_destination(
    tmp_path: Path,
) -> None:
    dest = tmp_path / "local" / "free-music"
    archive = FakeArchive({"rel1": item_meta(BY, [file_entry("../../escape.flac")])})
    run(dest, archive, tmp_path, "--count", "1")

    assert (dest / "rel1" / "escape.flac").is_file()
    assert not (tmp_path / "escape.flac").exists()
