# Contributing

Thank you for helping. Bug reports and ideas need nothing more than an
[issue](https://github.com/RedDirtSolutions/PiPup-desktop/issues/new/choose).

## Pull requests

1. For anything larger than a small fix, open an issue first so we can agree on it.
2. Keep one change per pull request.
3. Run the tests for the app you changed, and say how you tested it.

By contributing, you agree that your work is your own, or that you have the right to share it, and that it is under the
project's [MIT licence](LICENSE).

## Building and testing

| App | What you need | How |
| --- | --- | --- |
| macOS | Xcode 26 or later | Below |
| Windows | Windows 11, .NET 10 SDK and WSL | [windows/README.md](windows/README.md#building) |
| Linux | Rust 1.92 or later | [linux/README.md](linux/README.md#building) |

For the Mac app:

```sh
cd macos
./build.sh                          # the first run also builds the RTSP reader
(cd PiPupDesktopKit && swift test)
```

You only need a signing certificate to share what you build.

The contract tests run an app against the real PiPup integration in a throwaway Home Assistant. They need `uv` and
`ffmpeg`, and a copy of the integration:

```sh
git clone --depth 1 --branch v2.2.0 https://github.com/mhoogenbosch/ha-pipup reference/ha-pipup
contract-tests/run.sh
```
