<div align="center">

<img src="macos/PiPup-desktop/Assets.xcassets/AppIcon.appiconset/icon-128@2x.png" width="112" alt="">

# PiPup-desktop

**Home Assistant popups on your Mac, Windows or Linux PC.**<br>
Live cameras, alerts, buttons and web pages, floating above whatever you are doing.

[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
[![macOS 15+](https://img.shields.io/badge/macOS-15%2B-555)](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/v0.1.0)
[![Windows 11](https://img.shields.io/badge/Windows-11-555)](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/windows-v0.1.0)
[![Linux x86_64](https://img.shields.io/badge/Linux-x86__64-555)](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/linux-v0.1.0)

[Download](#download) · [Set up](#set-up) · [Your first popup](#your-first-popup) · [Contributing](#contributing)

</div>

![A desktop with camera popups, a finished washing machine and a pasta timer](docs/hero.jpg)

## Features

- **Live video:** WebRTC, RTSP, HLS, MJPEG, MP4 and a camera wall
- **Alerts:** buttons, pictures, icons, sounds, speech, clocks and countdowns
- **Yours to arrange:** drag a popup and it opens there next time
- **Never in the way:** popups don't take the keyboard, and can close with Escape
- **Everywhere:** on every Space or virtual desktop, and over full-screen apps
- **Control, if you allow it:** volume, playback, display and apps

It works with the [PiPup integration](https://github.com/mhoogenbosch/ha-pipup) by mhoogenbosch exactly as it is. Your
computer becomes one more PiPup device beside your TVs, so the same actions work on both.

## Download

| System | Get | Install |
| --- | --- | --- |
| **macOS 15** or later, Apple silicon and Intel | [Disk image](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/v0.1.0) | Drag PiPup-desktop to Applications |
| **Windows 11**, x64 and ARM64 | [Installer](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/windows-v0.1.0) | Not signed yet: choose **More info**, then **Run anyway** |
| **Debian 13, Ubuntu 26.04** or later, x86_64 | [`.deb`](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/linux-v0.1.0) | `sudo apt install ./pipup-desktop_*.deb` |
| **Fedora 45** or later, x86_64 | [`.rpm`](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/linux-v0.1.0) | `sudo dnf install ./pipup-desktop-*.rpm` |
| **Other Linux**, x86_64 | [AppImage](https://github.com/RedDirtSolutions/PiPup-desktop/releases/tag/linux-v0.1.0) | Make it executable and open it |

## Set up

You need [Home Assistant](https://www.home-assistant.io) with the
[PiPup integration](https://github.com/mhoogenbosch/ha-pipup#readme) installed.

1. Open PiPup-desktop and choose a name. When macOS asks about your local network, choose **Allow**. If a firewall is on
   under Linux, [open port 7979](linux/README.md#good-to-know) for your home network.
2. In Home Assistant, open **Settings → Devices & services**. Your computer is under **Discovered**. Choose **Add**.
3. In the integration's options for your computer, set the update source to **off**. Those updates are for TVs.

Not discovered? Add the PiPup integration by hand, with the address in PiPup-desktop's settings under **Connection**.

## Your first popup

<img src="docs/stack.jpg" width="380" align="right" alt="Three stacked alerts with buttons">

```yaml
action: pipup.show
target:
  # your computer's popup sensor
  entity_id: binary_sensor.pipup_my_mac_popup
data:
  title: Someone is at the front door
  whep_url: http://frigate.local:1984/api/webrtc?src=front_door
  media_width: 640
  duration: 30
  buttons:
    - id: unlock
      label: Unlock
```

The [integration's documentation](https://github.com/mhoogenbosch/ha-pipup#readme) lists everything you can send.

<br clear="right">

## Good to know

- Use it on a network you trust. The PiPup protocol has no password, so PiPup-desktop only accepts requests from your Home
  Assistant.
- Popups can't appear on the lock screen, and a sleeping computer can't be reached.
- It doesn't update itself yet. Watch this repository's releases to hear about new versions.
- **Windows:** the network has to be set to **Private**. The installer opens the firewall for that only.
- **Linux:** under Wayland, Escape can't close popups. Give `pipup-desktop --dismiss` a keyboard shortcut instead. GNOME
  shows the tray icon only with the AppIndicator extension. There is [more about Linux here](linux/README.md#good-to-know).

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING](CONTRIBUTING.md) says how to build and test each app.

| App | Made with |
| --- | --- |
| [macOS](macos) | Swift |
| [Windows](windows/README.md) | C#, .NET 10 and WinUI 3 |
| [Linux](linux/README.md) | Rust, GTK 4 and libadwaita |

Found a security problem? Please [report it privately](SECURITY.md).

## Licence

[MIT](LICENSE) © 2026 Red Dirt Solutions

<details>
<summary>Libraries that come with the downloads</summary>

<br>

**FFmpeg.** RTSP cameras are read with [FFmpeg](https://ffmpeg.org) 9.1 on the Mac and Windows, used unmodified under the
LGPL 2.1. It ships as a separate library, `RTSPReader.framework` or `RTSPReader.dll`, with its licence beside it. You can
replace it with one built from [macos/rtsp](macos/rtsp) or [windows/Rtsp](windows/Rtsp), which download the exact source.

**AppImage.** The `.deb` and `.rpm` use the libraries of your system. The AppImage carries unmodified ones from Debian,
some of them under the GPL: FAAD2, LZO and JBIG-KIT. PiPup-desktop's own code stays MIT, but the AppImage as a whole is
passed on under the GPL 3. The licences and the addresses of the source are inside it, in `usr/share/doc/pipup-desktop`,
and the source of those three is also beside it on the releases page.

</details>

PiPup-desktop is an independent project. It contains no PiPup code and is not affiliated with PiPup, its integration or
Home Assistant.
