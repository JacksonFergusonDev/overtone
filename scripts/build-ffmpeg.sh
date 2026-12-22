#!/usr/bin/env bash
# Builds the audio-only ffmpeg that the Mac and Linux apps bundle, from pinned
# sources, and stages it where Tauri bundles sidecars. It is called
# overtone-ffmpeg, because a .deb puts it in /usr/bin beside the system's.
#
# usage: scripts/build-ffmpeg.sh [--arch arm64|x86_64] [--force]
#        scripts/build-ffmpeg.sh --sources FILE
#
# It builds for this machine's architecture unless --arch says otherwise (only a
# Mac can build for the other one), and does
# nothing when the staged binary was built by this version of the script
# (--force rebuilds). The licenses go to app/src-tauri/binaries/ffmpeg-licenses,
# which Tauri bundles too. --sources writes the source archives and this script
# to one .tar, which every release publishes because the LGPL asks for it.
#
# Everything is LGPL: no --enable-gpl, --enable-version3 or --enable-nonfree.
# The only libraries it links dynamically are the system's own. The component list
# is what crates/ffmpeg, overtone_core::export and the companion transcoder
# ask for; engineering/decisions/ffmpeg.md explains it.
#
# Needs a C compiler, make, CMake, and NASM. On Linux it also needs the zlib
# headers, and it runs on the glibc it was built with or newer.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

os=$(uname -s)
case $os in
    Darwin | Linux) ;;
    *) echo "The bundled ffmpeg builds on macOS and Linux only; skipping." >&2; exit 0 ;;
esac

ffmpeg_version=9.1
ffmpeg_sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
# Not 4.1: it measured worse at 320 kbps (engineering/decisions/ffmpeg.md).
lame_version=3.100
lame_sha256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
soxr_version=0.1.3
soxr_sha256=b111c15fdc8c029989330ff559184198c161100a59312f5dc19ddeb9b5a15889
opus_version=1.6.1
opus_sha256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1

arch=$(uname -m)
force=0
sources_out=
while [[ $# -gt 0 ]]; do
    case $1 in
        --arch) arch=${2:?--arch needs arm64 or x86_64}; shift ;;
        --force) force=1 ;;
        --sources) sources_out=${2:?--sources needs a file name}; shift ;;
        *) echo "error: unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
case $os-$arch in
    Darwin-arm64) triple=aarch64-apple-darwin ;;
    Darwin-x86_64) triple=x86_64-apple-darwin ;;
    Linux-arm64 | Linux-aarch64) arch=aarch64 triple=aarch64-unknown-linux-gnu ;;
    Linux-x86_64) triple=x86_64-unknown-linux-gnu ;;
    *) echo "error: --arch must be arm64 or x86_64, not $arch" >&2; exit 2 ;;
esac
if [[ $os == Linux && "$arch" != "$(uname -m)" ]]; then
    echo "error: build the $arch ffmpeg on an $arch Linux machine" >&2
    exit 2
fi

# Keep this equal to bundle.macOS.minimumSystemVersion in tauri.conf.json. An
# older target links a Swift library that those systems don't ship.
export MACOSX_DEPLOYMENT_TARGET=11.0

root=$PWD/target/ffmpeg
sources=$root/sources
binaries=$PWD/app/src-tauri/binaries
jobs=$(getconf _NPROCESSORS_ONLN)
staged=$binaries/overtone-ffmpeg-$triple
stamp=$root/$arch/stamp
script_hash=$(shasum -a 256 scripts/build-ffmpeg.sh | cut -d ' ' -f 1)
mkdir -p "$sources" "$binaries"

if [[ -z "$sources_out" && $force == 0 && -x "$staged" && -d "$binaries/ffmpeg-licenses" &&
    "$(cat "$stamp" 2>/dev/null)" == "$script_hash" ]]; then
    echo "ffmpeg $ffmpeg_version for $arch is up to date"
    exit 0
fi

for tool in cmake nasm; do
    command -v "$tool" >/dev/null || { echo "error: $tool is missing. Install it with Homebrew or apt." >&2; exit 1; }
done
# ffmpeg's configure finds libopus through it.
command -v pkg-config >/dev/null || { echo "error: pkg-config is missing. Install pkgconf with Homebrew or pkg-config with apt." >&2; exit 1; }

# fetch URL SHA256: downloads into $sources unless a verified copy is there.
fetch() {
    local file=$sources/${1##*/}
    if ! echo "$2  $file" | shasum -a 256 --check --status 2>/dev/null; then
        curl --fail --silent --show-error --location --retry 5 --retry-all-errors --output "$file.part" "$1"
        echo "$2  $file.part" | shasum -a 256 --check --status ||
            { rm -f "$file.part"; echo "error: $1 doesn't match its pinned checksum" >&2; exit 1; }
        mv "$file.part" "$file"
    fi
}

fetch "https://ffmpeg.org/releases/ffmpeg-$ffmpeg_version.tar.xz" "$ffmpeg_sha256"
fetch "https://downloads.sourceforge.net/project/lame/lame/$lame_version/lame-$lame_version.tar.gz" "$lame_sha256"
fetch "https://downloads.sourceforge.net/project/soxr/soxr-$soxr_version-Source.tar.xz" "$soxr_sha256"
fetch "https://downloads.xiph.org/releases/opus/opus-$opus_version.tar.gz" "$opus_sha256"

if [[ -n "$sources_out" ]]; then
    tar -cf "$sources_out" -C "$sources" "ffmpeg-$ffmpeg_version.tar.xz" \
        "lame-$lame_version.tar.gz" "soxr-$soxr_version-Source.tar.xz" \
        "opus-$opus_version.tar.gz" \
        -C "$PWD/scripts" build-ffmpeg.sh
    exit 0
fi

# The commas are part of ffmpeg's own list syntax.
# shellcheck disable=SC2054
components=(
    --disable-everything --disable-autodetect --disable-network --disable-doc
    --disable-ffplay --disable-ffprobe --enable-ffmpeg --enable-static --disable-shared
    --disable-debug
    --enable-libmp3lame --enable-libopus --enable-libsoxr --enable-zlib
    --enable-protocol=file,pipe
    --enable-demuxer=aac,aiff,asf,caf,flac,mov,mp3,ogg,w64,wav
    --enable-muxer=adts,aiff,flac,ipod,mp3,mp4,null,ogg,opus,wav
    --enable-parser=aac,ac3,flac,mpegaudio,opus,vorbis
    --enable-decoder=aac,aac_fixed,alac,flac,mp3,mp3float,opus,vorbis,wmalossless,wmapro,wmav1,wmav2
    --enable-decoder=pcm_alaw,pcm_f32be,pcm_f32le,pcm_f64be,pcm_f64le,pcm_mulaw,pcm_s16be,pcm_s16le,pcm_s24be,pcm_s24le,pcm_s32be,pcm_s32le,pcm_s8,pcm_u8
    # Files Overtone scans can hold these too (MP2 renamed to .mp3, ADPCM in WAV
    # and AIFC, AC-3 in .m4a), and Symphonia reads none of them.
    --enable-decoder=ac3,adpcm_ima_qt,adpcm_ima_wav,adpcm_ms,eac3,mp1,mp1float,mp2,mp2float
    # Cover art is only ever copied, but ffmpeg decodes it to learn its size,
    # and refuses to write a picture whose size it doesn't know. PNG needs zlib.
    --enable-decoder=bmp,gif,mjpeg,png,tiff,webp
    --enable-encoder=alac,flac,libmp3lame,libopus,pcm_f32le,pcm_s16be,pcm_s16le,pcm_s24be,pcm_s24le
    --enable-filter=aformat,anull,aresample,astats,ebur128,silencedetect,volumedetect
)
# Apple's AAC encoder is the better one, and Linux doesn't have it.
if [[ $os == Darwin ]]; then
    components+=(--enable-audiotoolbox --enable-encoder=aac_at)
else
    components+=(--enable-encoder=aac --extra-libs=-lm)
fi

# build ARCH: leaves the stripped binary at $root/ARCH/ffmpeg.
build() {
    local arch=$1 work=$root/$1 prefix=$root/$1/prefix
    local cc=cc flags="-O3 -fPIC" archflag="" cross=() cmake_platform=()
    if [[ $os == Darwin ]]; then
        cc=clang archflag="-arch $arch" flags="-arch $arch -O3"
        cmake_platform=(-DCMAKE_OSX_ARCHITECTURES="$arch"
            -DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR="$arch")
        if [[ "$arch" != "$(uname -m)" ]]; then
            cross=(--enable-cross-compile --target-os=darwin)
        fi
    fi
    rm -rf "$work"
    mkdir -p "$work/lame" "$work/soxr" "$work/opus" "$work/ffmpeg" "$prefix"
    tar -xf "$sources/lame-$lame_version.tar.gz" -C "$work/lame" --strip-components 1
    tar -xf "$sources/soxr-$soxr_version-Source.tar.xz" -C "$work/soxr" --strip-components 1
    tar -xf "$sources/opus-$opus_version.tar.gz" -C "$work/opus" --strip-components 1
    tar -xf "$sources/ffmpeg-$ffmpeg_version.tar.xz" -C "$work/ffmpeg" --strip-components 1

    (cd "$work/lame" && ./configure --prefix="$prefix" --host="$triple" \
        --disable-shared --enable-static --disable-frontend --disable-decoder \
        --disable-dependency-tracking CC="$cc" CFLAGS="$flags" LDFLAGS="$archflag" &&
        make -j"$jobs" && make install) >"$work/lame.log" 2>&1 ||
        { tail -40 "$work/lame.log" >&2; return 1; }

    (cmake -S "$work/soxr" -B "$work/soxr/build" -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_INSTALL_PREFIX="$prefix" \
        -DCMAKE_INSTALL_LIBDIR=lib -DLIB_INSTALL_DIR="$prefix/lib" \
        -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
        ${cmake_platform[@]+"${cmake_platform[@]}"} \
        -DBUILD_SHARED_LIBS=OFF -DBUILD_TESTS=OFF -DBUILD_EXAMPLES=OFF -DWITH_OPENMP=OFF &&
        cmake --build "$work/soxr/build" -j "$jobs" &&
        cmake --install "$work/soxr/build") >"$work/soxr.log" 2>&1 ||
        { tail -40 "$work/soxr.log" >&2; return 1; }

    (cmake -S "$work/opus" -B "$work/opus/build" -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
        -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
        ${cmake_platform[@]+"${cmake_platform[@]}"} \
        -DBUILD_SHARED_LIBS=OFF -DOPUS_BUILD_SHARED_LIBRARY=OFF \
        -DOPUS_BUILD_TESTING=OFF -DOPUS_BUILD_PROGRAMS=OFF \
        -DOPUS_INSTALL_PKG_CONFIG_MODULE=ON &&
        cmake --build "$work/opus/build" -j "$jobs" &&
        cmake --install "$work/opus/build") >"$work/opus.log" 2>&1 ||
        { tail -40 "$work/opus.log" >&2; return 1; }

    (cd "$work/ffmpeg" && PKG_CONFIG_PATH="$prefix/lib/pkgconfig" ./configure \
        --prefix="$prefix" --arch="$arch" --cc="$cc" \
        --extra-cflags="$archflag -I$prefix/include" \
        --extra-ldflags="$archflag -L$prefix/lib" \
        ${cross[@]+"${cross[@]}"} "${components[@]}" &&
        make -j"$jobs" ffmpeg) >"$work/ffmpeg.log" 2>&1 ||
        { tail -40 "$work/ffmpeg.log" >&2; return 1; }

    cp "$work/ffmpeg/ffmpeg" "$work/ffmpeg.bin"
    strip -x "$work/ffmpeg.bin"
    # Anything outside the system would be missing on users' machines.
    if [[ $os == Linux ]]; then
        if readelf -d "$work/ffmpeg.bin" | grep NEEDED |
            grep -vE '\[(libc|libm|libz|libpthread|libdl|ld-linux[^]]*)\.so[^]]*\]'; then
            echo "error: the ffmpeg links a library beyond glibc and zlib" >&2
            return 1
        fi
    elif otool -L "$work/ffmpeg.bin" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)'; then
        echo "error: the $arch ffmpeg links a library macOS doesn't ship" >&2
        return 1
    fi
}

build "$arch"
cp "$root/$arch/ffmpeg.bin" "$staged"
if [[ $os == Darwin ]]; then codesign --force --sign - "$staged" 2>/dev/null; fi
licenses=$binaries/ffmpeg-licenses
mkdir -p "$licenses"
cp "$root/$arch/ffmpeg/COPYING.LGPLv2.1" "$licenses/FFmpeg-COPYING.LGPLv2.1"
cp "$root/$arch/ffmpeg/LICENSE.md" "$licenses/FFmpeg-LICENSE.md"
cp "$root/$arch/lame/COPYING" "$licenses/LAME-COPYING"
cp "$root/$arch/opus/COPYING" "$licenses/opus-COPYING"
cp "$root/$arch/soxr/LICENCE" "$licenses/soxr-LICENCE"
cp "$root/$arch/soxr/COPYING.LGPL" "$licenses/soxr-COPYING.LGPL"
# The FFT that soxr uses with SIMD has its own license, in its first comments.
sed -n '1,/PFFFT : a Pretty Fast FFT/p' "$root/$arch/soxr/src/pffft.c" >"$licenses/soxr-pffft-LICENSE"
echo "$script_hash" >"$stamp"
echo "Built ffmpeg $ffmpeg_version ($(($(wc -c <"$staged") / 1024)) KB) -> app/src-tauri/binaries/overtone-ffmpeg-$triple"
