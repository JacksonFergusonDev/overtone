#!/usr/bin/env -S uv run --script
# /// script
# requires-python = "==3.12.*"
# dependencies = [
#     "coremltools==9.0",
#     "torch==2.7.0",
#     "numpy==2.2.6",
#     "beat-this",
#     "einops",
#     "rotary-embedding-torch",
#     "pyyaml",
# ]
# ///
"""Convert the Beat This! small network to a compiled fp16 Core ML model.

usage: scripts/convert-beat-this-coreml.py

Downloads the upstream `small0` checkpoint (MIT, CPJKU/beat_this), checks it
against the pinned SHA-256, converts the network with a fixed
`[1, 1500, 128]` input, compiles it with `xcrun coremlcompiler`, and writes
crates/audio/models/beat-this-small.mlmodelc plus its lines in
crates/audio/models/SHA256SUMS. The macOS (Apple silicon) build embeds it.

Based on `scripts/convert_beatthis_coreml.py` from tillt/BeatIt (MIT).

Why the pins: coremltools 9.0 fails on NumPy 2.5 (`int()` of a one-element
array) and is untested with Torch 2.15. The model is fp16 because an fp16
ML Program plans every op on the Neural Engine, while the fp32 one runs on
the GPU only (engineering/decisions/apple-on-device-ai.md).

The input is the `mel_spectrogram` the `beat-this` crate produces, one
1500-frame chunk (30 s at 50 fps); the outputs are `beat_logits` and
`downbeat_logits`, one value per frame. Overtone zero-pads shorter chunks.
Overtone's own tests check the result against the rten build of the network.
"""

import hashlib
import inspect
import os
import shutil
import subprocess
import tempfile
import urllib.request
from typing import Any

import coremltools as ct
import torch
from beat_this.model.beat_tracker import BeatThis
from beat_this.utils import replace_state_dict_key

CHECKPOINT_URL = (
    "https://cloud.cp.jku.at/public.php/dav/files/7ik4RrBKTS273gp/small0.ckpt"
)
CHECKPOINT_SHA256 = "6074be2c4d490c5f6101fcc374a1ec72ae93456e23bb6019783b849f5dc7d47b"
TIME_STEPS = 1500
N_MELS = 128

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MODELS = os.path.join(ROOT, "crates", "audio", "models")
NAME = "beat-this-small.mlmodelc"


class Wrapper(torch.nn.Module):  # type: ignore[misc]
    def __init__(self, model: Any) -> None:
        super().__init__()
        self.model = model.eval()

    def forward(self, x: Any) -> Any:
        # x: (batch, time, mels)
        out = self.model(x)
        return out["beat"].squeeze(0), out["downbeat"].squeeze(0)


def sha256(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 16), b""):
            digest.update(block)
    return digest.hexdigest()


def load(path: str) -> Any:
    checkpoint = torch.load(path, map_location="cpu", weights_only=True)
    hparams = {
        k: v
        for k, v in checkpoint["hyper_parameters"].items()
        if k in set(inspect.signature(BeatThis).parameters)
    }
    model = BeatThis(**hparams)
    model.load_state_dict(
        replace_state_dict_key(checkpoint["state_dict"], "model.", "")
    )
    return model.eval()


def main() -> None:
    with tempfile.TemporaryDirectory() as work:
        ckpt = os.path.join(work, "small0.ckpt")
        urllib.request.urlretrieve(CHECKPOINT_URL, ckpt)
        if sha256(ckpt) != CHECKPOINT_SHA256:
            raise SystemExit("the small0 checkpoint doesn't match its pinned SHA-256")

        wrapper = Wrapper(load(ckpt))
        example = torch.randn(1, TIME_STEPS, N_MELS)
        with torch.no_grad():
            wrapper(example)
        traced = torch.jit.trace(wrapper, example, check_trace=False)
        model = ct.convert(
            traced,
            inputs=[ct.TensorType(name="mel_spectrogram", shape=example.shape)],
            outputs=[
                ct.TensorType(name="beat_logits"),
                ct.TensorType(name="downbeat_logits"),
            ],
            minimum_deployment_target=ct.target.macOS14,
            compute_precision=ct.precision.FLOAT16,
            convert_to="mlprogram",
        )
        package = os.path.join(work, "BeatThis_small0.mlpackage")
        model.save(package)

        compiled = os.path.join(work, "compiled")
        os.makedirs(compiled)
        subprocess.run(
            ["xcrun", "coremlcompiler", "compile", package, compiled], check=True
        )
        built = os.path.join(compiled, "BeatThis_small0.mlmodelc")

        out = os.path.join(MODELS, NAME)
        shutil.rmtree(out, ignore_errors=True)
        shutil.copytree(built, out)

    sums = []
    for directory, _, files in sorted(os.walk(out)):
        for name in sorted(files):
            path = os.path.join(directory, name)
            sums.append(f"{sha256(path)}  {os.path.relpath(path, MODELS)}")

    # SHA256SUMS also lists other models; keep their lines.
    sums_path = os.path.join(MODELS, "SHA256SUMS")
    with open(sums_path) as file:
        others = [line for line in file.read().splitlines() if f"  {NAME}/" not in line]
    with open(sums_path, "w") as file:
        file.write("\n".join(others + sums) + "\n")
    print("\n".join(sums))


if __name__ == "__main__":
    main()
