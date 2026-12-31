<div align="center">

<img src="macos/PiPup-desktop/Assets.xcassets/AppIcon.appiconset/icon-128@2x.png" width="128" alt="">

# PiPup-desktop

**Home Assistant popups on your Mac.**
Live cameras, alerts, buttons and web pages, floating above whatever you are doing.

### [⬇ Download the latest release](https://github.com/RedDirtSolutions/PiPup-desktop/releases/latest)

macOS 15 or later · Apple silicon and Intel · signed and notarised

</div>

![A Mac desktop with camera popups, a finished washing machine and a pasta timer](docs/hero.jpg)

## What you need

- [Home Assistant](https://www.home-assistant.io)
- The [PiPup integration](https://github.com/mhoogenbosch/ha-pipup) by mhoogenbosch, installed in
  Home Assistant

PiPup-desktop works with that integration exactly as it is. Your Mac becomes one more PiPup device
beside your TVs, so the same actions work on both.

## Set up

1. [Download](https://github.com/RedDirtSolutions/PiPup-desktop/releases/latest) the disk image,
   open it, and drag **PiPup-desktop** to Applications.
2. Open it and choose a name. When macOS asks about your local network, choose **Allow**.
3. In Home Assistant, open **Settings → Devices & services**. Your Mac is under **Discovered**.
   Choose **Add**.
4. In the integration's options for your Mac, set the update source to **off**. Those updates are
   for TVs.

Not discovered? Add the PiPup integration by hand with the address in PiPup-desktop's settings,
under **Connection**.

## Your first popup

```yaml
action: pipup.show
target:
  entity_id: binary_sensor.pipup_my_mac_popup   # your Mac's popup sensor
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
- **Everywhere:** on every Space and over full-screen apps
- **Control, if you allow it:** volume, playback, display and apps

<br clear="right">

## Good to know

- Popups can't appear on the lock screen, and a sleeping Mac can't be reached.
- The PiPup protocol has no password. PiPup-desktop only accepts requests from your Home Assistant,
  but use it on a network you trust.
- It doesn't update itself yet. Watch this repository's releases to hear about new versions.
- A Windows app is planned.

## Building it yourself

You need Xcode 26 or later. A certificate is only needed to share what you build.

```sh
cd macos
./build.sh              # the first run also builds the RTSP reader
(cd PiPupDesktopKit && swift test)
contract-tests/run.sh   # against the real integration; needs uv and ffmpeg
```

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/RedDirtSolutions/PiPup-desktop/issues).
Before your first pull request is merged you sign a short agreement, by leaving a comment. See
[CONTRIBUTING](CONTRIBUTING.md).

Found a security problem? Please write to support@reddirtsolutions.com.au instead of opening an issue.

## Licence

[MIT](LICENSE) © 2026 Red Dirt Solutions

RTSP cameras are read with [FFmpeg](https://ffmpeg.org) 9.1, used unmodified under the LGPL 2.1. It
ships as a separate library, `RTSPReader.framework`, with its licence inside. You can replace it with
one built from [macos/rtsp](macos/rtsp), which downloads the exact source.

PiPup-desktop is an independent project. It contains no PiPup code and is not affiliated with PiPup,
its integration or Home Assistant.
