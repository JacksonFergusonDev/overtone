# Which compute units each model uses

Measured on an M3 (16-core Neural Engine), macOS 27.2.1, 2026-12-11, on a 169 s FLAC. The question: do Music Understanding, `Beat This!`, and lossprint use the Neural Engine, GPU, or CPU, and can the ones that don't be moved?

## Method

Power counters (`powermetrics`, IOReport energy channels) need root on this macOS: non-root IOReport returned the same counter values idle and under load. So [scripts/ane-watch.c](../../scripts/ane-watch.c) polls what is readable without root every 20 ms: the Neural Engine driver's power state (`H11ANEIn`), the GPU's `Device Utilization %`, and the child's CPU time. It waits for the Neural Engine to power down before each run, since it stays awake for seconds afterwards. A power state says the unit was awake, not how many watts it drew. For watts, run the `sudo powermetrics` check in [manual verification](../manual-verification.md).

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

## Findings

- **lossprint** is already on the Neural Engine, and 11.7x faster than CPU-only Core ML. Nothing to fix.
- **`Beat This!` runs only on the CPU.** `rten` has no Neural Engine or GPU backend. It is also the heaviest CPU user of the three: about 6 CPU-seconds for a 3 minute track, spread across cores.
- **Music Understanding uses the Neural Engine** for the rhythm, key, structure and instrument models, and the GPU in bursts. Loudness doesn't. Apple's API takes no compute-unit setting, so there is nothing to change on our side.

## Could `Beat This!` move to the Neural Engine?

Possibly, but it is a project, and the saving is mostly power and CPU headroom rather than wall time: a track already takes about 2 s.

- The ONNX graph is 10 MB with dynamic `batch` and `time` axes, 86 `MatMul`, 12 `Softmax`, rotary embeddings (`Sin`, `Cos`, `Slice`, `Neg`), `Einsum` and `ScatterND`. coremltools can't read ONNX, so the network would have to be rebuilt in PyTorch from the upstream `Beat This!` code and checked against `rten`, as `scripts/convert-lossprint-coreml.py` does for lossprint.
- The lossprint spike found that Core ML keeps enumerated-shape models off the Neural Engine. `Beat This!` would need fixed-length chunks (it already works on overlapping chunks), with the tail handled by padding.
- Attention over long sequences and rotary embeddings often fall back to CPU or GPU on the Neural Engine. Before committing, convert once and read the per-op device assignment from `MLComputePlan`; if most ops land on the Neural Engine, time it against `rten`.
- The output must match `rten`'s beats within tolerance, and the model is MIT licensed, so shipping a converted copy is fine.

A cheaper step is to leave the model on the CPU and cap its threads where the CPU is shared with playback, if the 285% load ever causes trouble.
