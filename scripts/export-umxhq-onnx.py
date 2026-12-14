"""Export the four Open-Unmix `umxhq` stem networks to fixed 20 s FP32 ONNX.

usage: python scripts/export-umxhq-onnx.py <output_dir>

Downloads the MIT-licensed `umxhq` weights from Zenodo via `openunmix`,
exports each stem (`vocals`, `drums`, `bass`, `other`) with fixed input shape
`[1, 2, 2049, 860]` (20 s at 44.1 kHz, hop 1024, opset 17) for pure-Rust
`rten` inference, and prints their SHA-256 and BLAKE3 hashes for pinning in
`crates/audio/src/analysis/activity.rs`.
"""

import hashlib
import os
import sys

import torch
from openunmix import utils

TARGETS = ("vocals", "drums", "bass", "other")
CHUNK_FRAMES = 860


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 16), b""):
            digest.update(block)
    return digest.hexdigest()


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("usage: python scripts/export-umxhq-onnx.py <output_dir>")
    out_dir = sys.argv[1]
    os.makedirs(out_dir, exist_ok=True)

    try:
        import blake3
    except ImportError:
        blake3 = None

    sep = utils.load_separator(
        model_str_or_path="umxhq",
        targets=list(TARGETS),
        niter=0,
        residual=False,
        device="cpu",
    )
    sep.eval()
    dummy = torch.randn(1, 2, 2049, CHUNK_FRAMES)

    for name in TARGETS:
        mod = sep.target_models[name]
        dest = os.path.join(out_dir, f"umxhq_{name}.onnx")
        torch.onnx.export(
            mod,
            (dummy,),
            dest,
            input_names=["mag_spec"],
            output_names=["stem_mag"],
            opset_version=17,
            dynamo=False,
        )
        size = os.path.getsize(dest)
        sha = sha256_file(dest)
        if blake3 is not None:
            with open(dest, "rb") as file:
                b3 = blake3.blake3(file.read()).hexdigest()
        else:
            b3 = "(install blake3)"
        print(f"umxhq_{name}.onnx  {size} bytes  sha256={sha}  blake3={b3}")


if __name__ == "__main__":
    main()
