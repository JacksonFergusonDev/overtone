# Which compute units each model uses

Measured on an M3 (16-core Neural Engine), macOS 27.2.1, 2026-12-11, on a 169 s FLAC. The question: do Music Understanding, `Beat This!`, and lossprint use the Neural Engine, GPU, or CPU, and can the ones that don't be moved?

## Method

Power counters (`powermetrics`, IOReport energy channels) need root on this macOS: non-root IOReport returned the same counter values idle and under load. So [scripts/ane-watch.c](../../scripts/ane-watch.c) polls what is readable without root every 20 ms: the Neural Engine driver's power state (`H11ANEIn`), the GPU's `Device Utilization %`, and the child's CPU time. It waits for the Neural Engine to power down before each run, since it stays awake for seconds afterwards. `sudo powermetrics` numbers from `scripts/compute_unit_power.py` are below the table. A power state says the unit was awake, not how many watts it drew. For watts, run the `sudo powermetrics` check in [manual verification](../manual-verification.md).

Controls: a CPU-only Core ML run left the Neural Engine at 0%, a Neural Engine run kept it at 96-100%, and a loudness-only Music Understanding run (plain DSP) left it at 0%. The GPU is never quiet here (the display keeps it at 3-10% mean with spikes to 30%), so only sustained utilization or near-100% peaks count.

## Results

| Model | Runtime | Neural Engine | GPU | CPU |
| --- | --- | --- | --- | --- |
| lossprint, production path (`auto`) | Core ML, fp16 | 99% of the run | idle | 58% of one core |
| lossprint, `CpuOnly` / `CpuAndGpu` / `CpuAndNeuralEngine` / `All` | Core ML | 0% / 0% / 96% / 100% | idle / 69% mean / idle / idle | 40.8 / 10.7 / 3.5 / 3.5 ms per window |
| lossprint, tract fallback | tract | 0% | idle | 84% of one core, 4.7x slower than Core ML |
| `Beat This!` small | rten (CPU only) | 0% | idle | about 285% of one core for 2.2 s |
| Music Understanding, `rhythm`, `key`, `structure`, `instruments` | Apple's framework, no compute-unit control | awake 75-92% of the run, from about 0.15 s in | bursts to 98-100% on `structure` and `instruments` | 0.5-2.6 cores |
| Music Understanding, `loudness` only | Apple's framework | 0% | idle | DSP only |

Watts from `sudo powermetrics` (average over each phase; idle was CPU 286 mW, GPU 90 mW, ANE 0):

| Workload | CPU | GPU | Neural Engine |
| --- | --- | --- | --- |
| lossprint, CPU only | 4.9 W | 0.09 W | 0 |
| lossprint, CPU and GPU | 1.7 W | 1.7 W | 0 |
| lossprint, CPU and Neural Engine | 2.6 W | 0.1 W | 3.2 W (peak 3.8) |
| `Beat This!` | 12.3 W | 0.1 W | 0 |
| `Beat This!` on `rten` (second run) | 12.9 W | 0.09 W | 0 |
| `Beat This!` Core ML fp16, Neural Engine | 1.4 W | 0.1 W | 1.9 W (peak 2.8) |
| `Beat This!` Core ML fp32, GPU | 1.9 W | 3.2 W | 0 |
| Music Understanding, all analyses | 6.6 W | 0.18 W | 1.6 W (peak 3.4) |
| Music Understanding, loudness only | 4.3 W | 0.09 W | 0 |

Energy per track for `Beat This!`, taking total CPU, GPU and ANE power minus an idle baseline of about 0.8 W, times the network time per track (3.65, 1.21 and 0.82 s, measured in a separate run): `rten` about 45 J, Core ML on the Neural Engine about 3.2 J, Core ML fp32 on the GPU about 3.6 J. The Neural Engine build draws 2.6 W above idle against 4.4 W for the GPU build, and leaves the GPU free. lossprint per window by the same method: about 184 mJ CPU-only, 29 mJ GPU, 18 mJ Neural Engine.

## Findings

- **lossprint** runs its four convolution blocks on the Neural Engine and its two LSTMs and the small tail on the CPU. `MLComputePlan` (both fixed-shape models) puts 13-15 of 32 ops on the Neural Engine and 17-19 on the CPU: `lstm` is supported on CPU and GPU only, and every op after it stays on the CPU. `sudo powermetrics` agrees: with `CpuAndNeuralEngine` the loop drew about 3.2 W on the Neural Engine and 2.6 W on the CPU (idle 0.3 W). About 10x less energy per window than CPU-only (roughly 21 mJ against 204 mJ; GPU-only about 36 mJ). Part of the CPU draw is the benchmark loop copying and converting a 20 MB fp32 input every 3.5 ms. Moving the LSTMs would mean unrolling them into about 77 steps of linear and activation ops per layer, with no promise the Neural Engine runs those faster. In real use a file costs 622 ms, mostly decoding and the spectrogram, so the network isn't where the CPU time goes. Not worth changing.
- **`Beat This!` runs only on the CPU.** `rten` has no Neural Engine or GPU backend. It is also the heaviest CPU user of the three: about 6 CPU-seconds for a 3 minute track, spread across cores.
- **Music Understanding uses the Neural Engine** for the rhythm, key, structure and instrument models, and the GPU in bursts. Loudness doesn't. Apple's API takes no compute-unit setting, so there is nothing to change on our side.

## A Core ML Beat This! exists

[tillt/BeatIt](https://github.com/tillt/BeatIt) (MIT) ships `models/BeatThis_small0.mlpackage`, the same small network Overtone runs, converted from the upstream `small0` checkpoint with `scripts/convert_beatthis_coreml.py` (that script has a `--precision float16` flag). The Hugging Face repo `schism-audio/beat-this-coreml` found by search returns 401/404 without a login, so it was not used.

Measured with [beats_coreml.rs](../../crates/audio/examples/beats_coreml.rs): the same decode and `rten` mel front end and the same chunking from the `beat-this` crate, with only the beat network swapped, on 36 tracks from `local/` that have a BPM tag (Serato wrote them).

| | `rten` (ships today) | Core ML fp32 from BeatIt |
| --- | --- | --- |
| Network time per track (mean; Core ML on the GPU) | 3.75 s | 0.82 s (4.6x faster) |
| Tempo within 0.5 BPM of the file's tag | 28 of 36 | 30 of 36 |
| Beats vs `rten`, 70 ms window | reference | F 0.92 mean, 0.44 worst; downbeats F 0.81 |

- The BeatIt model is fp32, and `MLComputePlan` puts all 709 ops on the GPU and lists no op as ANE-capable. Its outputs are the same on CPU-only and GPU, so the difference from `rten` is the conversion, not precision.
- **An fp16 build runs entirely on the Neural Engine.** Converting BeatIt's own script with `--precision float16` gives a model whose `MLComputePlan` has all 745 ops preferring the Neural Engine and none off it. It scores the same as fp32 on all 36 tracks (30 of 36 within 0.5 BPM, beat F 0.92, downbeat F 0.81) and its network takes 1.21 s a track on `CpuAndNeuralEngine`, against 3.65 s for `rten` and 0.82 s for fp32 on the GPU. The ANE build is slower than the GPU one but should use far less power; see the watts below once measured.
- **Where they disagree, `rten` is the odd one out.** The lowest-agreement tracks are drum and bass. `rten` reports half tempo on "Replicant" (86 against a tag of 172; Core ML says 171) and finds 314 beats on "Inside" where Core ML finds 559 (about 174 BPM over the whole track). Both builds also fall to half tempo on one other track. This is not a ground-truth test: nobody has hand-checked beat positions.

### Converting the fp16 model

BeatIt's `scripts/convert_beatthis_coreml.py` and its `beat_this-small0.ckpt`, with `uv`. coremltools 9.0 fails on NumPy 2.5 (`int()` of a one-element array) and Torch 2.15 is untested with it, so pin both:

```text
uv run --python 3.12 --with coremltools==9.0 --with torch==2.7.0 --with numpy==2.2.6 --with beat-this --with einops --with rotary-embedding-torch --with pyyaml python convert_beatthis.py --models small0 --out out-float16 --precision float16 --deployment macOS14 --ckpt-dir models
```

It takes about 20 s. `xcrun coremlcompiler compile` then makes the `.mlmodelc`, and [beats_coreml.rs](../../crates/audio/examples/beats_coreml.rs) runs it. Pass `BEAT_COREML_FP16` and `BEAT_COREML_FP32` to `scripts/compute_unit_power.py` to add the Core ML builds to the power run.

## Could `Beat This!` move to the Neural Engine?

Yes: the fp16 build is fully on the Neural Engine and no less accurate here. What is left is the power measurement and shipping it.

- The network has dynamic shapes in ONNX, but BeatIt's conversion uses a fixed 1500-frame chunk, which is what the `beat-this` crate already feeds it (short tails are zero-padded).
- Shipping it means embedding about 4.5 MB of fp16 weights, with `rten` as the fallback for other chunk shapes and non-macOS builds, as lossprint does.
