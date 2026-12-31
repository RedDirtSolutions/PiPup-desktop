#!/bin/sh
# Contract tests: the real PiPup integration in a throwaway Home Assistant, against a Debug build.
# Usage: ./run.sh [path/to/custom_components/pipup]
# On Windows, run it in WSL with networkingMode=mirrored in .wslconfig.
set -e
cd "$(dirname "$0")"
venv=.venv
# WSL is slow on the Windows disk
[ "$(uname)" = Darwin ] || venv=${XDG_CACHE_HOME:-$HOME/.cache}/pipup-desktop-tests
[ -d "$venv" ] || { uv venv -q --python 3.14 "$venv"; uv pip install -q --python "$venv/bin/python" -r requirements.txt; }
[ -z "$1" ] || export PIPUP_INTEGRATION="$1"
[ -d "${PIPUP_INTEGRATION:-../reference/ha-pipup}" ] || {
    echo "Get the integration first, from the top folder of this project:" >&2
    echo "  git clone --depth 1 --branch v2.2.0 https://github.com/mhoogenbosch/ha-pipup reference/ha-pipup" >&2
    exit 1
}
exec "$venv/bin/python" -m pytest ${PIPUP_TESTS:-test_contract.py test_windows.py test_media.py test_extras.py test_rtsp.py} -q --tb=short -p no:cacheprovider --show-capture=no
