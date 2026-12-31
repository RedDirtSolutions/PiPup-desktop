#!/bin/sh
# Lays out the installed files. Usage: stage.sh <the built app> <folder>
set -e
app=$1 to=$2 id=au.com.reddirtsolutions.pipupdesktop
cd "$(dirname "$0")/.."
install -Dm755 "$app" "$to/usr/bin/pipup-desktop"
install -Dm644 -t "$to/usr/share/applications" data/$id.desktop
install -Dm644 -t "$to/usr/share/metainfo" data/$id.metainfo.xml
install -Dm644 data/icons/$id.svg "$to/usr/share/icons/hicolor/scalable/apps/$id.svg"
for size in 16 22 24 32 48 64 128 256 512; do
    install -Dm644 data/icons/png/$id-$size.png "$to/usr/share/icons/hicolor/${size}x$size/apps/$id.png"
done
install -Dm644 data/firewalld.xml "$to/usr/lib/firewalld/services/pipup-desktop.xml"
