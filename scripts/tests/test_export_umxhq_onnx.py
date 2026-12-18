"""Offline tests for export_umxhq_onnx.py's hash pins. The export itself needs
torch and a weights download, so the Track map models workflow runs it."""

import export_umxhq_onnx as umx

HASH_A = "a" * 64
HASH_B = "b" * 64


def test_reads_all_four_pins_from_activity_rs() -> None:
    pinned = umx.pinned_hashes(umx.ACTIVITY_RS.read_text())
    assert sorted(pinned) == sorted(f"umxhq_{t}.onnx" for t in umx.TARGETS)
    assert all(len(h) == 64 for h in pinned.values())


def test_ignores_other_models() -> None:
    source = f"""
    ModelSpec {{
        name: "umxhq_vocals.onnx",
        blake3: "{HASH_A}",
    }},
    const YAMNET_MODEL: ModelSpec = ModelSpec {{
        name: "yamnet.onnx",
        blake3: "{HASH_B}",
    }};
    """
    assert umx.pinned_hashes(source) == {"umxhq_vocals.onnx": HASH_A}


def pins(value: str) -> dict[str, str]:
    return {f"umxhq_{t}.onnx": value for t in umx.TARGETS}


def test_matching_hashes_pass() -> None:
    assert umx.mismatches(pins(HASH_A), pins(HASH_A)) == []


def test_reports_each_mismatch() -> None:
    found = pins(HASH_A) | {"umxhq_bass.onnx": HASH_B}
    problems = umx.mismatches(found, pins(HASH_A))
    assert len(problems) == 1
    assert problems[0].startswith("umxhq_bass.onnx: blake3 " + HASH_B)


def test_reports_missing_pins_and_files() -> None:
    pinned = pins(HASH_A)
    del pinned["umxhq_drums.onnx"]
    found = pins(HASH_A)
    del found["umxhq_other.onnx"]
    assert umx.mismatches(found, pinned) == [
        "umxhq_drums.onnx: no pinned hash in activity.rs",
        "umxhq_other.onnx: not exported",
    ]
