#!/usr/bin/env python3
"""Measure CPU, GPU, and Neural Engine power while lossprint, Beat This!, and
Music Understanding run, using powermetrics (needs root, asked for once).

usage: scripts/compute_unit_power.py <audio-file>

Build first: cargo build --release -p overtone-audio --examples -p overtone-cli
             scripts/build-apple-helper.sh
Set BEAT_COREML_FP16 and BEAT_COREML_FP32 to compiled Core ML Beat This!
models (.mlmodelc) to add them to the run. Files are only read.
Results: engineering/spikes/compute-unit-usage.md.
"""

import os
import re
import subprocess
import sys
import tempfile
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MODELS = Path.home() / "Library/Caches/com.jacksonferguson.overtone/models"
EXAMPLES = Path("target/release/examples")
CLI = Path("target/release/overtone-cli")

# powermetrics prints "CPU Power: 1234 mW" once per sample (and per cluster
# on some chips, with a different prefix, which this deliberately ignores).
POWER_LINE = re.compile(r"^(CPU|GPU|ANE) Power:\s+(\d+(?:\.\d+)?)", re.MULTILINE)

COOL_DOWN_SECONDS = 6  # let the Neural Engine power down between phases
LEAD_IN_SECONDS = 1.5  # let powermetrics start sampling before the workload
TAIL_SECONDS = 0.5


@dataclass(frozen=True)
class Samples:
    """Power readings in mW, one per powermetrics sample."""

    cpu: list[float] = field(default_factory=list)
    gpu: list[float] = field(default_factory=list)
    ane: list[float] = field(default_factory=list)


@dataclass(frozen=True)
class Summary:
    name: str
    cpu_avg: float
    gpu_avg: float
    ane_avg: float
    ane_peak: float
    ane_samples: int


@dataclass(frozen=True)
class Phase:
    """One measured workload: `argv` run `repeat` times in a row."""

    name: str
    argv: Sequence[str]
    repeat: int = 1
    env: Mapping[str, str] = field(default_factory=dict)


def parse_powermetrics(text: str) -> Samples:
    """Collect the CPU, GPU, and ANE power lines (mW) from powermetrics output."""
    samples = Samples()
    series = {"CPU": samples.cpu, "GPU": samples.gpu, "ANE": samples.ane}
    for unit, value in POWER_LINE.findall(text):
        series[unit].append(float(value))
    return samples


def mean(values: Sequence[float]) -> float:
    return sum(values) / len(values) if values else 0.0


def summarize(name: str, samples: Samples) -> Summary:
    """Average each unit; the ANE also reports its peak and sample count."""
    return Summary(
        name=name,
        cpu_avg=mean(samples.cpu),
        gpu_avg=mean(samples.gpu),
        ane_avg=mean(samples.ane),
        ane_peak=max(samples.ane, default=0.0),
        ane_samples=len(samples.ane),
    )


def format_summary(summary: Summary) -> str:
    return (
        f"{summary.name:<26} CPU {summary.cpu_avg:6.0f} mW | "
        f"GPU {summary.gpu_avg:6.0f} mW | "
        f"ANE avg {summary.ane_avg:6.0f} mW, peak {summary.ane_peak:6.0f} mW "
        f"({summary.ane_samples} samples)"
    )


def build_phases(
    file: str, models: Path, fp16: str | None, fp32: str | None
) -> list[Phase]:
    """The phases in run order. Core ML Beat This! phases need both models."""
    lossprint = str(EXAMPLES / "lossprint_backends")
    phases = [
        Phase("idle", ["sleep", "8"]),
        *(
            Phase(f"lossprint-{unit}", [lossprint, "loop", unit, "10"])
            for unit in ("cpu", "gpu", "ane", "all")
        ),
        Phase(
            "beat-this",
            [str(EXAMPLES / "beats_bench"), str(models), "5", file],
        ),
    ]
    if fp16 and fp32:
        # Core ML builds of Beat This! (see engineering/spikes/compute-unit-usage.md)
        bench = [str(EXAMPLES / "beats_coreml"), str(models)]
        phases += [
            Phase(
                "beat-this-rten",
                [*bench, fp16, "ane", "6", file],
                env={"BEAT_ONLY": "rten"},
            ),
            Phase(
                "beat-this-coreml-ane",
                [*bench, fp16, "ane", "8", file],
                env={"BEAT_ONLY": "coreml"},
            ),
            Phase(
                "beat-this-coreml-gpu",
                [*bench, fp32, "gpu", "8", file],
                env={"BEAT_ONLY": "coreml"},
            ),
        ]
    analyze = [str(CLI), "apple", "analyze", file]
    phases += [
        Phase("music-understanding", analyze, repeat=6),
        Phase(
            "music-understanding-loudness",
            [*analyze, "--only", "loudness"],
            repeat=6,
        ),
    ]
    return phases


def run_workload(phase: Phase, env: Mapping[str, str]) -> None:
    """Run the phase's command `repeat` times, warning if any invocation fails."""
    for _ in range(phase.repeat):
        result = subprocess.run(
            phase.argv,
            env={**env, **phase.env},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
            cwd=ROOT,
        )
        if result.returncode != 0:
            print(
                f"warning: {phase.name} exited with status {result.returncode}",
                file=sys.stderr,
            )


def measure(phase: Phase, out_dir: Path, env: Mapping[str, str]) -> Summary:
    time.sleep(COOL_DOWN_SECONDS)
    raw = out_dir / f"{phase.name}.txt"
    with raw.open("wb") as sink:
        powermetrics = subprocess.Popen(
            [
                "sudo",
                "powermetrics",
                "--samplers",
                "cpu_power,gpu_power,ane_power",
                "-i",
                "500",
            ],
            stdout=sink,
            stderr=subprocess.DEVNULL,
        )
        try:
            time.sleep(LEAD_IN_SECONDS)
            run_workload(phase, env)
            time.sleep(TAIL_SECONDS)
        finally:
            # The sudo process is root's, so signalling it takes sudo too.
            subprocess.run(
                ["sudo", "kill", str(powermetrics.pid)],
                stderr=subprocess.DEVNULL,
                check=False,
            )
            powermetrics.wait()
    return summarize(phase.name, parse_powermetrics(raw.read_text(errors="replace")))


def resolve_optional_path(value: str | None) -> str | None:
    return str(Path(value).resolve()) if value else None


def main(argv: Sequence[str]) -> int:
    if len(argv) != 2:
        print("usage: compute_unit_power.py <audio-file>", file=sys.stderr)
        return 2
    # Resolve caller paths before chdir(ROOT) so relative arguments still work.
    audio_file = str(Path(argv[1]).resolve())
    fp16 = resolve_optional_path(os.environ.get("BEAT_COREML_FP16"))
    fp32 = resolve_optional_path(os.environ.get("BEAT_COREML_FP32"))

    os.chdir(ROOT)
    env = {
        **os.environ,
        "OVERTONE_APPLE_HELPER": str(
            ROOT / "target/apple-helper/release/overtone-apple"
        ),
    }
    out_dir = Path(tempfile.mkdtemp())
    subprocess.run(["sudo", "-v"], check=True)  # ask for the password once

    phases = build_phases(audio_file, MODELS, fp16, fp32)
    with (out_dir / "summary.txt").open("w") as summary_file:
        for phase in phases:
            line = format_summary(measure(phase, out_dir, env))
            print(line, flush=True)
            summary_file.write(line + "\n")
    print(f"Raw powermetrics output: {out_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
