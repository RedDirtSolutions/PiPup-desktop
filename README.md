<div align="center">

<img src="macos/PiPup-desktop/Assets.xcassets/AppIcon.appiconset/icon-128@2x.png" width="128" alt="">

# PiPup-desktop

**Home Assistant popups on your Mac, Windows or Linux PC.**
Live cameras, alerts, buttons and web pages, floating above whatever you are doing.

### [⬇ Download for Mac, Windows or Linux](https://github.com/RedDirtSolutions/PiPup-desktop/releases)

macOS 15 or later · Apple silicon and Intel · signed and notarised<br>
Windows 11 · x64 and ARM64<br>
Linux: Ubuntu 26.04, Debian 13, Fedora or newer · x86_64 and ARM64

</div>

![A Mac desktop with camera popups, a finished washing machine and a pasta timer](docs/hero.jpg)

## What you need

- [Home Assistant](https://www.home-assistant.io)
- The [PiPup integration](https://github.com/mhoogenbosch/ha-pipup) by mhoogenbosch, installed in
  Home Assistant

PiPup-desktop works with that integration exactly as it is. Your computer becomes one more PiPup device
beside your TVs, so the same actions work on both.

## Set up

1. [Download](https://github.com/RedDirtSolutions/PiPup-desktop/releases) and install it.
   - **Mac:** open the disk image and drag **PiPup-desktop** to Applications.
   - **Windows:** run the installer, `x64` for most PCs and `arm64` for those with a Snapdragon
     processor. It is not signed yet, so Windows may say it protected your PC: choose **More info**,
     then **Run anyway**.
   - **Linux:** install the `.deb` (Debian, Ubuntu) or `.rpm` (Fedora), or make the AppImage executable and open it.
     The `.rpm` is not signed yet, so install it with `sudo dnf install ./pipup-desktop-*.rpm`; plain `rpm -i` may refuse it.
     If a firewall is on, [open port 7979](linux/README.md#good-to-know) for your home network.
2. Open it and choose a name. When macOS asks about your local network, choose **Allow**.
3. In Home Assistant, open **Settings → Devices & services**. Your computer is under
   **Discovered**. Choose **Add**.
4. In the integration's options for your computer, set the update source to **off**. Those updates
   are for TVs.

Not discovered? Add the PiPup integration by hand with the address in PiPup-desktop's settings,
under **Connection**.

## Your first popup

```yaml
action: pipup.show
target:
  entity_id: binary_sensor.pipup_my_mac_popup   # your computer's popup sensor
data:
  title: Someone is at the front door
  whep_url: http://frigate.local:1984/api/webrtc?src=front_door
  media_width: 640
  duration: 30
  buttons:
    - id: unlock
      label: Unlock
```

The [integration's documentation](https://github.com/mhoogenbosch/ha-pipup#readme) lists everything
you can send.

## What it does

<img src="docs/stack.jpg" width="560" align="right" alt="Three stacked alerts with buttons">

- **Live video:** WebRTC, RTSP, HLS, MJPEG, MP4 and a camera wall
- **Alerts:** buttons, pictures, icons, sounds, speech, clocks and countdowns
- **Yours to arrange:** drag a popup and it opens there next time
- **Never in the way:** popups don't take the keyboard, and can close with Escape
- **Everywhere:** on every Space or virtual desktop, and over full-screen apps
- **Control, if you allow it:** volume, playback, display and apps

<br clear="right">

## Good to know

- Popups can't appear on the lock screen, and a sleeping computer can't be reached.
- On Windows the network has to be set to **Private**; the installer opens the firewall for that only.
- The PiPup protocol has no password. PiPup-desktop only accepts requests from your Home Assistant,
  but use it on a network you trust.
- On Linux some things depend on your desktop. Under Wayland, Escape can't close popups, but you can give
  `pipup-desktop --dismiss` a keyboard shortcut. GNOME shows the tray icon only with the AppIndicator extension; the same menu
  is in the settings window. Some desktops don't let apps turn the display off. Fedora leaves out the H.265 video decoder,
  and a popup then says so.
- It doesn't update itself yet. Watch this repository's releases to hear about new versions.

## Building it yourself

For the Mac app you need Xcode 26 or later. A certificate is only needed to share what you build.

```sh
cd macos
./build.sh              # the first run also builds the RTSP reader
(cd PiPupDesktopKit && swift test)
../contract-tests/run.sh   # against the real integration; needs uv and ffmpeg
```

The [Windows app](windows/README.md) is built with .NET, the [Linux app](linux/README.md) with Rust.

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/RedDirtSolutions/PiPup-desktop/issues).
Before your first pull request is merged you sign a short agreement, by leaving a comment. See
[CONTRIBUTING](CONTRIBUTING.md).

Found a security problem? Please write to support@reddirtsolutions.com.au instead of opening an issue.

## Licence

[MIT](LICENSE) © 2026 Red Dirt Solutions

RTSP cameras are read with [FFmpeg](https://ffmpeg.org) 9.1, used unmodified under the LGPL 2.1. It
ships as a separate library, `RTSPReader.framework` or `RTSPReader.dll`, with its licence beside it.
You can replace it with one built from [macos/rtsp](macos/rtsp) or [windows/Rtsp](windows/Rtsp), which
download the exact source.

The Linux packages use the libraries of your system. The AppImage carries unmodified ones from Debian, some of them under
the GPL: FAAD2, LZO and JBIG-KIT. PiPup-desktop's own code stays MIT, but the AppImage as a whole is passed on under the
GPL 3. The licences and the addresses of the source are inside it, in `usr/share/doc/pipup-desktop`, and the source of
those three is also beside it on the releases page.

PiPup-desktop is an independent project. It contains no PiPup code and is not affiliated with PiPup,
its integration or Home Assistant.
