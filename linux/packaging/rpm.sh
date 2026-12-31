#!/bin/sh
# Usage: rpm.sh <the built app> <version> <licences file> <folder for the package>
set -e
app=$(realpath "$1") version=$2 licences=$(realpath "$3") out=$(realpath "$4")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
"$here/stage.sh" "$app" "$work/files"
cp "$here/../../LICENSE" "$work/LICENSE"
cp "$licences" "$work/third-party.txt"
# what it is linked with, rpm finds by itself; package names are Fedora's, then openSUSE's
cat > "$work/pipup-desktop.spec" <<'SPEC'
Name: pipup-desktop
Version: %{app_version}
Release: 1
Summary: Home Assistant popups on your PC
License: MIT
URL: https://github.com/RedDirtSolutions/PiPup-desktop
Vendor: Red Dirt Solutions
Requires: (gstreamer1-plugins-base or gstreamer-plugins-base)
Requires: (gstreamer1-plugins-good or gstreamer-plugins-good)
Requires: (gstreamer1-plugins-bad-free or gstreamer-plugins-bad)
Requires: (libnice-gstreamer1 or gstreamer-libnice)
Requires: hicolor-icon-theme
Recommends: (gstreamer1-plugin-openh264 or gstreamer-plugin-openh264)
Recommends: speech-dispatcher
Recommends: avahi
Recommends: (xorg-x11-server-Xwayland or xwayland)
Suggests: gnome-shell-extension-appindicator

%description
Live cameras, alerts, buttons and web pages from Home Assistant, floating above
whatever you are doing. It needs Home Assistant and its PiPup integration.

%install
cp -a %{work}/files/. %{buildroot}/
install -Dm644 -t %{buildroot}/usr/share/licenses/pipup-desktop %{work}/LICENSE %{work}/third-party.txt

%files
%dir /usr/share/licenses/pipup-desktop
%license /usr/share/licenses/pipup-desktop/*
/usr/bin/pipup-desktop
/usr/share/applications/*.desktop
/usr/share/metainfo/*.xml
/usr/share/icons/hicolor/*/apps/*
/usr/lib/firewalld/services/pipup-desktop.xml
SPEC
rpmbuild -bb --quiet --define "_topdir $work/rpm" --define "work $work" --define "app_version $version" --define "debug_package %{nil}" \
    --define "_build_id_links none" --define "__strip /bin/true" --define "_binary_payload w19.zstdio" "$work/pipup-desktop.spec" >&2
for made in "$work"/rpm/RPMS/*/*.rpm; do
    cp "$made" "$out/"
    echo "$out/$(basename "$made")"
done
