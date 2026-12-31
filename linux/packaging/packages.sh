#!/bin/sh
# Builds the app and all its packages for the system and processor this runs on. release.sh runs it in a container.
# Usage: packages.sh <folder for the packages>
set -e
cd "$(dirname "$0")/.."
out=$(mkdir -p "$1" && realpath "$1")
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=$(./build.sh release)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
python3 packaging/licences.py > "$work/licences.txt"

# the small program in front of an AppImage that opens it
release=20251108
case $(uname -m) in
    x86_64) sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
    aarch64) sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
    *) echo "there is no AppImage runtime for $(uname -m)" >&2; exit 1 ;;
esac
runtime=build/runtime-$(uname -m)-$release
if ! echo "$sum  $runtime" | sha256sum --check --status 2>/dev/null; then
    mkdir -p build
    curl -fsSL -o "$runtime" "https://github.com/AppImage/type2-runtime/releases/download/$release/runtime-$(uname -m)"
    echo "$sum  $runtime" | sha256sum --check --quiet
fi

packaging/deb.sh "$app" "$version" "$work/licences.txt" "$out"
packaging/rpm.sh "$app" "$version" "$work/licences.txt" "$out"
packaging/appimage.sh "$app" "$version" "$work/licences.txt" "$out" "$runtime"
