"""Export the four Open-Unmix `umxhq` stem networks to fixed 20 s FP32 ONNX.

usage: uv run --directory scripts --locked --group umxhq python export_umxhq_onnx.py [--check] <output_dir>

Downloads the MIT-licensed `umxhq` weights from Zenodo via `openunmix`,
exports each stem (`vocals`, `drums`, `bass`, `other`) with fixed input shape
`[1, 2, 2049, 860]` (20 s at 44.1 kHz, hop 1024, opset 17) for pure-Rust
`rten` inference, and prints their size, SHA-256, and BLAKE3 hashes.

With `--check`, it exits non-zero unless every file's BLAKE3 matches the hash
pinned in `crates/audio/src/analysis/activity.rs`. The Track map models
workflow (`.github/workflows/models.yml`) runs it this way before publishing
the files to the `models-umxhq-v1` release.

The export is byte-for-byte reproducible only with the `umxhq` group's pins
(torch 2.15.0 on Apple silicon macOS): other torch versions write different
bytes for the same weights, so their hashes won't match the pins.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
from pathlib import Path

TARGETS = ("vocals", "drums", "bass", "other")
CHUNK_FRAMES = 860
ACTIVITY_RS = (
    Path(__file__).resolve().parent.parent
    / "crates"
    / "audio"
    / "src"
    / "analysis"
    / "activity.rs"
)
PIN_PATTERN = re.compile(
    r'name:\s*"(umxhq_[a-z]+\.onnx)",\s*blake3:\s*"([0-9a-f]{64})"'
)


def pinned_hashes(source: str) -> dict[str, str]:
    """The BLAKE3 hash pinned for each `umxhq_*.onnx` file in `activity.rs`."""
    return dict(PIN_PATTERN.findall(source))


def mismatches(found: dict[str, str], pinned: dict[str, str]) -> list[str]:
    """Describes each exported file whose hash differs from its pin, and each
    target with no pin or no exported file."""
    problems = []
    for name in (f"umxhq_{target}.onnx" for target in TARGETS):
        if name not in pinned:
            problems.append(f"{name}: no pinned hash in {ACTIVITY_RS.name}")
        elif name not in found:
            problems.append(f"{name}: not exported")
        elif found[name] != pinned[name]:
            problems.append(
                f"{name}: blake3 {found[name]} doesn't match pinned {pinned[name]}"
            )
    return problems


def file_hashes(path: str) -> tuple[str, str]:
    """SHA-256 and BLAKE3 of the file at `path`, as hex."""
    import blake3

    sha = hashlib.sha256()
    b3 = blake3.blake3()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 16), b""):
            sha.update(block)
            b3.update(block)
    return sha.hexdigest(), b3.hexdigest()


def export(out_dir: str) -> dict[str, str]:
    """Exports the four stems to `out_dir` and returns each file's BLAKE3."""
    import torch
    from openunmix import utils

    os.makedirs(out_dir, exist_ok=True)
    sep = utils.load_separator(
        model_str_or_path="umxhq",
        targets=list(TARGETS),
        niter=0,
        residual=False,
        device="cpu",
    )
    sep.eval()
    dummy = torch.randn(1, 2, 2049, CHUNK_FRAMES)

    found = {}
    for target in TARGETS:
        name = f"umxhq_{target}.onnx"
        dest = os.path.join(out_dir, name)
        torch.onnx.export(
            sep.target_models[target],
            (dummy,),
            dest,
            input_names=["mag_spec"],
            output_names=["stem_mag"],
            opset_version=17,
            dynamo=False,
        )
        sha, b3 = file_hashes(dest)
        print(f"{name}  {os.path.getsize(dest)} bytes  sha256={sha}  blake3={b3}")
        found[name] = b3
    return found


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Export the four umxhq stems to fixed 20 s ONNX."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="fail unless every file matches the hash pinned in activity.rs",
    )
    parser.add_argument("output_dir")
    args = parser.parse_args()

    # Read the pins before the slow export, so a format change fails fast.
    pinned = pinned_hashes(ACTIVITY_RS.read_text()) if args.check else {}
    if args.check and len(pinned) != len(TARGETS):
        raise SystemExit(
            f"found {len(pinned)} umxhq pins in {ACTIVITY_RS}, expected {len(TARGETS)}"
        )
    found = export(args.output_dir)
    if not args.check:
        return
    problems = mismatches(found, pinned)
    if problems:
        raise SystemExit("\n".join(problems))
    print(f"All {len(TARGETS)} files match the hashes pinned in {ACTIVITY_RS.name}.")


if __name__ == "__main__":
    main()
