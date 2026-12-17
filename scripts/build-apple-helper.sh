#!/usr/bin/env bash
# Builds overtone-apple, the Swift helper for Apple's on-device frameworks
# (native/apple-helper), and stages it where Tauri bundles sidecars.
#
# usage: scripts/build-apple-helper.sh [--arch arm64|x86_64 | --universal]
#
# With --arch it builds for that architecture only, as each release app does.
# Without options it builds for this Mac's architecture: the binary lands
# in target/apple-helper/release/ (where debug builds of Overtone find it) and
# is staged as app/src-tauri/binaries/overtone-apple-<host triple>.
# With --universal it builds arm64 and x86_64 and stages
# overtone-apple-universal-apple-darwin for `tauri build --target
# universal-apple-darwin`, plus a thin copy per architecture, because that
# build compiles each architecture separately and Tauri's build script checks
# for the per-architecture sidecar on each pass.
#
# Music Understanding is compiled in only when the SDK has it (Xcode 27 or
# later); otherwise the helper reports it as unsupported. The build warns
# when that happens, and fails instead when APPLE_HELPER_REQUIRE_SDK=1 (set
# in CI's Xcode 27 job and the release build) so a release can't drop a
# feature unnoticed.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "The Apple helper only builds on macOS; skipping." >&2
    exit 0
fi

package=native/apple-helper
scratch=target/apple-helper
binaries=app/src-tauri/binaries
mkdir -p "$binaries"

sdk=$(xcrun --sdk macosx --show-sdk-path)
for framework in MusicUnderstanding FoundationModels; do
    if [[ ! -d "$sdk/System/Library/Frameworks/$framework.framework" ]]; then
        message="The macOS SDK at $sdk has no $framework, so the helper is built without it. Use a newer Xcode to include it."
        if [[ "${APPLE_HELPER_REQUIRE_SDK:-}" == 1 ]]; then
            if [[ -n "${GITHUB_ACTIONS:-}" ]]; then echo "::error::$message"; else echo "error: $message" >&2; fi
            exit 1
        fi
        if [[ -n "${GITHUB_ACTIONS:-}" ]]; then echo "::warning::$message"; else echo "warning: $message" >&2; fi
    fi
done

if [[ "${1:-}" == "--universal" ]]; then
    flags=(-c release --package-path "$package" --scratch-path "$scratch" --arch arm64 --arch x86_64)
    swift build "${flags[@]}" --product overtone-apple
    built="$(swift build "${flags[@]}" --show-bin-path)/overtone-apple"
    triple=universal-apple-darwin
elif [[ "${1:-}" == "--arch" ]]; then
    case "${2:-}" in
        arm64) triple=aarch64-apple-darwin ;;
        x86_64) triple=x86_64-apple-darwin ;;
        *) echo "error: --arch must be arm64 or x86_64" >&2; exit 2 ;;
    esac
    flags=(-c release --package-path "$package" --scratch-path "$scratch" --arch "$2")
    swift build "${flags[@]}" --product overtone-apple
    built="$(swift build "${flags[@]}" --show-bin-path)/overtone-apple"
else
    flags=(-c release --package-path "$package" --scratch-path "$scratch")
    swift build "${flags[@]}" --product overtone-apple
    built="$(swift build "${flags[@]}" --show-bin-path)/overtone-apple"
    triple=$(rustc -vV | awk '/^host: / {print $2}')
fi

cp "$built" "$binaries/overtone-apple-$triple"
# An Intel build can't run on an Apple silicon Mac without Rosetta.
echo "Built $("$built" version 2>/dev/null || echo overtone-apple) -> $binaries/overtone-apple-$triple"
if [[ "$triple" == universal-apple-darwin ]]; then
    lipo "$built" -thin arm64 -output "$binaries/overtone-apple-aarch64-apple-darwin"
    lipo "$built" -thin x86_64 -output "$binaries/overtone-apple-x86_64-apple-darwin"
fi
