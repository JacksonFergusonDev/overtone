"""Rates, confidence intervals and tables for the lossless detector benchmark.

Variants made from one source are not independent, and neither are tracks from
one album, so every interval resamples whole clusters (a source's split group).
"""

from __future__ import annotations

import math
import random
import re
from collections import Counter, defaultdict
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from typing import Any

Row = dict[str, Any]

Z = 1.959964
RESAMPLES = 2000
VERDICTS = ("suspect", "warning", "pass", "inconclusive", "unchecked")


@dataclass(frozen=True)
class Rate:
    hits: int
    total: int
    low: float
    high: float

    @property
    def share(self) -> float:
        return self.hits / self.total if self.total else 0.0

    def text(self) -> str:
        if not self.total:
            return "n/a"
        return (
            f"{100 * self.share:.1f}% ({self.hits}/{self.total}, "
            f"{100 * self.low:.1f}-{100 * self.high:.1f})"
        )


def wilson(share: float, n: int) -> tuple[float, float]:
    """The Wilson score interval for a share of `n` trials."""
    if n <= 0:
        return 0.0, 1.0
    denominator = 1 + Z * Z / n
    center = (share + Z * Z / (2 * n)) / denominator
    half = Z * math.sqrt(share * (1 - share) / n + Z * Z / (4 * n * n)) / denominator
    return max(0.0, center - half), min(1.0, center + half)


def rate(outcomes: Iterable[tuple[str, bool]], seed: int = 1) -> Rate:
    """The share of true outcomes, with a 95% interval from resampling the
    clusters. When every outcome agrees, resampling gives a zero-width
    interval, so the Wilson interval for as many trials as clusters is used."""
    clusters: defaultdict[str, list[int]] = defaultdict(lambda: [0, 0])
    for cluster, hit in outcomes:
        clusters[cluster][0] += int(hit)
        clusters[cluster][1] += 1
    counts = [(hits, total) for _, (hits, total) in sorted(clusters.items())]
    hits = sum(h for h, _ in counts)
    total = sum(t for _, t in counts)
    if not total:
        return Rate(0, 0, 0.0, 1.0)
    share = hits / total
    if hits in (0, total):
        low, high = wilson(share, len(counts))
        return Rate(hits, total, low, high)
    rng = random.Random(seed)
    shares = []
    for _ in range(RESAMPLES):
        sample = rng.choices(counts, k=len(counts))
        shares.append(sum(h for h, _ in sample) / sum(t for _, t in sample))
    shares.sort()
    return Rate(
        hits,
        total,
        shares[int(0.025 * RESAMPLES)],
        shares[int(0.975 * RESAMPLES) - 1],
    )


def flagged(row: Row) -> bool:
    return row["verdict"] in ("warning", "suspect")


def share_of(rows: Sequence[Row], test: Callable[[Row], bool]) -> Rate:
    return rate((row["cluster"], test(row)) for row in rows)


def table(header: Sequence[str], rows: Iterable[Sequence[str]]) -> str:
    lines = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    lines += ["| " + " | ".join(row) + " |" for row in rows]
    return "\n".join(lines) + "\n"


def verdict_row(name: str, rows: Sequence[Row], fake: bool) -> list[str]:
    counts = Counter(row["verdict"] for row in rows)
    headline = (
        share_of(rows, lambda r: r["verdict"] == "pass")
        if fake
        else share_of(rows, flagged)
    )
    return [
        name,
        str(len(rows)),
        *(str(counts.get(verdict, 0)) for verdict in VERDICTS[:4]),
        headline.text(),
        share_of(rows, lambda r: r["verdict"] == "suspect").text(),
    ]


def fake_table(groups: Iterable[tuple[str, Sequence[Row]]]) -> str:
    header = (
        "Variant",
        "n",
        "Suspect",
        "Warning",
        "Pass",
        "Inconclusive",
        "Missed (Pass)",
        "Suspect rate",
    )
    return table(header, (verdict_row(name, rows, True) for name, rows in groups))


def genuine_table(groups: Iterable[tuple[str, Sequence[Row]]]) -> str:
    header = (
        "Set",
        "n",
        "Suspect",
        "Warning",
        "Pass",
        "Inconclusive",
        "False alarm (Warning or Suspect)",
        "False Suspect",
    )
    return table(header, (verdict_row(name, rows, False) for name, rows in groups))


def signals(row: Row) -> tuple[str, ...]:
    """What flagged a file: the evidence the verdict was drawn from."""
    found = []
    lossless = row.get("format") in ("flac", "wav", "aiff", "alac")
    if row.get("grid"):
        found.append("frame grid")
    elif lossless and row.get("opus_edge") and row.get("sample_rate", 0) < 88_200:
        found.append("Opus edge")
    elif row.get("spectral_verdict") in ("warning", "suspect"):
        found.append("spectrum")
    model = row.get("model")
    if model and model["p"] >= 0.5:
        found.append("model")
    return tuple(found)


ORIGIN = re.compile(r"(?:a|an) (\d+)(?: to (\d+))? kbps(?: or less\))? (?:MP3|lossy)")


def named_codecs(row: Row) -> set[str]:
    """Codecs a flagged file's evidence names, lower case."""
    names = set()
    if row.get("grid"):
        names.add(row["grid"]["codec"].lower())
    elif "shape an Opus file leaves" in (row.get("reason") or ""):
        names.add("opus")
    model = row.get("model")
    if model and model["p"] >= 0.5 and model.get("encoder"):
        names.add(model["encoder"])
    return names


def guessed_kbps(row: Row) -> tuple[int, int] | None:
    """The source bitrate range a spectral reason names, if it names one."""
    reason = row.get("reason") or ""
    if "96 kbps or less" in reason:
        return (0, 96)
    match = ORIGIN.search(reason)
    if not match:
        return None
    low = int(match[1])
    return (low, int(match[2]) if match[2] else low)


def reason_table(groups: Iterable[tuple[str, Sequence[Row]]]) -> str:
    """For flagged fakes of a known codec: whether the reason names the right
    codec and a bitrate near the true one."""
    out = []
    for name, rows in groups:
        hit = [row for row in rows if flagged(row) and row.get("codec")]
        if not hit:
            continue
        with_codec = [row for row in hit if named_codecs(row)]
        right = sum(row["codec"] in named_codecs(row) for row in with_codec)
        wrong_only = sum(row["codec"] not in named_codecs(row) for row in with_codec)
        with_rate = [
            (row["kbps"], guess)
            for row in hit
            if (guess := guessed_kbps(row)) and row.get("kbps")
        ]
        close = sum(
            low * 0.75 <= kbps <= high * 1.25 for kbps, (low, high) in with_rate
        )
        out.append(
            [
                name,
                str(len(hit)),
                f"{right}/{len(with_codec)}" if with_codec else "no codec named",
                str(wrong_only),
                f"{close}/{len(with_rate)}" if with_rate else "no bitrate named",
            ]
        )
    return table(
        (
            "Variant",
            "Flagged",
            "Right codec named",
            "Only wrong codecs named",
            "Bitrate within 25%",
        ),
        out,
    )


def signal_table(groups: Iterable[tuple[str, Sequence[Row]]]) -> str:
    out = []
    for name, rows in groups:
        hit = [row for row in rows if flagged(row)]
        counts = Counter(signals(row) for row in hit)
        alone = {key[0]: value for key, value in counts.items() if len(key) == 1}
        out.append(
            [
                name,
                str(len(hit)),
                *(
                    str(sum(v for k, v in counts.items() if signal in k))
                    for signal in ("spectrum", "frame grid", "Opus edge", "model")
                ),
                *(
                    str(alone.get(signal, 0))
                    for signal in ("spectrum", "frame grid", "Opus edge", "model")
                ),
            ]
        )
    return table(
        (
            "Variant",
            "Flagged",
            "Spectrum",
            "Grid",
            "Opus edge",
            "Model",
            "Spectrum only",
            "Grid only",
            "Opus only",
            "Model only",
        ),
        out,
    )
