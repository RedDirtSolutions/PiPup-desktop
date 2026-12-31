#!/bin/sh
# Puts the app and every library it needs in one file. It runs on systems as new as the one this runs on, so releases
# are made on the oldest one that is supported: see container.sh.
# Usage: appimage.sh <the built app> <version> <licences file> <folder for the AppImage> <AppImage runtime>
# Without a runtime only the folder that would be packed is made.
set -e
app=$(realpath "$1") version=$2 licences=$(realpath "$3") out=$(realpath "$4") runtime=${5:+$(realpath "$5")}
here=$(cd "$(dirname "$0")" && pwd)
id=au.com.reddirtsolutions.pipupdesktop
arch=$(uname -m)
system=/usr/lib/$(gcc -print-multiarch)
root=$out/PiPup-desktop.AppDir
rm -rf "$root"
"$here/stage.sh" "$app" "$root"
rm -r "$root/usr/lib/firewalld"
lib=$root/usr/lib
mkdir -p "$lib/gstreamer" "$lib/gio" "$lib/gdk-pixbuf"

# WebKit has a fixed place for its processes; web_engine.rs tells it the new one
webkit=$system/webkitgtk-6.0
mkdir -p "$lib/webkitgtk-6.0/injected-bundle"
cp "$webkit/WebKitNetworkProcess" "$webkit/WebKitWebProcess" "$lib/webkitgtk-6.0/"
[ ! -e "$webkit/WebKitGPUProcess" ] || cp "$webkit/WebKitGPUProcess" "$lib/webkitgtk-6.0/"
cp "$webkit/injected-bundle/"*.so "$lib/webkitgtk-6.0/injected-bundle/"
echo "$webkit" > "$lib/webkitgtk-6.0.place"

for plugin in \
    coreelements app playback typefindfunctions autodetect gio soup tcp udp \
    audioconvert audioresample audioparsers volume videoconvertscale videofilter opengl \
    webrtc nice dtls srtp sctp rtp rtpmanager rtpmanagerbad rtsp sdpelem \
    adaptivedemux2 hls mpegtsdemux isomp4 matroska ogg wavparse id3demux icydemux multipart \
    videoparsersbad openh264 de265 va nvcodec vpx dav1d jpeg \
    opus vorbis flac mpg123 faad mulaw alaw \
    pulseaudio alsa; do
    if [ -e "$system/gstreamer-1.0/libgst$plugin.so" ]; then
        cp "$system/gstreamer-1.0/libgst$plugin.so" "$lib/gstreamer/"
    else
        echo "without GStreamer's $plugin, which is not installed here" >&2
    fi
done
cp "$system/gstreamer1.0/gstreamer-1.0/gst-plugin-scanner" "$lib/gstreamer/"
cp "$system/gio/modules/libgiognutls.so" "$lib/gio/"
cp "$system/gdk-pixbuf-2.0/2.10.0/loaders/"*svg*.so "$lib/"
# without a path the loader is looked for among the other libraries
sed "s|^\"/.*/|\"|" "$system/gdk-pixbuf-2.0/2.10.0/loaders.cache" | awk 'BEGIN { RS = ""; ORS = "\n\n" } /svg/' > "$lib/gdk-pixbuf/loaders.cache"

# Everything these need, apart from what belongs to the system it runs on: the C library, graphics drivers and what they
# share with us, and fonts. This is the list of the AppImage project, shortened to what turns up here.
theirs='ld-linux.*|libc|libm|libdl|libpthread|librt|libresolv|libutil|libstdc\+\+|libgcc_s|libGL|libEGL|libGLX|libOpenGL|libGLdispatch|libGLESv2|libdrm|libgbm|libglapi|libxcb|libxcb-dri[23]|libX11|libX11-xcb|libwayland-client|libasound|libfontconfig|libfreetype|libexpat|libz|libuuid|libgpg-error|libcom_err|libp11-kit|libICE|libSM|libva|libva-drm|libva-x11'
find "$root" -type f \( -perm -u+x -o -name '*.so*' \) -exec ldd {} + 2>/dev/null | awk '$2 == "=>" && $3 ~ /^\// { print $3 }' | sort -u |
    grep -vE "/($theirs)\.so" | while read -r library; do
        [ -e "$lib/$(basename "$library")" ] || cp -L "$library" "$lib/"
    done

mkdir -p "$root/usr/share/glib-2.0/schemas" "$root/usr/share/icons"
cp /usr/share/glib-2.0/schemas/org.gtk.gtk4.*.xml /usr/share/glib-2.0/schemas/org.gnome.desktop.interface.gschema.xml \
    /usr/share/glib-2.0/schemas/org.gnome.desktop.enums.xml /usr/share/glib-2.0/schemas/org.gnome.desktop.a11y*.xml "$root/usr/share/glib-2.0/schemas/" 2>/dev/null || true
glib-compile-schemas "$root/usr/share/glib-2.0/schemas"
mkdir -p "$root/usr/share/icons/Adwaita"
cp -r /usr/share/icons/Adwaita/symbolic /usr/share/icons/Adwaita/index.theme "$root/usr/share/icons/Adwaita/"

doc=$root/usr/share/doc/pipup-desktop
mkdir -p "$doc"
cp "$here/../../LICENSE" "$doc/LICENSE"
cp "$licences" "$doc/third-party.txt"
# Debian's licence notices refer to the full texts in this folder, which other systems don't have
cp -rL /usr/share/common-licenses "$doc/common-licenses"
printf '%s\n' adwaita-icon-theme gsettings-desktop-schemas libgtk-4-common > "$doc/more"
# where the source of each library is, in the very version that is in here
{
    cat << END
PiPup-desktop itself is under the MIT licence, in the file LICENSE. This AppImage also contains libraries under the GNU
General Public License, version 2 or later, among them FAAD2, LZO and JBIG-KIT. The AppImage as a whole is passed on under
the GNU General Public License, version 3: common-licenses/GPL-3. The source of PiPup-desktop, and of those three, is at
https://github.com/RedDirtSolutions/PiPup-desktop/releases

Code from FAAD2 is copyright (c) Nero AG, www.nero.com

The start of the file, which opens it, is the runtime of the AppImage project:
https://github.com/AppImage/type2-runtime/releases/tag/${runtime##*-}

The libraries in usr/lib are unmodified files of these packages, only without debug symbols; the icons and settings
schemas in usr/share are from them too. Their licences are in the folder licences. Where those name a file in
/usr/share/common-licenses, it is in the folder common-licenses. Their source is at the address behind each.

END
    find "$lib" -type f -printf '%f\n' | sort -u | while read -r name; do
        find -L "$system" /usr/lib/gcc -name "$name" -print -quit 2>/dev/null
    done | xargs -r realpath | xargs -r dpkg -S 2>/dev/null | cut -d: -f1 |
        cat - "$doc/more" | sort -u | while read -r package; do
        dpkg-query -W -f '${binary:Package} ${source:Package} ${source:Version}\n' "$package" 2>/dev/null | head -1
    done | while read -r package source source_version; do
        echo "${package%:*}: https://snapshot.debian.org/package/$source/$source_version/"
        mkdir -p "$doc/licences"
        [ ! -e "/usr/share/doc/${package%:*}/copyright" ] || cp -L "/usr/share/doc/${package%:*}/copyright" "$doc/licences/${package%:*}.txt"
    done
} > "$doc/libraries.txt"
rm "$doc/more"

find "$lib" -type f -name '*.so*' -exec strip --strip-unneeded {} + 2>/dev/null || true
install -m755 "$here/AppRun" "$root/AppRun"
cp "$root/usr/share/applications/$id.desktop" "$root/usr/share/icons/hicolor/256x256/apps/$id.png" "$root/"
ln -s $id.png "$root/.DirIcon"

if [ -z "$runtime" ]; then
    echo "$root"
    exit
fi
file=$out/PiPup-desktop-$version-linux-$arch.AppImage
mksquashfs "$root" "$file.part" -root-owned -noappend -quiet -no-progress -comp zstd -Xcompression-level 19 -b 1M >&2
cat "$runtime" "$file.part" > "$file"
rm "$file.part"
chmod +x "$file"
rm -r "$root"
echo "$file"
