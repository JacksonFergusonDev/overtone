from pathlib import Path

import pytest

import compute_unit_power as cup

SAMPLE = (Path(__file__).parent / "fixtures" / "powermetrics_sample.txt").read_text()


def test_parse_collects_each_unit_in_order() -> None:
    samples = cup.parse_powermetrics(SAMPLE)
    assert samples.cpu == [410.0, 1210.0, 1390.0]
    assert samples.gpu == [20.0, 40.0, 60.0]
    assert samples.ane == [0.0, 1800.0, 2200.0]


def test_parse_ignores_combined_and_indented_lines() -> None:
    text = (
        "Combined Power (CPU + GPU + ANE): 999 mW\n  CPU Power: 5 mW\nANE Power: 7 mW\n"
    )
    samples = cup.parse_powermetrics(text)
    assert samples.cpu == []
    assert samples.ane == [7.0]


def test_parse_empty_output() -> None:
    assert cup.parse_powermetrics("") == cup.Samples()


def test_summarize_averages_and_peaks() -> None:
    summary = cup.summarize("lossprint-ane", cup.parse_powermetrics(SAMPLE))
    assert summary.cpu_avg == pytest.approx(3010 / 3)
    assert summary.gpu_avg == pytest.approx(40.0)
    assert summary.ane_avg == pytest.approx(4000 / 3)
    assert summary.ane_peak == 2200.0
    assert summary.ane_samples == 3


def test_summarize_without_samples_is_zero() -> None:
    summary = cup.summarize("idle", cup.Samples())
    assert (summary.cpu_avg, summary.gpu_avg, summary.ane_avg) == (0.0, 0.0, 0.0)
    assert summary.ane_peak == 0.0
    assert summary.ane_samples == 0


def test_format_summary_matches_the_documented_line() -> None:
    summary = cup.summarize("lossprint-ane", cup.parse_powermetrics(SAMPLE))
    assert cup.format_summary(summary) == (
        "lossprint-ane              CPU   1003 mW | GPU     40 mW | "
        "ANE avg   1333 mW, peak   2200 mW (3 samples)"
    )


def names(phases: list[cup.Phase]) -> list[str]:
    return [phase.name for phase in phases]


def test_phases_without_core_ml_models() -> None:
    phases = cup.build_phases("song.flac", Path("models"), None, None)
    assert names(phases) == [
        "idle",
        "lossprint-cpu",
        "lossprint-gpu",
        "lossprint-ane",
        "lossprint-all",
        "beat-this",
        "music-understanding",
        "music-understanding-loudness",
    ]


def test_core_ml_phases_need_both_models() -> None:
    assert "beat-this-rten" not in names(
        cup.build_phases("song.flac", Path("models"), "fp16.mlmodelc", None)
    )
    phases = cup.build_phases("song.flac", Path("models"), "a.mlmodelc", "b.mlmodelc")
    by_name = {phase.name: phase for phase in phases}
    assert names(phases)[5:9] == [
        "beat-this",
        "beat-this-rten",
        "beat-this-coreml-ane",
        "beat-this-coreml-gpu",
    ]
    assert by_name["beat-this-rten"].env == {"BEAT_ONLY": "rten"}
    assert by_name["beat-this-coreml-gpu"].argv[-4:] == [
        "b.mlmodelc",
        "gpu",
        "8",
        "song.flac",
    ]
    assert by_name["beat-this-coreml-ane"].argv[-4:] == [
        "a.mlmodelc",
        "ane",
        "8",
        "song.flac",
    ]


def test_phase_repeats() -> None:
    phases = {p.name: p for p in cup.build_phases("s.flac", Path("m"), None, None)}
    assert phases["lossprint-all"].argv[-3:] == ["loop", "all", "10"]
    assert phases["lossprint-all"].repeat == 1
    assert phases["music-understanding"].repeat == 6
    assert phases["music-understanding-loudness"].argv[-2:] == ["--only", "loudness"]


def test_resolve_optional_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.chdir(tmp_path)
    assert cup.resolve_optional_path(None) is None
    assert cup.resolve_optional_path("") is None
    assert cup.resolve_optional_path("sub/track.flac") == str(
        (tmp_path / "sub/track.flac").resolve()
    )
