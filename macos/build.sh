#!/bin/sh
# Builds and signs PiPup-desktop.app. Usage: ./build.sh [Debug|Release]
# Signs with your Developer ID Application certificate, picked by fingerprint because a
# keychain may hold two with the same name. Without one the app is signed for this Mac only.
set -e
cd "$(dirname "$0")"
config=${1:-Debug}
[ -d PiPupDesktopKit/Frameworks/RTSPReader.xcframework ] || rtsp/build.sh
certificate=$(security find-identity -v -p codesigning | grep -m1 'Developer ID Application' || true)
if [ -n "$certificate" ]; then
    identity=$(echo "$certificate" | awk '{print $2}')
    team=$(echo "$certificate" | sed -E 's/.*\(([A-Z0-9]+)\)"$/\1/')
else
    echo "No Developer ID Application certificate: this build only runs on this Mac" >&2
    identity=-
    team=
fi
if [ "$config" = Release ]; then
    # for Apple silicon and Intel
    set -- -destination "generic/platform=macOS"
    # what notarising asks for: a secure timestamp and no debugging entitlement
    [ "$identity" = - ] || set -- "$@" OTHER_CODE_SIGN_FLAGS=--timestamp CODE_SIGN_INJECT_BASE_ENTITLEMENTS=NO
else
    set -- -destination "platform=macOS,arch=$(uname -m)"
fi
xcodebuild -project PiPup-desktop.xcodeproj -scheme PiPup-desktop -configuration "$config" -derivedDataPath build -quiet \
    CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="$identity" DEVELOPMENT_TEAM="$team" "$@" build
echo "build/Build/Products/$config/PiPup-desktop.app"
