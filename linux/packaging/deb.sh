#!/bin/sh
# Usage: deb.sh <the built app> <version> <licences file> <folder for the package>
set -e
app=$(realpath "$1") version=$2 licences=$(realpath "$3") out=$(realpath "$4")
here=$(cd "$(dirname "$0")" && pwd)
arch=$(dpkg --print-architecture)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
root=$work/debian/pipup-desktop
"$here/stage.sh" "$app" "$root"
install -Dm644 "$here/../data/ufw" "$root/etc/ufw/applications.d/pipup-desktop"
doc=$root/usr/share/doc/pipup-desktop; mkdir -p "$doc" "$root/DEBIAN"
{
    echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
    echo "Source: https://github.com/RedDirtSolutions/PiPup-desktop"
    printf '\nFiles: *\nCopyright: 2026 Red Dirt Solutions\nLicense: Expat\n'
    sed -n '/^Permission/,$ { s/^$/./; s/^/ /; p }' "$here/../../LICENSE"
    printf '\nComment: The libraries in the app and their licences are in third-party.gz.\n'
} > "$doc/copyright"
gzip -9nc "$licences" > "$doc/third-party.gz"
printf 'pipup-desktop (%s) stable; urgency=medium\n\n  * See https://github.com/RedDirtSolutions/PiPup-desktop/releases\n\n -- Red Dirt Solutions <support@reddirtsolutions.com.au>  %s\n' \
    "$version" "$(date -uR ${SOURCE_DATE_EPOCH:+-d @$SOURCE_DATE_EPOCH})" | gzip -9n > "$doc/changelog.gz"
echo /etc/ufw/applications.d/pipup-desktop > "$root/DEBIAN/conffiles"

# the libraries it is linked with, in the versions it needs
printf 'Source: pipup-desktop\n\nPackage: pipup-desktop\nArchitecture: any\n' > "$work/debian/control"
libraries=$(cd "$work" && dpkg-shlibdeps -O "$root/usr/bin/pipup-desktop" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
[ -n "$libraries" ] || { echo "the needed libraries could not be found" >&2; exit 1; }
cat > "$root/DEBIAN/control" <<CONTROL
Package: pipup-desktop
Version: $version
Architecture: $arch
Maintainer: Red Dirt Solutions <support@reddirtsolutions.com.au>
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Depends: $libraries, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-nice
Recommends: gstreamer1.0-libav, gstreamer1.0-pulseaudio | gstreamer1.0-pipewire, speech-dispatcher, avahi-daemon, xwayland | xserver-xorg
Suggests: gnome-shell-extension-appindicator, sound-theme-freedesktop
Section: utils
Priority: optional
Homepage: https://github.com/RedDirtSolutions/PiPup-desktop
Description: Home Assistant popups on your PC
 Live cameras, alerts, buttons and web pages from Home Assistant, floating
 above whatever you are doing. It needs Home Assistant and its PiPup
 integration.
CONTROL
(cd "$root" && find usr etc -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
find "$root" -type d -exec chmod 755 {} +
dpkg-deb --root-owner-group --build "$root" "$out/pipup-desktop_${version}_$arch.deb" >/dev/null
echo "$out/pipup-desktop_${version}_$arch.deb"
