#!/bin/sh
# Runs a command in a desktop of its own: a compositor without a screen, a private D-Bus, and sound that goes nowhere.
# The tests click, drag, change the volume and turn the display off, and none of that may reach the person at this PC.
# Usage: ./linux-desktop.sh <command> [argument...]
# PIPUP_TEST_SESSION picks how popups get on screen: wayland (default), xwayland, or x11 for a session without Wayland.
# PIPUP_TEST_PANEL=top or bottom adds a panel there.
# PIPUP_TEST_SIZE and PIPUP_TEST_SCALE set the display, 1920x1080 at 1 unless told otherwise.
set -e
for need in sway Xwayland dbus-run-session pipewire wireplumber pipewire-pulse; do
    command -v $need >/dev/null || { echo "$need is needed for a private desktop" >&2; exit 1; }
done
if [ -z "$PIPUP_PRIVATE_DESKTOP" ]; then
    home=$(mktemp -d "${TMPDIR:-/tmp}/pipup-desktop.XXXXXX")
    mkdir -m 700 "$home/run"
    mkdir "$home/config" "$home/cache" "$home/data" "$home/state"
    # a bus that starts nothing by itself: no portals, no file systems mounted in the folder that is deleted below
    cat > "$home/bus.conf" <<BUS
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:dir=$home/run</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
BUS
    # compiling them anew would make the first popup of every run late
    export MESA_SHADER_CACHE_DIR="${MESA_SHADER_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/pipup-desktop-shaders}"
    status=0
    env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK -u XAUTHORITY -u DBUS_SESSION_BUS_ADDRESS -u PULSE_SERVER -u PIPEWIRE_REMOTE \
        PIPUP_PRIVATE_DESKTOP="$home" XDG_RUNTIME_DIR="$home/run" XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" \
        XDG_DATA_HOME="$home/data" XDG_STATE_HOME="$home/state" XDG_CURRENT_DESKTOP=sway XDG_SESSION_TYPE=wayland \
        GSETTINGS_BACKEND=memory GTK_A11Y=none GTK_USE_PORTAL=0 dbus-run-session --config-file="$home/bus.conf" -- "$0" "$@" || status=$?
    rm -rf "$home"
    exit $status
fi

cat > "$PIPUP_PRIVATE_DESKTOP/sway" <<CONFIG
output HEADLESS-1 mode ${PIPUP_TEST_SIZE:-1920x1080} scale ${PIPUP_TEST_SCALE:-1}
output * bg #30506a solid_color
default_border none
xwayland force
${PIPUP_TEST_PANEL:+bar position $PIPUP_TEST_PANEL}
exec printf '%s\n%s\n' "\$WAYLAND_DISPLAY" "\$DISPLAY" > "$PIPUP_PRIVATE_DESKTOP/ready.new" && mv "$PIPUP_PRIVATE_DESKTOP/ready.new" "$PIPUP_PRIVATE_DESKTOP/ready"
CONFIG
WLR_BACKENDS=headless WLR_RENDERER=${WLR_RENDERER:-pixman} WLR_LIBINPUT_NO_DEVICES=1 \
    sway -c "$PIPUP_PRIVATE_DESKTOP/sway" > "$PIPUP_PRIVATE_DESKTOP/sway.log" 2>&1 &
started=$!
pipewire > "$PIPUP_PRIVATE_DESKTOP/pipewire.log" 2>&1 & started="$started $!"
sleep 0.3
wireplumber > "$PIPUP_PRIVATE_DESKTOP/wireplumber.log" 2>&1 & started="$started $!"
pipewire-pulse > "$PIPUP_PRIVATE_DESKTOP/pulse.log" 2>&1 & started="$started $!"
trap 'kill $started 2>/dev/null; wait 2>/dev/null' EXIT

tries=0
until [ -f "$PIPUP_PRIVATE_DESKTOP/ready" ]; do
    tries=$((tries + 1))
    [ $tries -lt 100 ] || { echo "the private desktop did not start" >&2; tail -5 "$PIPUP_PRIVATE_DESKTOP/sway.log" >&2; exit 1; }
    sleep 0.1
done
WAYLAND_DISPLAY=$(sed -n 1p "$PIPUP_PRIVATE_DESKTOP/ready")
DISPLAY=$(sed -n 2p "$PIPUP_PRIVATE_DESKTOP/ready")
SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
export WAYLAND_DISPLAY DISPLAY SWAYSOCK
case $PIPUP_TEST_SESSION in
    xwayland) export GDK_BACKEND=x11 ;;
    x11) export GDK_BACKEND=x11; unset WAYLAND_DISPLAY ;;
esac
if command -v pactl >/dev/null; then
    pactl load-module module-null-sink sink_name=pipup_test >/dev/null 2>&1 || true
    pactl set-default-sink pipup_test 2>/dev/null || true
fi
"$@"
