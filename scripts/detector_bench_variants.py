"""What the lossless detector benchmark makes out of each source file.

A variant is a chain of stages. Each stage is one encoder or ffmpeg run that
reads the previous stage's output. The first stage reads a 16 or 24-bit WAV
excerpt of the source. See `detector_bench.py`.
"""

from __future__ import annotations

import hashlib
from collections.abc import Mapping
from dataclasses import dataclass, replace

# Containers a decoded file is saved in, chosen per source and variant.
CONTAINERS = ("flac", "wav", "aiff")
# Encoders a full run needs. `afconvert` is macOS only, so its variant is
# skipped elsewhere.
REQUIRED_TOOLS = ("ffmpeg", "ffprobe", "lame", "oggenc", "mpcenc")
OPTIONAL_TOOLS = ("afconvert",)


@dataclass(frozen=True)
class Stage:
    """One command. `tool` is an encoder, or "pcm" for a decode by ffmpeg to
    a lossless container chosen later."""

    tool: str
    args: tuple[str, ...] = ()
    ext: str = "wav"
    # "pcm" stages only.
    bits: int = 16
    filters: str = ""


@dataclass(frozen=True)
class Variant:
    name: str
    # genuine, genuine_control, upsampled, transcode, disguised, honest_lossy
    # or fake_bitrate.
    family: str
    stages: tuple[Stage, ...]
    # The lossy codec the audio went through, the first and lowest if several.
    codec: str | None = None
    kbps: int | None = None

    @property
    def is_fake(self) -> bool:
        return self.family in {"upsampled", "transcode", "disguised", "fake_bitrate"}


@dataclass(frozen=True)
class SourceShape:
    sample_rate: int
    bits: int


@dataclass(frozen=True)
class Codec:
    """A lossy encoder at one setting."""

    name: str
    family: str
    stages: tuple[Stage, ...]
    kbps: int | None

    def decoded_rate(self, source_rate: int) -> int:
        if self.family == "opus":
            return 48_000
        if source_rate in (88_200, 176_400):
            return 44_100
        return min(source_rate, 48_000)


def _lame(name: str, kbps: int | None, *args: str) -> Codec:
    return Codec(name, "mp3", (Stage("lame", args, "mp3"),), kbps)


def _ffmpeg(name: str, family: str, ext: str, encoder: str, kbps: int) -> Codec:
    return Codec(
        name,
        family,
        (Stage("ffmpeg", ("-c:a", encoder, "-b:a", f"{kbps}k"), ext),),
        kbps,
    )


def _vorbis(q: int, kbps: int) -> Codec:
    return Codec(
        f"vorbis_q{q}", "vorbis", (Stage("oggenc", ("-q", str(q)), "ogg"),), kbps
    )


def _musepack(q: int, kbps: int) -> Codec:
    # mpcenc reads 16-bit WAV only.
    return Codec(
        f"mpc_q{q}",
        "musepack",
        (
            Stage("pcm", bits=16, ext="wav"),
            Stage("mpcenc", ("--quality", str(q)), "mpc"),
        ),
        kbps,
    )


# Nominal bitrates for the quality settings, from each encoder's documentation.
CODECS: dict[str, Codec] = {
    codec.name: codec
    for codec in (
        _lame("mp3_96", 96, "-b", "96"),
        _lame("mp3_128", 128, "-b", "128"),
        _lame("mp3_160", 160, "-b", "160"),
        _lame("mp3_192", 192, "-b", "192"),
        _lame("mp3_256", 256, "-b", "256"),
        _lame("mp3_320", 320, "-b", "320"),
        _lame("mp3_v0", 245, "-V", "0"),
        _lame("mp3_v2", 190, "-V", "2"),
        _ffmpeg("aac_at_128", "aac", "m4a", "aac_at", 128),
        _ffmpeg("aac_at_256", "aac", "m4a", "aac_at", 256),
        _ffmpeg("aac_ff_128", "aac", "m4a", "aac", 128),
        _ffmpeg("aac_ff_256", "aac", "m4a", "aac", 256),
        _ffmpeg("aac_ff_320", "aac", "m4a", "aac", 320),
        Codec(
            "heaac_64",
            "aac",
            (Stage("afconvert", ("-f", "m4af", "-d", "aach", "-b", "64000"), "m4a"),),
            64,
        ),
        _ffmpeg("opus_64", "opus", "opus", "libopus", 64),
        _ffmpeg("opus_96", "opus", "opus", "libopus", 96),
        _ffmpeg("opus_128", "opus", "opus", "libopus", 128),
        _ffmpeg("opus_160", "opus", "opus", "libopus", 160),
        _ffmpeg("opus_256", "opus", "opus", "libopus", 256),
        _vorbis(3, 112),
        _vorbis(5, 160),
        _vorbis(7, 224),
        _vorbis(9, 320),
        _ffmpeg("mp2_192", "mp2", "mp2", "mp2", 192),
        _ffmpeg("mp2_320", "mp2", "mp2", "mp2", 320),
        _ffmpeg("ac3_192", "ac3", "ac3", "ac3", 192),
        _ffmpeg("ac3_448", "ac3", "ac3", "ac3", 448),
        _ffmpeg("eac3_192", "eac3", "eac3", "eac3", 192),
        _ffmpeg("wma_128", "wma", "wma", "wmav2", 128),
        _ffmpeg("wma_192", "wma", "wma", "wmav2", 192),
        _musepack(5, 170),
        _musepack(7, 260),
    )
}

# Encoders `honest_*` lossy files are made with, and the low-bitrate sources and
# higher-bitrate targets of the fake bitrate files.
HONEST = (
    "mp3_128",
    "mp3_192",
    "mp3_320",
    "mp3_v0",
    "aac_at_128",
    "aac_at_256",
    "aac_ff_128",
    "aac_ff_256",
    "aac_ff_320",
    "opus_128",
    "vorbis_q5",
)
FAKE_SOURCES = (
    "mp3_96",
    "mp3_128",
    "mp3_160",
    "mp3_192",
    "aac_at_128",
    "aac_ff_128",
    "opus_96",
)
FAKE_TARGETS = ("mp3_320", "mp3_v0", "aac_at_256", "aac_ff_256")
TRANSCODES = tuple(
    name for name in CODECS if name not in ("mp3_96", "mp3_160", "aac_ff_320")
)


def _side(gain: float) -> str:
    """An ffmpeg filter that scales the difference between the two channels."""
    near, far = 0.5 + gain / 2, 0.5 - gain / 2
    return f"pan=stereo|c0={near}*c0+{far}*c1|c1={far}*c0+{near}*c1"


# Old-recording stand-in: a gentle band limit and a little hiss.
_VINTAGE = (
    "highpass=f=80,lowpass=f=10000:p=2,lowpass=f=10000:p=2,"
    "aeval=exprs=val(ch)+0.004*(random(ch)-0.5):c=same"
)
# Genuine material that isn't ordinary stereo, to make honest encodes from.
SHAPES = {
    "dual_mono": _side(0.0),
    "one_channel": "pan=mono|c0=0.5*c0+0.5*c1",
    "near_mono": _side(0.003),
    "narrow": _side(0.1),
    "lowpassed": "lowpass=f=12000:p=2,lowpass=f=12000:p=2",
    "vintage": _VINTAGE,
    "vintage_mono": f"{_VINTAGE},{_side(0.0)}",
}
# Which of those are also made into fakes.
FAKE_SHAPES = ("dual_mono", "one_channel")


def _pcm(bits: int = 16, filters: str = "") -> Stage:
    return Stage("pcm", bits=bits, filters=filters)


def _other_rate(rate: int) -> int:
    return 44_100 if rate == 48_000 else 48_000


def _decode(codec: Codec, bits: int = 16, filters: str = "") -> tuple[Stage, ...]:
    return (*codec.stages, _pcm(bits, filters))


def _transcode(
    name: str,
    codec: str,
    *,
    family: str = "disguised",
    bits: int = 16,
    filters: str = "",
    stages: tuple[Stage, ...] | None = None,
) -> Variant:
    chosen = CODECS[codec]
    return Variant(
        name,
        family,
        stages if stages is not None else _decode(chosen, bits, filters),
        chosen.family,
        chosen.kbps,
    )


def variants(shape: SourceShape, tools: Mapping[str, str]) -> list[Variant]:
    """Every variant made from a source of this rate and bit depth, given the
    encoders found."""
    rate = shape.sample_rate
    native = shape.bits
    out: list[Variant] = [Variant("genuine", "genuine", (_pcm(native),))]

    def control(name: str, bits: int = 16, filters: str = "") -> None:
        out.append(Variant(name, "genuine_control", (_pcm(bits, filters),)))

    control(
        "genuine_resampled",
        16,
        f"aresample={_other_rate(rate)}" if rate <= 48_000 else "aresample=44100",
    )
    control("genuine_gain", native, "volume=-3dB")
    control(
        "genuine_dither",
        16,
        "volume=-1dB,aresample=osf=s16:dither_method=triangular",
    )
    control("genuine_tempo", native, "atempo=1.02")
    control("genuine_trim", native, "atrim=start_sample=1234")
    # A steep low-pass at 20 kHz, which some genuine masters have.
    control("genuine_lp20", native, f"aresample=40000,aresample={rate}")
    if native == 16:
        control("genuine_pad24", 24)
    if rate <= 48_000:
        out.append(Variant("genuine_up96", "upsampled", (_pcm(24, "aresample=96000"),)))

    for name in TRANSCODES:
        codec = CODECS[name]
        if all(
            stage.tool == "pcm" or stage.tool == "ffmpeg" or stage.tool in tools
            for stage in codec.stages
        ):
            out.append(_transcode(name, name, family="transcode"))

    def resampled(key: str) -> str:
        return f"aresample={_other_rate(CODECS[key].decoded_rate(rate))}"

    for key in ("mp3_320", "mp3_v0", "aac_at_256", "opus_128", "vorbis_q5"):
        out.append(_transcode(f"{key}_resampled", key, filters=resampled(key)))
    # Lossy at 48 kHz, as audio taken from video is, then saved at 44.1 kHz.
    if rate == 44_100:
        for key in ("mp3_320", "aac_at_256"):
            stages = (
                _pcm(native, "aresample=48000"),
                *_decode(CODECS[key], filters="aresample=44100"),
            )
            out.append(_transcode(f"{key}_at48", key, stages=stages))
    for key in ("mp3_320", "aac_at_256"):
        out.append(_transcode(f"{key}_up96", key, bits=24, filters="aresample=96000"))
        # 16-bit decode stored in 24 bits, so the low byte is all zeros.
        out.append(
            _transcode(
                f"{key}_pad24",
                key,
                stages=(*CODECS[key].stages, _pcm(16), _pcm(24)),
            )
        )
    for key in ("mp3_v0", "aac_at_256"):
        out.append(
            _transcode(
                f"{key}_dither",
                key,
                filters="aresample=osf=s16:dither_method=triangular",
            )
        )
        out.append(_transcode(f"{key}_gain", key, filters="volume=-3dB"))
        out.append(_transcode(f"{key}_trim", key, filters="atrim=start_sample=1234"))
        out.append(_transcode(f"{key}_tempo", key, filters="atempo=1.02"))
    decoded = CODECS["mp3_320"].decoded_rate(rate)
    out.append(
        _transcode(
            "mp3_320_pitch",
            "mp3_320",
            filters=f"asetrate={round(decoded * 1.02)},aresample={decoded}",
        )
    )
    for first, second in (
        ("mp3_128", "aac_at_256"),
        ("mp3_320", "mp3_320"),
        ("opus_128", "mp3_320"),
    ):
        out.append(
            _transcode(
                f"{first}_then_{second}",
                first,
                stages=(
                    *CODECS[first].stages,
                    _pcm(16),
                    *CODECS[second].stages,
                    _pcm(16),
                ),
            )
        )

    for name in HONEST:
        codec = CODECS[name]
        if all(stage.tool == "ffmpeg" or stage.tool in tools for stage in codec.stages):
            out.append(
                Variant(
                    f"honest_{name}",
                    "honest_lossy",
                    codec.stages,
                    codec.family,
                    codec.kbps,
                )
            )
    for shape_name, filters in SHAPES.items():
        for key in ("mp3_256", "mp3_320"):
            out.append(
                Variant(
                    f"honest_{shape_name}_{key}",
                    "honest_lossy",
                    (_pcm(16, filters), *CODECS[key].stages),
                    CODECS[key].family,
                    CODECS[key].kbps,
                )
            )
    for shape_name in FAKE_SHAPES:
        shaped = _pcm(16, SHAPES[shape_name])
        low, high = CODECS["mp3_128"], CODECS["mp3_320"]
        out.append(
            _transcode(
                f"mp3_320_{shape_name}",
                "mp3_320",
                stages=(shaped, *_decode(high)),
            )
        )
        out.append(
            Variant(
                f"up_{shape_name}_mp3_128_to_mp3_320",
                "fake_bitrate",
                (shaped, *low.stages, _pcm(16), *high.stages),
                low.family,
                low.kbps,
            )
        )
    for source in FAKE_SOURCES:
        for target in FAKE_TARGETS:
            low, high = CODECS[source], CODECS[target]
            out.append(
                Variant(
                    f"up_{source}_to_{target}",
                    "fake_bitrate",
                    (*low.stages, _pcm(16), *high.stages),
                    low.family,
                    low.kbps,
                )
            )
    if rate <= 48_000:
        return out
    # Lossy encoders take 48 kHz at most (mpcenc and AudioToolbox refuse
    # more), so a hi-res source is converted first, as for a real encode.
    encoder_rate = 44_100 if rate in (88_200, 176_400) else 48_000
    converted = _pcm(native, f"aresample={encoder_rate}")
    return [
        v if v.codec is None else replace(v, stages=(converted, *v.stages)) for v in out
    ]


def container_for(source_id: str, variant: str) -> str:
    digest = hashlib.sha256(f"{source_id}/{variant}".encode()).digest()
    return CONTAINERS[digest[0] % len(CONTAINERS)]


def pcm_args(bits: int, filters: str, container: str) -> list[str]:
    """ffmpeg output options for a decode to `container` at `bits`."""
    args: list[str] = []
    if filters:
        args += ["-af", filters]
    deep = bits > 16
    if container == "flac":
        args += ["-c:a", "flac", "-sample_fmt", "s32" if deep else "s16"]
        if deep:
            args += ["-bits_per_raw_sample", "24"]
    elif container == "aiff":
        args += ["-c:a", "pcm_s24be" if deep else "pcm_s16be"]
    else:
        args += ["-c:a", "pcm_s24le" if deep else "pcm_s16le"]
    return args


def command(
    stage: Stage, tools: Mapping[str, str], source: str, target: str
) -> list[str]:
    """The command for `stage`, reading `source` and writing `target`, whose
    extension gives the container of a "pcm" stage."""
    if stage.tool in ("ffmpeg", "pcm"):
        args = (
            list(stage.args)
            if stage.tool == "ffmpeg"
            else pcm_args(stage.bits, stage.filters, target.rsplit(".", 1)[-1])
        )
        return [
            tools["ffmpeg"],
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-threads",
            "1",
            "-i",
            source,
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-filter_threads",
            "1",
            *args,
            "-threads",
            "1",
            target,
        ]
    if stage.tool == "lame":
        return [tools["lame"], "--silent", *stage.args, source, target]
    if stage.tool == "oggenc":
        return [tools["oggenc"], "--quiet", *stage.args, "-o", target, source]
    if stage.tool == "mpcenc":
        return [
            tools["mpcenc"],
            "--silent",
            "--overwrite",
            *stage.args,
            source,
            target,
        ]
    if stage.tool == "afconvert":
        return [tools["afconvert"], *stage.args, source, target]
    raise ValueError(f"unknown tool {stage.tool}")
