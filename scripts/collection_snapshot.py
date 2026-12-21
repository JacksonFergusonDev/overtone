"""Export folder structure and direct audio counts without song information."""

from __future__ import annotations

import argparse
import json
import os
from dataclasses import dataclass, field
from pathlib import Path
from tempfile import NamedTemporaryFile
from typing import TypedDict

# Match crates/model/src/track.rs and crates/core/src/scan/walk.rs.
AUDIO_SUFFIXES = frozenset(
    {
        ".flac",
        ".wav",
        ".wave",
        ".aif",
        ".aiff",
        ".aifc",
        ".mp3",
        ".m4a",
        ".aac",
        ".alac",
        ".mp4",
    }
)
SKIPPED_NAMES = frozenset({"$RECYCLE.BIN", "System Volume Information"})


class FolderContents(TypedDict):
    audio_files: int
    folders: list[Folder]


class Folder(FolderContents):
    label: str


class Snapshot(TypedDict):
    schema_version: int
    root: FolderContents


@dataclass
class FolderLabels:
    keep: frozenset[str]
    keep_folder_names: bool = False
    pseudonyms: dict[str, str] = field(default_factory=dict, init=False)
    next_number: int = field(default=1, init=False)

    def for_name(self, name: str) -> str:
        if self.keep_folder_names or name in self.keep:
            return name
        if name not in self.pseudonyms:
            while True:
                candidate = f"folder-{self.next_number:04d}"
                self.next_number += 1
                if candidate not in self.keep:
                    self.pseudonyms[name] = candidate
                    break
        return self.pseudonyms[name]


def describe_folder(directory: Path, labels: FolderLabels) -> FolderContents:
    audio_files = 0
    folders: list[Folder] = []
    with os.scandir(directory) as entries:
        for entry in sorted(entries, key=lambda item: item.name):
            if entry.name.startswith(".") or entry.name in SKIPPED_NAMES:
                continue
            if entry.is_dir(follow_symlinks=False):
                label = labels.for_name(entry.name)
                child = describe_folder(Path(entry.path), labels)
                folders.append(
                    {
                        "label": label,
                        "audio_files": child["audio_files"],
                        "folders": child["folders"],
                    }
                )
            elif Path(entry.name).suffix.lower() in AUDIO_SUFFIXES and entry.is_file(
                follow_symlinks=False
            ):
                try:
                    entry.path.encode("utf-8")
                except UnicodeEncodeError:
                    continue  # Overtone cannot index this path.
                audio_files += 1
    return {"audio_files": audio_files, "folders": folders}


def write_snapshot(snapshot: Snapshot, output: Path) -> None:
    """Publish a complete private file and fail if the destination exists."""
    temporary_path: Path | None = None
    try:
        with NamedTemporaryFile(
            mode="w", encoding="utf-8", dir=output.parent, delete=False
        ) as stream:
            temporary_path = Path(stream.name)
            json.dump(snapshot, stream, indent=2)
            stream.write("\n")
        os.link(temporary_path, output)
    finally:
        if temporary_path is not None:
            temporary_path.unlink()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="audio folder to inspect in place")
    parser.add_argument(
        "--output", type=Path, required=True, help="new JSON file outside the source"
    )
    label_options = parser.add_mutually_exclusive_group()
    label_options.add_argument(
        "--keep-folder-names",
        action="store_true",
        help="retain all folder labels in a private snapshot",
    )
    label_options.add_argument(
        "--keep-label",
        action="append",
        default=[],
        help="retain an exact folder label everywhere it occurs (repeat for each approved label)",
    )
    args = parser.parse_args()
    try:
        source = args.source.resolve(strict=True)
        output = args.output.parent.resolve(strict=True) / args.output.name
        if any(source.samefile(parent) for parent in output.parents):
            parser.error("output must be outside the source folder")
        if output.exists() or output.is_symlink():
            parser.error("output already exists")
        keep = frozenset(args.keep_label)
        if any(
            not label or label in {".", ".."} or "/" in label or "\\" in label
            for label in keep
        ):
            parser.error("each --keep-label must be a single folder name")
        snapshot: Snapshot = {
            "schema_version": 1,
            "root": describe_folder(
                source, FolderLabels(keep, keep_folder_names=args.keep_folder_names)
            ),
        }
        write_snapshot(snapshot, output)
    except OSError as exc:
        parser.error(exc.strerror or "could not complete snapshot")


if __name__ == "__main__":
    main()
