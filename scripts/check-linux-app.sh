#!/usr/bin/env bash
# Installs a built Linux package and starts the app, as a smoke test:
#   scripts/check-linux-app.sh PATH/Overtone_0.1.0_linux-x86_64
# The path is without its extension: it checks the .deb and the .AppImage there.
#
# It installs the .deb with apt, so run it only on a throwaway machine such as a
# CI runner or container. Needs xvfb and dbus. It can't check sound, how the
# window looks, or a real GPU (engineering/manual-verification.md).
set -euo pipefail

base=$(realpath -m "$1")
sudo=()
if [[ "$(id -u)" != 0 ]]; then sudo=(sudo); fi
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT

# start COMMAND...: the app must still be running after 20 seconds, with its
# library made and no panic logged.
start() {
    local log=$home/output.log status=0
    rm -rf "$home/state"
    mkdir -p "$home/state"
    env HOME="$home/state" XDG_DATA_HOME="$home/state/data" XDG_CACHE_HOME="$home/state/cache" \
        XDG_CONFIG_HOME="$home/state/config" LIBGL_ALWAYS_SOFTWARE=1 \
        timeout --kill-after=5 20 dbus-run-session -- xvfb-run -a "$@" >"$log" 2>&1 || status=$?
    cat "$log"
    if [[ "$status" != 124 && "$status" != 137 ]]; then
        echo "error: $1 stopped by itself (exit $status)" >&2
        return 1
    fi
    if grep -rnE 'panicked at|error while loading shared libraries' "$log" "$home/state/data"; then
        echo "error: $1 crashed" >&2
        return 1
    fi
    if [[ -z "$(find "$home/state" -name 'library.sqlite' -print -quit)" ]]; then
        echo "error: $1 never opened its library" >&2
        find "$home/state" -type f >&2
        return 1
    fi
}

"${sudo[@]}" apt-get install -y "$base.deb"
dpkg-deb --field "$base.deb" Package Version Architecture Depends
test -s /usr/lib/Overtone/models/beat_this_small.onnx
test -s /usr/lib/Overtone/licenses/FFmpeg-COPYING.LGPLv2.1
test -s /usr/lib/Overtone/THIRD-PARTY-NOTICES.md
test -s /usr/share/applications/Overtone.desktop
/usr/bin/overtone-ffmpeg -hide_banner -version | head -1
if ldd /usr/bin/Overtone | grep 'not found'; then exit 1; fi
start /usr/bin/Overtone

chmod +x "$base.AppImage"
(cd "$home" && "$base.AppImage" --appimage-extract >/dev/null)
test -s "$home/squashfs-root/usr/lib/Overtone/models/beat_this_small.onnx"
"$home/squashfs-root/usr/bin/overtone-ffmpeg" -hide_banner -version | head -1
# Extracting first means the machine doesn't need FUSE.
start "$base.AppImage" --appimage-extract-and-run
echo "Both packages start."
