"""Tests for the lossless detector benchmark. No encoder runs: commands are
checked, and a fake stands in for them and for the Rust driver."""

from __future__ import annotations

import json
import os
import re
import stat
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import pytest

import detector_bench as bench
import detector_bench_stats as stats
import detector_bench_variants as recipes

TOOLS = {
    name: f"/bin/{name}" for name in (*recipes.REQUIRED_TOOLS, *recipes.OPTIONAL_TOOLS)
}
CD = recipes.SourceShape(44_100, 16)


def source(number: int, **fields: Any) -> dict[str, Any]:
    return {
        "id": f"s{number:03}",
        "path": f"/music/House/album {number // 4}/{number}.flac",
        "folder": "House",
        "key": f"artist|title{number}",
        "provenance": "unverified",
        "sample_rate": 44_100,
        "bits": 16,
        "codec": "flac",
        "seconds": 200.0,
    } | fields


# --- Variants -----------------------------------------------------------------


def test_variant_names_are_unique_and_cover_the_fake_families() -> None:
    made = recipes.variants(CD, TOOLS)
    names = [v.name for v in made]
    assert len(names) == len(set(names))
    families = {v.family for v in made}
    assert families == {
        "genuine",
        "genuine_control",
        "upsampled",
        "transcode",
        "disguised",
        "honest_lossy",
        "fake_bitrate",
    }
    fake_bitrate = [v for v in made if v.family == "fake_bitrate"]
    assert len(fake_bitrate) == len(recipes.FAKE_SOURCES) * len(
        recipes.FAKE_TARGETS
    ) + len(recipes.FAKE_SHAPES)
    # The source of a fake bitrate file is its true quality.
    assert {v.kbps for v in fake_bitrate} <= {96, 128, 160, 192}
    assert all(v.codec for v in made if v.is_fake and v.family != "upsampled")


def test_an_encoder_that_is_missing_drops_only_its_variants() -> None:
    without = {name: path for name, path in TOOLS.items() if name != "afconvert"}
    names = {v.name for v in recipes.variants(CD, without)}
    everything = {v.name for v in recipes.variants(CD, TOOLS)}
    assert everything - names == {"heaac_64"}


def test_sources_shape_which_variants_exist() -> None:
    hires = {v.name for v in recipes.variants(recipes.SourceShape(96_000, 24), TOOLS)}
    assert "genuine_up96" not in hires
    assert "genuine_pad24" not in hires


@pytest.mark.parametrize(("rate", "encoder_rate"), [(96_000, 48_000), (88_200, 44_100)])
def test_hi_res_sources_are_converted_before_encoding(
    rate: int, encoder_rate: int
) -> None:
    for variant in recipes.variants(recipes.SourceShape(rate, 24), TOOLS):
        first = variant.stages[0]
        if variant.codec:
            assert first.filters == f"aresample={encoder_rate}", variant.name
        else:
            assert (
                f"aresample={encoder_rate}" != first.filters
                or "control" in variant.family
            )


@pytest.mark.parametrize(
    ("codec", "source_rate", "rate"),
    [
        ("mp3_320", 44_100, 44_100),
        ("mp3_320", 96_000, 48_000),
        ("mp3_320", 88_200, 44_100),
        ("opus_128", 44_100, 48_000),
    ],
)
def test_decoded_rate(codec: str, source_rate: int, rate: int) -> None:
    assert recipes.CODECS[codec].decoded_rate(source_rate) == rate


def test_a_resampled_variant_goes_to_the_other_rate() -> None:
    made = {v.name: v for v in recipes.variants(CD, TOOLS)}
    assert made["mp3_320_resampled"].stages[-1].filters == "aresample=48000"
    assert made["opus_128_resampled"].stages[-1].filters == "aresample=44100"


def test_padded_variants_go_through_16_bits() -> None:
    made = {v.name: v for v in recipes.variants(CD, TOOLS)}
    assert [s.bits for s in made["mp3_320_pad24"].stages if s.tool == "pcm"] == [16, 24]


def test_honest_encodes_cover_mono_narrow_and_old_material() -> None:
    made = {v.name: v for v in recipes.variants(CD, TOOLS)}
    for shape in recipes.SHAPES:
        variant = made[f"honest_{shape}_mp3_320"]
        assert variant.family == "honest_lossy"
        assert not variant.is_fake
        # Shaped before the only lossy stage.
        assert [s.tool for s in variant.stages] == ["pcm", "lame"]
    assert made["honest_aac_ff_256"].family == "honest_lossy"
    assert made["mp3_320_dual_mono"].is_fake
    assert made["up_one_channel_mp3_128_to_mp3_320"].kbps == 128
    assert made["up_aac_ff_128_to_aac_ff_256"].family == "fake_bitrate"


def test_containers_are_stable_and_all_used() -> None:
    chosen = {recipes.container_for(f"s{i}", "mp3_320") for i in range(60)}
    assert chosen == set(recipes.CONTAINERS)
    assert recipes.container_for("a", "b") == recipes.container_for("a", "b")


@pytest.mark.parametrize(
    ("container", "bits", "codec"),
    [
        ("wav", 16, "pcm_s16le"),
        ("wav", 24, "pcm_s24le"),
        ("aiff", 24, "pcm_s24be"),
        ("flac", 24, "flac"),
    ],
)
def test_pcm_commands(container: str, bits: int, codec: str) -> None:
    command = recipes.command(
        recipes.Stage("pcm", bits=bits, filters="volume=-3dB"),
        TOOLS,
        "in.mp3",
        f"out.{container}",
    )
    assert command[command.index("-c:a") + 1] == codec
    assert command[command.index("-af") + 1] == "volume=-3dB"
    assert command[-1] == f"out.{container}"
    assert "-threads" in command


def test_encoder_commands_name_their_output_last_or_with_o() -> None:
    assert recipes.command(
        recipes.Stage("lame", ("-V", "0")), TOOLS, "a.wav", "b.mp3"
    ) == ["/bin/lame", "--silent", "-V", "0", "a.wav", "b.mp3"]
    vorbis = recipes.command(
        recipes.Stage("oggenc", ("-q", "5")), TOOLS, "a.wav", "b.ogg"
    )
    assert vorbis[-3:] == ["-o", "b.ogg", "a.wav"]
    with pytest.raises(ValueError, match="unknown tool"):
        recipes.command(recipes.Stage("flac"), TOOLS, "a", "b")


# --- Inventory and splits -----------------------------------------------------


@pytest.mark.parametrize(
    ("first", "second"),
    [
        (("A", "Song"), ("A", "Song (Extended Mix)")),
        (("A", "Song"), ("A, B", "Song [Remaster]")),
        (("A & B", "Song"), ("A", "Song - Original Mix")),
        (("", ""), ("A", "Song")),
    ],
)
def test_versions_of_a_recording_share_a_key(
    first: tuple[str, str], second: tuple[str, str]
) -> None:
    stem = "A - Song (VIP)"
    assert bench.recording_key(*first, stem) == bench.recording_key(*second, stem)


def test_a_different_title_has_a_different_key() -> None:
    assert bench.recording_key("A", "Song", "") != bench.recording_key("A", "Other", "")


def test_no_recording_or_album_is_in_both_splits() -> None:
    sources = [source(i) for i in range(200)]
    # The same recording in another folder, and an album of its own.
    sources += [
        source(900 + i, key=sources[i]["key"], path=f"/music/x/{i}.flac")
        for i in range(40)
    ]
    bench.assign_splits(sources, seed=1, calibrated=set())
    splits: dict[str, set[str]] = {}
    for item in sources:
        splits.setdefault(item["key"], set()).add(item["split"])
    assert all(len(s) == 1 for s in splits.values())
    albums: dict[str, set[str]] = {}
    for item in sources:
        albums.setdefault(str(Path(item["path"]).parent), set()).add(item["split"])
    assert all(len(s) == 1 for folder, s in albums.items() if "album" in folder)
    assert {item["split"] for item in sources} == {"dev", "heldout"}


def test_splits_depend_only_on_the_seed() -> None:
    def splits(seed: int) -> list[str]:
        sources = [source(i) for i in range(100)]
        bench.assign_splits(sources, seed, set())
        return [s["split"] for s in sources]

    assert splits(1) == splits(1)
    assert splits(1) != splits(2)


def test_calibrated_recordings_stay_out_of_the_held_out_set() -> None:
    sources = [source(i) for i in range(100)]
    calibrated = {s["key"] for s in sources}
    bench.assign_splits(sources, 1, calibrated)
    assert {s["split"] for s in sources} == {"dev"}


def test_a_large_folder_is_not_one_album() -> None:
    sources = [source(i, path=f"/music/loose/{i}.flac") for i in range(100)]
    bench.assign_splits(sources, 1, set())
    assert len({s["cluster"] for s in sources}) == 100


def test_provenance(tmp_path: Path) -> None:
    ripped = tmp_path / "Techno" / "album"
    documented = ripped / "CD 1" / "a.flac"
    plain = tmp_path / "House" / "b.flac"
    assert bench.provenance(documented, tmp_path, {ripped}, "") == "documented"
    assert bench.provenance(plain, tmp_path, {ripped}, "") == "unverified"
    assert bench.provenance(plain, tmp_path, set(), "Visit x.bandcamp.com") == "store"
    live = tmp_path / "Band - 1980 (SBD)" / "c.flac"
    assert bench.provenance(live, tmp_path, set(), "") == "documented"
    # Evidence in the library's own root or two levels up doesn't count.
    assert bench.provenance(plain, tmp_path, {tmp_path}, "") == "unverified"


def test_sampling_takes_one_version_and_grows_without_replacing() -> None:
    sources = [source(i, folder=f"f{i % 3}", split="dev") for i in range(60)]
    sources += [
        source(100 + i, key=sources[i]["key"], folder="f0", split="dev")
        for i in range(10)
    ]
    sources += [source(200, split="heldout"), source(201, split="dev", seconds=5.0)]
    small = bench.sample(sources, "dev", seed=7, count=12)
    large = bench.sample(sources, "dev", seed=7, count=30)
    assert large[:12] == small
    keys = [s["key"] for s in large]
    assert len(keys) == len(set(keys))
    assert {s["folder"] for s in small} == {"f0", "f1", "f2"}
    assert all(
        s["id"] not in ("s200", "s201") for s in bench.sample(sources, "dev", 7, 999)
    )


# --- Running ------------------------------------------------------------------


def fake_run(log: list[list[str]], fail: str = "") -> Any:
    def run(command: Sequence[str]) -> bool:
        log.append(list(command))
        if fail and fail in command:
            return False
        # The output is the last argument, or the one after `-o`.
        target = command[command.index("-o") + 1] if "-o" in command else command[-1]
        Path(target).write_bytes(b"x")
        return True

    return run


def variant(name: str) -> recipes.Variant:
    return next(v for v in recipes.variants(CD, TOOLS) if v.name == name)


def test_variants_share_their_first_stages(tmp_path: Path) -> None:
    original = tmp_path / "a.flac"
    original.write_bytes(b"x")
    names = (
        "mp3_v0",
        "mp3_v0_gain",
        "honest_mp3_v0",
        "mp3_128",
        "up_mp3_128_to_mp3_320",
        "up_mp3_128_to_mp3_v0",
    )
    wanted = [variant(n) for n in names]
    commands: list[list[str]] = []
    made = bench.generate(
        source(1, path=str(original)),
        tmp_path / "w",
        TOOLS,
        wanted,
        75,
        fake_run(commands),
    )
    assert [v.name for v, _ in made] == [v.name for v in wanted]
    assert len({path for _, path in made}) == len(made)
    assert all(path.exists() for _, path in made)
    encodes = [c for c in commands if c[0] == "/bin/lame"]
    # One V0 encode (shared by three), one 128 kbps source, one each of targets.
    assert len(encodes) == 4
    # An earlier variant's own FLAC or AIFF is never handed to an encoder.
    assert all(c[-2].endswith(".wav") for c in encodes)
    assert original.exists(), "the source is never removed"


def test_a_failed_stage_skips_only_what_needs_it(tmp_path: Path) -> None:
    original = tmp_path / "a.flac"
    original.write_bytes(b"x")
    wanted = [variant(n) for n in ("genuine", "mp3_v0", "honest_mp3_v0", "mp3_320")]
    commands: list[list[str]] = []
    made = bench.generate(
        source(1, path=str(original)),
        tmp_path / "w",
        TOOLS,
        wanted,
        75,
        fake_run(commands, fail="-V"),
    )
    assert [v.name for v, _ in made] == ["genuine", "mp3_320"]


def scored(jobs: Sequence[tuple[str, Path]], batch: str) -> list[dict[str, Any]]:
    assert all(path.exists() for _, path in jobs)
    return [{"id": ident, "verdict": "pass", "format": "flac"} for ident, _ in jobs]


def test_a_run_resumes_and_leaves_no_files(tmp_path: Path) -> None:
    sources = []
    for number in range(3):
        original = tmp_path / f"{number}.flac"
        original.write_bytes(b"x")
        sources.append(
            source(number, path=str(original), split="dev", cluster=str(number))
        )
    work = bench.prepare_work(tmp_path / "work", None)
    commands: list[list[str]] = []
    args: dict[str, Any] = {
        "work": work,
        "label": "t",
        "scorer": scored,
        "tools": TOOLS,
        "seconds": 75.0,
        "select": re.compile("^(genuine|mp3_v0)$"),
        "batch_size": 2,
        "min_free": 0.0,
        "threads": 2,
        "run": fake_run(commands),
    }
    bench.score_variants(sources[:2], **args)
    first = len(commands)
    bench.score_variants(sources, **args)
    rows = bench.read_jsonl(work / "results" / "t" / "variants.jsonl")
    assert sorted((r["source"], r["variant"]) for r in rows) == [
        (s["id"], name) for s in sources for name in ("genuine", "mp3_v0")
    ]
    assert rows[0]["source_rate"] == 44_100
    # Only the third source was made again.
    assert len(commands) == first + (first // 2)
    assert not (work / "tmp" / "t" / "variants").exists()


def test_a_full_disk_stops_the_run(tmp_path: Path) -> None:
    with pytest.raises(SystemExit, match="floor"):
        bench.check_disk(tmp_path, 1e12)


def test_the_work_folder_may_not_be_inside_the_source(tmp_path: Path) -> None:
    with pytest.raises(SystemExit, match="inside"):
        bench.prepare_work(tmp_path / "music" / "work", tmp_path / "music")
    assert not (tmp_path / "music").exists()


@pytest.mark.skipif(not hasattr(os, "chflags"), reason="file flags are BSD only")
def test_the_clone_of_a_locked_file_can_be_deleted(tmp_path: Path) -> None:
    source, copy = tmp_path / "locked.flac", tmp_path / "copy.flac"
    source.write_bytes(b"audio")
    chflags = getattr(os, "chflags")  # noqa: B009 (not in Linux's `os`)
    chflags(source, stat.UF_IMMUTABLE)
    try:
        bench.clone(source, copy)
        copy.unlink()
        # The original keeps its lock.
        assert getattr(source.stat(), "st_flags") & stat.UF_IMMUTABLE  # noqa: B009
    finally:
        chflags(source, 0)


def test_a_partial_line_is_skipped(tmp_path: Path) -> None:
    path = tmp_path / "rows.jsonl"
    path.write_text(json.dumps({"id": "a"}) + '\n{"id": "b', encoding="utf-8")
    assert bench.read_jsonl(path) == [{"id": "a"}]


# --- Statistics ---------------------------------------------------------------


def test_wilson_matches_a_known_value() -> None:
    low, high = stats.wilson(0.0, 100)
    assert low == 0.0
    assert high == pytest.approx(0.0370, abs=1e-3)


def test_clustered_outcomes_widen_the_interval() -> None:
    independent = stats.rate((str(i), i < 20) for i in range(200))
    # The same counts, but each cluster's ten variants agree.
    clustered = stats.rate((str(i // 10), i < 20) for i in range(200))
    assert (independent.hits, clustered.hits) == (20, 20)
    assert clustered.high - clustered.low > 2 * (independent.high - independent.low)


def test_rates_that_agree_use_the_number_of_clusters() -> None:
    few = stats.rate((str(i // 100), False) for i in range(400))
    assert few.low == 0.0
    assert few.high == pytest.approx(stats.wilson(0.0, 4)[1])
    assert stats.rate([]).text() == "n/a"


def row(verdict: str = "suspect", **fields: Any) -> dict[str, Any]:
    return {
        "verdict": verdict,
        "spectral_verdict": verdict,
        "format": "flac",
        "sample_rate": 44_100,
        "cluster": "c",
        "reason": "",
    } | fields


def test_signals_name_the_evidence() -> None:
    model = {"p": 0.9, "encoder": "mp3"}
    assert stats.signals(row(grid={"codec": "MP3"}, model=model)) == (
        "frame grid",
        "model",
    )
    assert stats.signals(row(opus_edge={"step_db": 20})) == ("Opus edge",)
    assert stats.signals(row("warning", spectral_verdict="pass", model=model)) == (
        "model",
    )
    # An Opus edge found in a high-bitrate 48 kHz lossy file judges it too.
    assert stats.signals(
        row(format="mp3", sample_rate=48_000, opus_edge={"step_db": 20})
    ) == ("Opus edge",)
    # Hi-res files are judged by the hi-res upsample rules, not the 20 kHz Opus edge.
    assert stats.signals(row(sample_rate=96_000, opus_edge={"step_db": 20})) == (
        "spectrum",
    )


def test_reasons_are_read_back() -> None:
    assert stats.guessed_kbps(row(reason="typical of a 128 kbps MP3 source")) == (
        128,
        128,
    )
    assert stats.guessed_kbps(row(reason="a 224 to 256 kbps lossy source")) == (
        224,
        256,
    )
    assert stats.guessed_kbps(
        row(reason="a low-bitrate (96 kbps or less) lossy source")
    ) == (0, 96)
    assert stats.guessed_kbps(
        row(reason="Cutoff is consistent with a 320 kbps MP3")
    ) == (320, 320)
    assert stats.named_codecs(row(reason="the shape an Opus file leaves")) == {"opus"}


def test_report_renders_every_section() -> None:
    fake = row(
        variant="mp3_320", family="transcode", codec="mp3", kbps=320, folder="House"
    )
    genuine = row("pass", provenance="documented", folder="House", source_rate=44_100)
    text = bench.render([genuine], [fake])
    for heading in (
        "## Summary",
        "## Fake lossless",
        "what flagged them",
        "## Genre folder",
    ):
        assert heading in text


def test_your_own_lossy_files_are_counted() -> None:
    text = bench.render_lossy([row("pass"), row("warning")])
    assert "| MP3 and AAC | 2 | 0 | 1 | 1 |" in text
    assert bench.render_lossy([]) == ""


def test_a_fresh_sample_leaves_out_every_group_already_used(tmp_path: Path) -> None:
    sources = [source(i, cluster=f"c{i // 2}") for i in range(6)]
    results = tmp_path / "results" / "old"
    results.mkdir(parents=True)
    bench.write_jsonl(results / "variants.jsonl", [{"source": "s002"}])
    left = [s["id"] for s in bench.unused(sources, tmp_path, ["old"])]
    # s003 shares s002's group.
    assert left == ["s000", "s001", "s004", "s005"]
    assert len(bench.unused(sources, tmp_path, [])) == 6
    with pytest.raises(SystemExit):
        bench.unused(sources, tmp_path, ["typo"])
