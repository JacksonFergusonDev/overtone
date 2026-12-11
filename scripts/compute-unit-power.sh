#!/usr/bin/env bash
# Measures CPU, GPU, and Neural Engine power while lossprint, Beat This!, and
# Music Understanding run, using powermetrics (needs root, asked for once).
#
# usage: scripts/compute-unit-power.sh <audio-file>
#
# Build first: cargo build --release -p overtone-audio --examples -p overtone-cli
#              scripts/build-apple-helper.sh
# Files are only read. Results: engineering/spikes/compute-unit-usage.md.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
file=${1:?usage: compute-unit-power.sh <audio-file>}
models="$HOME/Library/Caches/com.jacksonferguson.overtone/models"
export OVERTONE_APPLE_HELPER="$PWD/target/apple-helper/release/overtone-apple"
out=$(mktemp -d)
sudo -v

phase() { # name, command...
    local name=$1; shift
    sleep 6 # let the Neural Engine power down
    sudo powermetrics --samplers cpu_power,gpu_power,ane_power -i 500 >"$out/$name.txt" 2>/dev/null &
    local pm=$!
    sleep 1.5
    "$@" >/dev/null 2>&1 || true
    sleep 0.5
    sudo kill "$pm" 2>/dev/null || true
    wait "$pm" 2>/dev/null || true
    awk -v n="$name" '
        /^CPU Power:/ {c+=$3; nc++}
        /^GPU Power:/ {g+=$3; ng++}
        /^ANE Power:/ {a+=$3; na++; if ($3>am) am=$3}
        END { printf "%-26s CPU %6.0f mW | GPU %6.0f mW | ANE avg %6.0f mW, peak %6.0f mW (%d samples)\n", n, c/(nc?nc:1), g/(ng?ng:1), a/(na?na:1), am, na }
    ' "$out/$name.txt"
}

loop() { for _ in $(seq "$1"); do "${@:2}"; done; }

{
    phase idle sleep 8
    phase lossprint-cpu target/release/examples/lossprint_backends loop cpu 10
    phase lossprint-gpu target/release/examples/lossprint_backends loop gpu 10
    phase lossprint-ane target/release/examples/lossprint_backends loop ane 10
    phase lossprint-all target/release/examples/lossprint_backends loop all 10
    phase beat-this target/release/examples/beats_bench "$models" 5 "$file"
    phase music-understanding loop 6 target/release/overtone-cli apple analyze "$file"
    phase music-understanding-loudness loop 6 target/release/overtone-cli apple analyze "$file" --only loudness
} 2>&1 | tee "$out/summary.txt"
echo "Raw powermetrics output: $out"
