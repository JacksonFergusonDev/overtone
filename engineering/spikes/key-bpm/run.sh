#!/usr/bin/env bash
# Reproduces the key and BPM analysis spike recorded in
# engineering/decisions/key-and-bpm.md ("Analyzing key and BPM ourselves").
#
# Not part of the Cargo workspace and never shipped: it links GPL C/C++
# baselines (libkeyfinder, qm-dsp, aubio) through a small C++ shim to
# compare them with stratum-dsp and Beat This! on the same decoded audio.
#
# Needs: Homebrew ffmpeg, libkeyfinder, aubio (brew install ffmpeg
# libkeyfinder aubio), a Rust toolchain, the Beat This! models Overtone
# caches in ~/Library/Caches/com.jacksonferguson.overtone/models, and the
# local/ testing ground. Everything it reads is opened read-only or copied
# first; outputs go to $OUT (default: a new temporary folder).
#
# SKIP_BEAT=1 leaves out Beat This! (the slowest step) and keeps stratum-dsp.
#
# usage: engineering/spikes/key-bpm/run.sh [subset size, default 300]
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
local_dir="${LOCAL_DIR:-$repo/local}"
# In a worktree, local/ lives in the main checkout.
[[ -d "$local_dir/music" ]] || local_dir="$(git -C "$repo" worktree list --porcelain | awk '/^worktree /{print $2; exit}')/local"
music="$local_dir/music"
models="${MODELS:-$HOME/Library/Caches/com.jacksonferguson.overtone/models}"
out="${OUT:-$(mktemp -d)}"
subset="${1:-300}"
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

echo "writing results to $out"
mkdir -p "$out/gt" "$out/vendor"

# qm-dsp (GPL-2.0-or-later) at the commit the spike used, built for arm64.
if [[ ! -f "$out/vendor/qm-dsp/libqm-dsp.a" ]]; then
  git clone -q https://github.com/c4dm/qm-dsp.git "$out/vendor/qm-dsp"
  git -C "$out/vendor/qm-dsp" checkout -q e34a3cc188332ed7c33cd9257ef164de5b587191
  make -C "$out/vendor/qm-dsp" -j8 -f build/osx/Makefile.osx \
    ARCHFLAGS="-arch arm64 -stdlib=libc++ -mmacosx-version-min=11.0" libqm-dsp.a >/dev/null
fi

QM_DSP_DIR="$out/vendor/qm-dsp" cargo build --release \
  --manifest-path "$here/Cargo.toml" --target-dir "$out/target"
spike="$out/target/release/keybpm-spike"

# Ground truth from copies (cp -c clones), never the testing ground in place.
cp -c "$local_dir/serato/Library/master.sqlite" "$out/gt/master.sqlite"
cp -c "$local_dir/rekordbox/master.db" "$out/gt/master.db"
"$spike" truth "$out/gt/master.sqlite" "$out/gt/master.db" "$music" > "$out/truth.jsonl" 2>/dev/null
python3 -I "$here/tags.py" "$music" "$out/truth.jsonl" "$spike" > "$out/truth_tags.jsonl"

# Fast candidates on every track; every candidate on an evenly spaced subset;
# then a sequential run on 20 tracks for per-track timings without contention.
SKIP_SLOW=1 "$spike" analyze "$music" "$models" 3 > "$out/fast_all.jsonl"
"$spike" analyze "$music" "$models" 5 "$subset" > "$out/subset.jsonl"
"$spike" analyze "$music" "$models" 1 20 > "$out/timing.jsonl"

for f in fast_all subset timing; do
  echo "=== $f"
  python3 -I "$here/score.py" "$out/truth_tags.jsonl" "$out/$f.jsonl"
done
