#!/bin/sh
# Builds the app and prints where it is.
# Usage: ./build.sh [debug|release]
set -e
cd "$(dirname "$0")"
case ${1:-debug} in
    debug) cargo build --locked -p pipup-desktop --bins --examples >&2 ;;
    release) cargo build --locked -p pipup-desktop --release >&2 ;;
    *) echo "Usage: ./build.sh [debug|release]" >&2; exit 1 ;;
esac
echo "${CARGO_TARGET_DIR:-$PWD/target}/${1:-debug}/pipup-desktop"
