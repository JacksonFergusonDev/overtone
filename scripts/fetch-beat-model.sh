#!/usr/bin/env bash
# Fetches the Beat This! beat network that the Intel Mac and Linux apps bundle,
# and stages it where tauri.intel.conf.json and tauri.linux-bundle.conf.json in
# app/src-tauri pick it up. The Apple
# silicon app has a Core ML build of it instead, compiled into the binary.
#
# The commit is the one crates/audio/src/analysis/beats.rs pins (a test there
# checks that they match).
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

commit=1ae768e78f1ad83b0ed3886241dc29ffde853c40
sha256=a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f
file=app/src-tauri/binaries/models/beat_this_small.onnx

verify() { echo "$sha256  $1" | shasum -a 256 --check --status 2>/dev/null; }

if ! verify "$file"; then
    mkdir -p "$(dirname "$file")"
    curl --fail --silent --show-error --location --retry 3 --output "$file.part" \
        "https://raw.githubusercontent.com/danigb/beat-this-rs/$commit/models/beat_this_small.onnx"
    verify "$file.part" || { rm -f "$file.part"; echo "error: the Beat This! model doesn't match its pinned checksum" >&2; exit 1; }
    mv "$file.part" "$file"
fi
echo "Beat This! model -> $file"
