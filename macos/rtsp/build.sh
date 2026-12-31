#!/bin/sh
# Builds RTSPReader.xcframework: FFmpeg's RTSP reader and nothing else, for Apple silicon
# and Intel. Run it once, or after changing rtsp_reader.c or the FFmpeg version.
set -e
cd "$(dirname "$0")"
version=9.1
sha256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
work=build
out=../PiPupDesktopKit/Frameworks
mkdir -p $work
archive=$work/ffmpeg-$version.tar.xz
[ -f $archive ] || curl -fsSL -o $archive https://ffmpeg.org/releases/ffmpeg-$version.tar.xz
echo "$sha256  $archive" | shasum -a 256 -c - >/dev/null || { echo "FFmpeg download does not match its checksum" >&2; exit 1; }
[ -d $work/ffmpeg-$version ] || tar -xf $archive -C $work

here=$PWD
build() {
    arch=$1; flags="-arch $arch -mmacosx-version-min=15.0 -Os"
    mkdir -p $work/$arch && cd $work/$arch
    # LGPL parts only: no --enable-gpl and no --enable-nonfree
    [ -f install/$version ] || ../ffmpeg-$version/configure --arch=$arch --target-os=darwin --enable-cross-compile --cc="clang" \
        --extra-cflags="$flags" --extra-ldflags="$flags" --disable-x86asm --prefix="$PWD/install" \
        --disable-everything --disable-autodetect --disable-programs --disable-doc --disable-debug \
        --disable-avdevice --disable-avfilter --disable-swscale --disable-swresample \
        --enable-static --disable-shared --enable-network --enable-securetransport \
        --enable-demuxer=rtsp --enable-protocol=tcp,udp,rtp,tls --enable-parser=h264,hevc,aac >configure.log 2>&1 \
        || { tail -20 configure.log >&2; exit 1; }
    [ -f install/$version ] || make -j4 install >make.log 2>&1 || { grep -m5 'error' make.log >&2; exit 1; }
    touch install/$version
    clang $flags -dynamiclib -fvisibility=hidden -Wl,-dead_strip -I install/include "$here/rtsp_reader.c" \
        install/lib/libavformat.a install/lib/libavcodec.a install/lib/libavutil.a \
        -framework Security -framework CoreFoundation \
        -Wl,-exported_symbol,_rtsp_\* -install_name @rpath/RTSPReader.framework/Versions/A/RTSPReader -o RTSPReader
}
(build arm64) & arm=$!
(build x86_64) & intel=$!
wait $arm; wait $intel

f=$work/RTSPReader.framework
rm -rf $f && mkdir -p $f/Versions/A/Headers $f/Versions/A/Modules $f/Versions/A/Resources
lipo -create $work/arm64/RTSPReader $work/x86_64/RTSPReader -output $f/Versions/A/RTSPReader
strip -x $f/Versions/A/RTSPReader
cp rtsp_reader.h $f/Versions/A/Headers/
cp $work/ffmpeg-$version/COPYING.LGPLv2.1 $f/Versions/A/Resources/
cat > $f/Versions/A/Modules/module.modulemap <<MAP
framework module RTSPReader { header "rtsp_reader.h" export * }
MAP
cat > $f/Versions/A/Resources/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>au.com.reddirtsolutions.rtspreader</string>
<key>CFBundleName</key><string>RTSPReader</string>
<key>CFBundleExecutable</key><string>RTSPReader</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
</dict></plist>
PLIST
ln -s A $f/Versions/Current
for item in RTSPReader Headers Modules Resources; do ln -s Versions/Current/$item $f/$item; done
codesign -f -s - $f 2>/dev/null
mkdir -p $out && rm -rf $out/RTSPReader.xcframework
xcodebuild -create-xcframework -framework $f -output $out/RTSPReader.xcframework >/dev/null
echo "built: $(du -h $f/Versions/A/RTSPReader | cut -f1 | tr -d ' ') for both processors"
