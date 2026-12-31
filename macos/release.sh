#!/bin/sh
# Builds PiPup-desktop.app for release, puts it in a disk image and has Apple notarise it.
# Needs a Developer ID Application certificate, and a credential stored once with
#   xcrun notarytool store-credentials PiPup --team-id <your team>
# (NOTARY_PROFILE=<name> uses one stored under another name.)
# Without one the disk image is still built, but other Macs will warn about it.
set -e
cd "$(dirname "$0")"
profile=${NOTARY_PROFILE:-PiPup}
identity=$(security find-identity -v -p codesigning | awk '/Developer ID Application/ {print $2; exit}')
[ -n "$identity" ] || { echo "A release needs a Developer ID Application certificate" >&2; exit 1; }
./build.sh Release >/dev/null
app=build/Build/Products/Release/PiPup-desktop.app
codesign --verify --deep --strict "$app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
mkdir -p dist
dmg="dist/PiPup-desktop-$version.dmg"

can_notarise=no
xcrun notarytool history --keychain-profile "$profile" >/dev/null 2>&1 && can_notarise=yes
notarise() {
    xcrun notarytool submit "$1" --keychain-profile "$profile" --wait | tee dist/notary.log
    grep -q '^ *status: Accepted' dist/notary.log || {
        echo "Apple did not accept $1. Details: xcrun notarytool log <id> --keychain-profile $profile" >&2
        exit 1
    }
}

if [ $can_notarise = yes ]; then
    # the app gets its own ticket, so it opens offline once it is out of the disk image
    ditto -c -k --keepParent "$app" dist/PiPup-desktop.zip
    notarise dist/PiPup-desktop.zip
    rm dist/PiPup-desktop.zip
    xcrun stapler staple -q "$app"
fi

staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
ditto "$app" "$staging/PiPup-desktop.app"
ln -s /Applications "$staging/Applications"
cp ../LICENSE "$staging/LICENSE.txt"
hdiutil create -quiet -ov -volname PiPup-desktop -srcfolder "$staging" -format ULFO "$dmg"
codesign --force --timestamp --sign "$identity" "$dmg"

if [ $can_notarise = yes ]; then
    notarise "$dmg"
    xcrun stapler staple -q "$dmg"
    spctl --assess --type open --context context:primary-signature "$dmg"
    echo "$dmg: signed and notarised"
else
    echo "$dmg: signed, NOT notarised (no credential stored under the name $profile)"
fi
