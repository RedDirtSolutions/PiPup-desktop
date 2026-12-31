# PiPup-desktop for Windows

A native Windows 11 app that speaks the same protocol as the Mac app: C#, .NET 10 and WinUI 3.

| Folder | What is in it |
| --- | --- |
| `Core` | The protocol, the popup list and the layout. No Windows interface, so it is quick to test |
| `App` | The app: popups, media, tray icon, settings and setup |
| `Rtsp` | Builds `RTSPReader.dll` from the source the Mac app uses, with a small FFmpeg inside |
| `Installer` | The Inno Setup script |

## Building

You need Windows 11, the .NET 10 SDK or later, and WSL for the RTSP reader and the contract tests.

```powershell
wsl sh Rtsp/build.sh                      # once
dotnet build App/App.csproj
dotnet test Core.Tests
wsl ../contract-tests/run.sh              # against the real integration; needs uv, ffmpeg and mirrored networking
./release.ps1                             # both installers, in dist
```

Leave the mouse alone while the contract tests run: they touch the popups on the real screen.

## Good to know

- The installer adds a firewall rule for private and domain networks, which is why it asks for an
  administrator. Uninstalling removes it.
- Settings are in `%LOCALAPPDATA%\PiPup-desktop`. Uninstalling leaves them.
- `PiPup-desktop.exe --quit` closes the running copy.
- Popup windows are hidden and used again, never closed. WinUI crashes when a see-through window closes.
