#!/usr/bin/env -S uv run --script
# /// script
# requires-python = "==3.12.*"
# dependencies = [
#     "coremltools==9.0",
#     "torch==2.15.0",
#     "onnx==1.23.2",
#     "onnxruntime==1.32.0",
#     "numpy==2.5.5",
# ]
# ///
"""Convert lossprint's ONNX model to a compiled Core ML model.

usage: scripts/convert-lossprint-coreml.py [path/to/model.onnx]

Without an argument it reads the model.onnx that Cargo unpacked for the
lossprint crate Overtone depends on. It writes one compiled fp16 ML Program
per frame count, crates/audio/models/lossprint-<frames>.mlmodelc, which the
macOS build embeds, and crates/audio/models/SHA256SUMS with the SHA-256 of
each file. The two models share the same weights file byte for byte, which
the script checks, so the build embeds it once.

Why it re-implements the network: onnx2torch has no LSTM converter, so the
network is written out in PyTorch below and the ONNX weights are loaded into
it, then checked against onnxruntime before conversion. Two workarounds for
coremltools 9.0, found in the spike (engineering/spikes/quality-detection-
survey.md, "Core ML conversion"):

- The bitrate head is written as exp(x * ln 2) rather than 2 ** x, which
  converted about 50 times wrong.
- Fully dynamic frame counts broke the converter, and enumerated shapes
  convert but keep the model off the Neural Engine (15 ms per window instead
  of 4 ms on the M3), so there is one fixed-shape model for each frame count
  a 14.5 s window produces: 1245 (44.1 kHz family) and 1356 (48 kHz family).
  Other lengths (short tracks, unusual sample rates) keep using tract.

The fp16 output is checked against onnxruntime on synthetic spectrograms;
Overtone's own test (`lossprint_coreml_matches_tract`) checks it on real audio.
"""

import glob
import hashlib
import math
import os
import shutil
import subprocess
import sys
import tempfile
from typing import Any

import coremltools as ct
import numpy as np
import onnx
import onnxruntime as ort
import torch
from onnx import numpy_helper
from torch import nn

ONNX_SHA256 = "ca86c67b4035485a9c1a3b3120b4a555cb7af87b4dd28837c46b297f82c48e7d"
FRAME_COUNTS = (1245, 1356)
OUTPUTS = ("transcode_probability", "family_probability", "bitrate_kbps")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MODELS = os.path.join(ROOT, "crates", "audio", "models")
# fp16 tolerances on synthetic input; the spike measured 0.0021 and 0.43%.
MAX_PROBABILITY_DIFF = 0.01
MAX_BITRATE_REL_DIFF = 0.02


class Net(nn.Module):  # type: ignore[misc]
    """lossprint's CRNN: four conv blocks, two bidirectional LSTMs, three heads."""

    def __init__(self) -> None:
        super().__init__()
        channels = [4, 32, 64, 128, 128]
        pools = [(4, 2), (4, 2), (4, 2), (4, 1)]
        self.convs = nn.ModuleList(
            nn.Conv2d(channels[i], channels[i + 1], 3, padding=1) for i in range(4)
        )
        self.pools = nn.ModuleList(nn.MaxPool2d(p, p) for p in pools)
        self.lstm1 = nn.LSTM(512, 128, bidirectional=True)
        self.lstm2 = nn.LSTM(256, 128, bidirectional=True)
        self.fc = nn.Linear(512, 256)
        self.head_p = nn.Linear(256, 1)
        self.head_fam = nn.Linear(256, 7)
        self.head_kbps = nn.Linear(256, 1)

    def forward(self, x: Any) -> Any:
        for conv, pool in zip(self.convs, self.pools, strict=False):
            x = pool(torch.relu(conv(x)))
        # (1, 128, 4, T) -> (T, 1, 512), channel-major like the ONNX reshape.
        x = x.permute(3, 0, 1, 2).flatten(2)
        x, _ = self.lstm1(x)
        x, _ = self.lstm2(x)
        x = torch.cat([x.mean(0), x.amax(0)], 1)
        h = torch.relu(self.fc(x))
        probability = torch.sigmoid(self.head_p(h)).squeeze(1)
        families = torch.softmax(self.head_fam(h), 1)
        bitrate = torch.exp(self.head_kbps(h).squeeze(1) * math.log(2.0)) * 64.0
        return probability, families, bitrate


def load(path: str) -> Any:
    graph = onnx.load(path).graph
    weights = {
        init.name: torch.from_numpy(numpy_helper.to_array(init).copy())
        for init in graph.initializer
    }
    state = {}
    for i, name in enumerate(
        ["onnx::Conv_383", "onnx::Conv_386", "onnx::Conv_389", "onnx::Conv_392"]
    ):
        state[f"convs.{i}.weight"] = weights[name]
        state[f"convs.{i}.bias"] = weights[f"onnx::Conv_{int(name[-3:]) + 1}"]

    def reorder(gates: Any) -> Any:
        # ONNX orders LSTM gates i, o, f, c; PyTorch orders them i, f, g, o.
        i, o, f, c = gates.chunk(4, 0)
        return torch.cat([i, f, c, o], 0)

    lstms = {
        "lstm1": ("onnx::LSTM_436", "onnx::LSTM_437", "onnx::LSTM_438"),
        "lstm2": ("onnx::LSTM_479", "onnx::LSTM_480", "onnx::LSTM_481"),
    }
    for tag, (bias, w_ih, w_hh) in lstms.items():
        for direction, suffix in enumerate(["", "_reverse"]):
            state[f"{tag}.weight_ih_l0{suffix}"] = reorder(weights[w_ih][direction])
            state[f"{tag}.weight_hh_l0{suffix}"] = reorder(weights[w_hh][direction])
            state[f"{tag}.bias_ih_l0{suffix}"] = reorder(weights[bias][direction][:512])
            state[f"{tag}.bias_hh_l0{suffix}"] = reorder(weights[bias][direction][512:])
    for ours, theirs in [
        ("fc", "fc.0"),
        ("head_p", "head_p"),
        ("head_fam", "head_fam"),
        ("head_kbps", "head_kbps"),
    ]:
        state[f"{ours}.weight"] = weights[f"model.{theirs}.weight"]
        state[f"{ours}.bias"] = weights[f"model.{theirs}.bias"]
    net = Net()
    net.load_state_dict(state)
    return net.eval()


def sha256(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(1 << 16), b""):
            digest.update(block)
    return digest.hexdigest()


def synthetic(frames: int, seed: int) -> list[Any]:
    """Spectrogram-like planes: noise around a level, plus the silence floor."""
    rng = np.random.default_rng(seed)
    shape = (1, 4, 1024, frames)
    inputs = [
        rng.normal(rng.uniform(-1.5, 0.5), rng.uniform(0.2, 1.0), shape)
        for _ in range(6)
    ]
    inputs.append(np.full(shape, -2.0))
    return [x.clip(-2.0, 0.8).astype(np.float32) for x in inputs]


def default_onnx() -> str:
    pattern = os.path.expanduser(
        "~/.cargo/registry/src/*/lossprint-1.1.0/model/model.onnx"
    )
    found = sorted(glob.glob(pattern))
    if not found:
        sys.exit("lossprint 1.1.0 isn't unpacked; run `cargo fetch` or pass model.onnx")
    return found[0]


def main() -> None:
    source = sys.argv[1] if len(sys.argv) > 1 else default_onnx()
    if sha256(source) != ONNX_SHA256:
        sys.exit(f"{source} isn't the lossprint 1.1.0 model (SHA-256 mismatch)")
    net = load(source)
    session = ort.InferenceSession(source)

    for frames in FRAME_COUNTS:
        for x in synthetic(frames, frames):
            reference = session.run(None, {"spectrogram": x})
            with torch.no_grad():
                ours = net(torch.from_numpy(x))
            worst = max(
                float(np.abs(a.numpy() - b).max())
                for a, b in zip(ours, reference, strict=False)
            )
            assert worst < 1e-4, (
                f"PyTorch port differs from ONNX by {worst} at {frames} frames"
            )
    print("PyTorch port matches onnxruntime")

    os.makedirs(MODELS, exist_ok=True)
    sums = []
    for frames in FRAME_COUNTS:
        out = os.path.join(MODELS, f"lossprint-{frames}.mlmodelc")
        convert(net, session, frames, out)
        for directory, _, files in sorted(os.walk(out)):
            for name in sorted(files):
                path = os.path.join(directory, name)
                sums.append(f"{sha256(path)}  {os.path.relpath(path, MODELS)}")
    weights = [
        os.path.join(MODELS, f"lossprint-{f}.mlmodelc", "weights", "weight.bin")
        for f in FRAME_COUNTS
    ]
    assert len({sha256(w) for w in weights}) == 1, "the models' weights differ"
    # SHA256SUMS also lists other models (Beat This!); keep their lines.
    sums_path = os.path.join(MODELS, "SHA256SUMS")
    others = []
    if os.path.exists(sums_path):
        with open(sums_path) as file:
            others = [
                line for line in file.read().splitlines() if "  lossprint-" not in line
            ]
    with open(sums_path, "w") as file:
        file.write("\n".join(sums + others) + "\n")
    print("\n".join(sums))


def convert(net: Any, session: Any, frames: int, out: str) -> None:
    example = torch.from_numpy(synthetic(frames, 0)[0])
    traced = torch.jit.trace(net, example)
    model = ct.convert(
        traced,
        inputs=[
            ct.TensorType(name="spectrogram", shape=example.shape, dtype=np.float32)
        ],
        outputs=[ct.TensorType(name=name) for name in OUTPUTS],
        convert_to="mlprogram",
        compute_precision=ct.precision.FLOAT16,
        minimum_deployment_target=ct.target.macOS14,
    )
    model.short_description = f"lossprint 1.0 transcode detector (MIT), {frames} frames, converted by Overtone"

    with tempfile.TemporaryDirectory() as scratch:
        package = os.path.join(scratch, "lossprint.mlpackage")
        model.save(package)
        loaded = ct.models.MLModel(package, compute_units=ct.ComputeUnit.CPU_ONLY)
        worst_p, worst_rel = 0.0, 0.0
        for x in synthetic(frames, frames + 1):
            reference = session.run(None, {"spectrogram": x})
            result = loaded.predict({"spectrogram": x})
            worst_p = max(
                worst_p,
                float(np.abs(result[OUTPUTS[0]].ravel() - reference[0].ravel()).max()),
                float(np.abs(result[OUTPUTS[1]].ravel() - reference[1].ravel()).max()),
            )
            worst_rel = max(
                worst_rel,
                float(
                    np.abs(result[OUTPUTS[2]].ravel() / reference[2].ravel() - 1).max()
                ),
            )
        print(
            f"{frames} frames: fp16 within {worst_p:.4f} on probabilities, {worst_rel:.2%} on bitrate"
        )
        assert worst_p < MAX_PROBABILITY_DIFF
        assert worst_rel < MAX_BITRATE_REL_DIFF

        compiled = os.path.join(scratch, "compiled")
        subprocess.run(
            ["xcrun", "coremlcompiler", "compile", package, compiled],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        shutil.rmtree(out, ignore_errors=True)
        shutil.copytree(os.path.join(compiled, "lossprint.mlmodelc"), out)
    # The repository's end-of-file hook would add these final newlines, which
    # Core ML ignores; adding them here keeps SHA256SUMS true to the commit.
    for name in ("model.mil", "metadata.json"):
        with open(os.path.join(out, name), "rb+") as file:
            file.seek(-1, os.SEEK_END)
            if file.read(1) != b"\n":
                file.write(b"\n")
    print(f"wrote {os.path.relpath(out, ROOT)}")


if __name__ == "__main__":
    main()
