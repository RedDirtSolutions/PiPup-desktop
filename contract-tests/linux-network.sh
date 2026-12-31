#!/bin/sh
# Runs a command on a network of its own, so that a PC announced by a test is not seen by a real Home Assistant.
# Usage: ./linux-network.sh own|avahi <command> [argument...]     inside linux-desktop.sh
# With "avahi" there is a private Avahi as well; with "own" the app has to announce itself.
set -e
if [ -z "$PIPUP_PRIVATE_NETWORK" ]; then
    PIPUP_PRIVATE_NETWORK=$(mktemp -d "${PIPUP_PRIVATE_DESKTOP:?run this inside linux-desktop.sh}/network.XXXXXX")
    export PIPUP_PRIVATE_NETWORK
    exec unshare --map-current-user --keep-caps --net -- "$0" "$@"
fi
way=$1; shift
ip link set lo up
ip link add pipup0 type dummy
ip address add 192.0.2.10/24 dev pipup0
ip link set pipup0 up multicast on
ip route add default via 192.0.2.1
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$PIPUP_PRIVATE_NETWORK/bus"
if [ "$way" = avahi ]; then
    # Avahi wants to be root, so it gets to believe that, and the bus asks nobody who they are
    cat > "$PIPUP_PRIVATE_NETWORK/bus.conf" <<BUS
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>system</type><listen>$DBUS_SYSTEM_BUS_ADDRESS</listen><auth>ANONYMOUS</auth><allow_anonymous/>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
BUS
    printf '[server]\nhost-name=pipup-test\nuse-ipv6=no\nallow-interfaces=pipup0\n[rlimits]\n' > "$PIPUP_PRIVATE_NETWORK/avahi.conf"
    dbus-daemon --config-file="$PIPUP_PRIVATE_NETWORK/bus.conf" --nofork & started=$!
    until [ -S "$PIPUP_PRIVATE_NETWORK/bus" ]; do sleep 0.05; done
    echo 'avahi:x:0:0::/:/bin/false' > "$PIPUP_PRIVATE_NETWORK/passwd"
    echo 'avahi:x:0:' > "$PIPUP_PRIVATE_NETWORK/group"
    PATH="$PATH:/usr/sbin" unshare --map-root-user --mount -- sh -c 'mount -t tmpfs tmpfs /run/avahi-daemon
        mount --bind "$0/passwd" /etc/passwd && mount --bind "$0/group" /etc/group
        exec avahi-daemon --no-drop-root --no-chroot --no-rlimits --file="$0/avahi.conf"' \
        "$PIPUP_PRIVATE_NETWORK" > "$PIPUP_PRIVATE_NETWORK/avahi.log" 2>&1 & started="$started $!"
    trap 'kill $started 2>/dev/null; wait 2>/dev/null' EXIT
    sleep 1
fi
"$@"
