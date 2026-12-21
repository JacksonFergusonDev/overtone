"""Check the fixture exporter on temporary trees with private-looking names."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path
from typing import cast

import pytest

from collection_snapshot import FolderContents, Snapshot

SCRIPT = Path(__file__).resolve().parents[1] / "collection_snapshot.py"
FIXTURES = Path(__file__).resolve().parent / "fixtures" / "collection-import"


def run_snapshot(
    source: Path, output: Path, *args: str
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), str(source), "--output", str(output), *args],
        capture_output=True,
        text=True,
        check=False,
    )


def test_snapshot_hides_names_and_preserves_repeated_labels(tmp_path: Path) -> None:
    source = tmp_path / "Private Library"
    first_tier = source / "Artist Private" / "My Favourite"
    second_tier = source / "Unreleased Album" / "My Favourite"
    first_tier.mkdir(parents=True)
    second_tier.mkdir(parents=True)
    (source / "Private Song.MP3").write_bytes(b"Private Artist and Title")
    (first_tier / "An Exclusive.flac").touch()
    (second_tier / "B-side.MP4").touch()
    (second_tier / "cover.jpg").touch()
    (second_tier / "empty").mkdir()
    (source / ".hidden").mkdir()
    (source / ".hidden" / "hidden.wav").touch()
    (source / "System Volume Information").mkdir()
    (source / "System Volume Information" / "sidecar.wav").touch()
    (source / ".hidden.wav").touch()
    (source / "Folder.wav").mkdir()
    (source / "link.mp3").symlink_to(source / "Private Song.MP3")
    (source / "linked folder").symlink_to(first_tier, target_is_directory=True)

    default_output = tmp_path / "structure.json"
    result = run_snapshot(source, default_output)
    assert result.returncode == 0, result.stdout + result.stderr
    serialized = default_output.read_text()
    for private in (
        "Private",
        "Unreleased Album",
        "Exclusive",
        "B-side",
        "My Favourite",
        "Folder.wav",
        "linked folder",
        str(tmp_path),
    ):
        assert private not in serialized

    snapshot = json.loads(serialized)
    assert snapshot == {
        "schema_version": 1,
        "root": {
            "audio_files": 1,
            "folders": [
                {
                    "label": "folder-0001",
                    "audio_files": 0,
                    "folders": [
                        {"label": "folder-0002", "audio_files": 1, "folders": []}
                    ],
                },
                {"label": "folder-0003", "audio_files": 0, "folders": []},
                {
                    "label": "folder-0004",
                    "audio_files": 0,
                    "folders": [
                        {
                            "label": "folder-0002",
                            "audio_files": 1,
                            "folders": [
                                {
                                    "label": "folder-0005",
                                    "audio_files": 0,
                                    "folders": [],
                                }
                            ],
                        }
                    ],
                },
            ],
        },
    }
    second_output = tmp_path / "second.json"
    result = run_snapshot(source, second_output)
    assert result.returncode == 0, result.stdout + result.stderr
    assert second_output.read_bytes() == default_output.read_bytes()

    approved_output = tmp_path / "approved.json"
    result = run_snapshot(source, approved_output, "--keep-label", "My Favourite")
    assert result.returncode == 0, result.stdout + result.stderr
    approved = approved_output.read_text()
    assert approved.count('"label": "My Favourite"') == 2
    assert "Artist Private" not in approved

    local_output = tmp_path / "local.json"
    result = run_snapshot(source, local_output, "--keep-folder-names")
    assert result.returncode == 0, result.stdout + result.stderr
    local = local_output.read_text()
    assert '"label": "Artist Private"' in local
    assert '"label": "Unreleased Album"' in local
    assert local.count('"label": "My Favourite"') == 2
    for private in (
        "Private Library",
        "Private Song",
        "Private Artist and Title",
        "Exclusive",
        "B-side",
        str(tmp_path),
    ):
        assert private not in local


def test_refuses_writes_into_source_and_over_existing_file(tmp_path: Path) -> None:
    source = tmp_path / "source"
    source.mkdir()
    alias = tmp_path / "alias"
    alias.symlink_to(source, target_is_directory=True)
    existing = tmp_path / "existing.json"
    existing.write_text("keep me")

    result = run_snapshot(source, alias / "inside.json")
    assert result.returncode != 0, result.stdout + result.stderr
    assert "outside the source folder" in result.stderr
    assert not (source / "inside.json").exists()

    result = run_snapshot(source, existing)
    assert result.returncode != 0, result.stdout + result.stderr
    assert "output already exists" in result.stderr
    assert existing.read_text() == "keep me"

    result = run_snapshot(tmp_path / "missing", tmp_path / "empty.json")
    assert result.returncode != 0, result.stdout + result.stderr
    assert not (tmp_path / "empty.json").exists()


@pytest.mark.parametrize(
    "case", ["repeated-tiers", "flat-downloads", "genre-aliases", "era-and-gig"]
)
def test_synthetic_snapshot_round_trip(tmp_path: Path, case: str) -> None:
    fixture = cast(Snapshot, json.loads((FIXTURES / f"{case}.json").read_text()))

    def create_tree(directory: Path, contents: FolderContents) -> None:
        directory.mkdir()
        for index in range(contents["audio_files"]):
            (directory / f"track-{index}.wav").touch()
        for folder in contents["folders"]:
            create_tree(directory / folder["label"], folder)

    source = tmp_path / "source"
    create_tree(source, fixture["root"])
    output = tmp_path / "snapshot.json"
    result = run_snapshot(source, output, "--keep-folder-names")
    assert result.returncode == 0, result.stdout + result.stderr
    assert json.loads(output.read_text()) == fixture
