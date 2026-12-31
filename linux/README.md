# PiPup-desktop for Linux

A native Linux app that speaks the same protocol as the Mac and Windows apps: Rust, GTK 4 and libadwaita, with
GStreamer for video and WebKitGTK for web pages.

| Folder | What is in it |
| --- | --- |
| `core` | The protocol, the popup list and the layout. No GTK, so it is quick to test |
| `app` | The app: popups, media, tray icon, settings and setup |
| `data` | The desktop file, icons, AppStream and firewall descriptions |
| `packaging` | Builds the `.deb`, the `.rpm` and the AppImage |

## Building

You need Rust 1.92 or later. On Debian 13, Ubuntu 26.04 or later:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev libgtk4-layer-shell-dev libwebkitgtk-6.0-dev libpulse-dev \
  libgstreamer-plugins-base1.0-dev libgstreamer-plugins-bad1.0-dev \
  gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-gl gstreamer1.0-nice gstreamer1.0-libav
./build.sh                     # prints where the app is
cargo test --workspace
../contract-tests/run.sh       # against the real integration
./release.sh                   # all packages, in dist; needs podman or docker
```

The contract tests also need `uv ffmpeg sway xwayland pipewire pipewire-pulse wireplumber avahi-daemon`. They run in a
desktop of their own without a screen, three times: with layer-shell, with XWayland and in a plain X11 session. They
never touch the desktop you are using.

## How popups get on top

Wayland does not let an ordinary app float over others. There are two ways round that, and the app picks one when it
starts:

| Desktop | Way |
| --- | --- |
| KDE Plasma, COSMIC, Sway, Hyprland, labwc | layer-shell, made for panels and notifications |
| GNOME, Luna and others | an X11 window that looks after itself, through XWayland |
| Any X11 session | the same X11 window |

Without either, popups are ordinary windows, and settings says so. GNOME hides popups while its overview is open.

## Good to know

- Port 7979 has to be reachable from Home Assistant. If a firewall is on, open it for your home network only:
  `sudo ufw allow from 192.168.0.0/16 to any app PiPup-desktop`, or in firewalld the service `pipup-desktop`. The
  AppImage does not bring these names, so there it is port 7979, TCP.
- Being found in Home Assistant goes through Avahi. Without Avahi the app answers by itself.
- Settings are in `~/.config/pipup-desktop`. Uninstalling leaves them.
- `pipup-desktop --quit` closes the running copy, `--dismiss` closes its popups and `--background` starts it without a
  window.
- The AppImage carries its own GTK, GStreamer and WebKit. Web pages in it also need `bubblewrap` and `xdg-dbus-proxy`
  from your system, which most desktops have.
