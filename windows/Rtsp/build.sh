#!/bin/sh
# Builds RTSPReader.dll: FFmpeg's RTSP reader and nothing else, for x64 and ARM64. Run it once in WSL, or after
# changing ../../macos/rtsp/rtsp_reader.c or the FFmpeg version. Needs curl, make and xz.
set -e
cd "$(dirname "$0")"
here=$PWD
version=9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
compiler=20261215
compiler_sha256=7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be
# WSL is slow on the Windows disk
work=${XDG_CACHE_HOME:-$HOME/.cache}/pipup-desktop-rtsp
mkdir -p "$work" && cd "$work"

fetch() { # url, file, checksum
    [ -f "$2" ] || { curl -fsSL -o "$2.part" "$1" && mv "$2.part" "$2"; }
    echo "$3  $2" | sha256sum -c - >/dev/null || { echo "$2 does not match its checksum" >&2; exit 1; }
}
fetch https://ffmpeg.org/releases/ffmpeg-$version.tar.xz ffmpeg-$version.tar.xz $sha256
name=llvm-mingw-$compiler-ucrt-ubuntu-22.04-x86_64
fetch https://github.com/mstorsjo/llvm-mingw/releases/download/$compiler/$name.tar.xz $name.tar.xz $compiler_sha256
[ -d ffmpeg-$version ] || tar -xf ffmpeg-$version.tar.xz
[ -d $name ] || tar -xf $name.tar.xz
export PATH="$work/$name/bin:$PATH"
printf 'EXPORTS\nrtsp_create\nrtsp_open\nrtsp_video\nrtsp_audio\nrtsp_read\nrtsp_cancel\nrtsp_close\n' > exports.def

build() { # FFmpeg's name for the processor, .NET's name
    mkdir -p "$work/$1" "$here/$2" && cd "$work/$1"
    # LGPL parts only: no --enable-gpl and no --enable-nonfree
    [ -f install/$version ] || ../ffmpeg-$version/configure --arch=$1 --target-os=mingw32 --enable-cross-compile \
        --cross-prefix=$1-w64-mingw32- --cc=$1-w64-mingw32-clang --extra-cflags=-Os --disable-x86asm --prefix="$PWD/install" \
        --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-debug \
        --disable-avdevice --disable-avfilter --disable-swscale --disable-swresample \
        --enable-static --disable-shared --enable-network --enable-schannel \
        --enable-demuxer=rtsp --enable-protocol=tcp,udp,rtp,tls --enable-parser=h264,hevc,aac >configure.log 2>&1 \
        || { tail -20 configure.log >&2; exit 1; }
    [ -f install/$version ] || make -j4 install >make.log 2>&1 || { grep -m5 error make.log >&2; exit 1; }
    touch install/$version
    # strlcpy is the one function in rtsp_reader.c that Windows does not have
    $1-w64-mingw32-clang -Os -shared -static -s -Dstrlcpy=av_strlcpy -include install/include/libavutil/avstring.h -I install/include \
        "$here/../../macos/rtsp/rtsp_reader.c" ../exports.def install/lib/libavformat.a install/lib/libavcodec.a install/lib/libavutil.a \
        -lws2_32 -lsecur32 -lcrypt32 -lncrypt -lbcrypt -lole32 -luser32 -o "$here/$2/RTSPReader.dll"
}
(build x86_64 win-x64) & intel=$!
(build aarch64 win-arm64) & arm=$!
wait $intel; wait $arm
cp ffmpeg-$version/COPYING.LGPLv2.1 "$here/"
echo "built: $(du -h "$here/win-x64/RTSPReader.dll" | cut -f1) for x64, $(du -h "$here/win-arm64/RTSPReader.dll" | cut -f1) for ARM64"
