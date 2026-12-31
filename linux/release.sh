#!/bin/sh
# Builds the .deb, .rpm and AppImage for a GitHub release, with a file of checksums, in a Debian 13 container.
# Needs podman or docker. For the other processor it also needs qemu-user-static, and a good deal of patience.
#   ./release.sh           both
#   ./release.sh x86_64    only that one
#   ./release.sh aarch64
set -e
cd "$(dirname "$0")"
tool=$(command -v podman || command -v docker) || { echo "podman or docker is needed" >&2; exit 1; }
case $tool in
    *podman) me="--userns=keep-id" ;;
    *) me="--user=$(id -u):$(id -g)" ;;
esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ $# -gt 0 ] || set -- x86_64 aarch64
mkdir -p build dist
for arch; do
    case $arch in
        x86_64) platform=linux/amd64 ;;
        aarch64) platform=linux/arm64 ;;
        *) echo "Usage: ./release.sh [x86_64] [aarch64]" >&2; exit 1 ;;
    esac
    "$tool" build --platform $platform -t "pipup-desktop-build:$arch" - < packaging/Containerfile
    "$tool" run --rm --platform $platform "$me" --security-opt label=disable -v "$(cd .. && pwd):/src" \
        -e CARGO_TARGET_DIR="/src/linux/build/$arch" "pipup-desktop-build:$arch" /src/linux/packaging/packages.sh /src/linux/dist
done
cd dist
sha256sum -- *"$version"*.deb *"$version"*.rpm *"$version"*.AppImage > "PiPup-desktop-$version-linux-SHA256SUMS.txt"
ls -lh -- *"$version"*
