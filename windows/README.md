# Sloppy Balloon for Windows

A WinUI 3 app (C#, .NET 10, the Windows App SDK) on the shared Rust core, which it uses through
C# bindings made by [uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs).
It runs on Windows 10 (1809) and later, on x64 and ARM64.

It has what the Linux app has: IRC, The Lounge and Matrix (with encryption, verification and
the recovery key, signing in with a password or in the browser); the comic and the text view;
the member list with its menu; mentions, notifications and unread counts; pictures, link
previews and sending files; finding channels and rooms; settings; and the same keyboard
shortcuts. Passwords and Matrix sessions are kept in Windows' Credential Manager, never in the
settings file (`%APPDATA%\SloppyBalloon\settings.json`).

## Installing it

Each [release](https://github.com/sebastius/SloppyBalloon/releases/latest) has the installer:
`SloppyBalloon-…-x64-setup.exe` for most PCs, `…-arm64-setup.exe` for ARM. It installs for you
alone (no administrator needed), with a Start menu entry; a newer version installs over the old
one, and it is removed in Windows' settings like any app.

## Trying the newest

Every change on `main` builds the app on GitHub
([the Windows workflow](https://github.com/sebastius/SloppyBalloon/actions/workflows/windows.yml)):
open the latest run and download, for your computer, `SloppyBalloon-windows-x64` (most PCs) or
`SloppyBalloon-windows-arm64`. Each has an installer (`…-setup.exe`, for you alone, no
administrator needed) and a zip that runs from its folder.

The builds are not signed yet, so Windows SmartScreen warns before the first start: *More info*,
then *Run anyway*.

## Building it yourself

Needs Rust (<https://rustup.rs>), the Visual Studio build tools (C++ and the Windows SDK), the
.NET 10 SDK and uniffi-bindgen-cs:

```powershell
cargo install uniffi-bindgen-cs --git https://github.com/NordSecurity/uniffi-bindgen-cs --tag v0.12.1+v0.32.2
tools\build-windows.ps1 -Debug          # the core and its bindings, into windows\build
cd windows\SloppyBalloon
dotnet build -p:Platform=x64
.\bin\x64\Debug\net10.0-windows10.0.19041.0\SloppyBalloon.exe
```

The installer is made with Inno Setup 6 from `installer/SloppyBalloon.iss` (see the workflow).

## Layout

```
SloppyBalloon/
  App.xaml.cs           start, notifications, the error log
  MainWindow.xaml(.cs)  channel list, text and comic, members, input line, menus, shortcuts
  SettingsWindow.cs     settings
  NetworkDialog.cs      adding, changing and removing networks
  JoinDialog.cs         the channel list and Matrix room directory
  MatrixDialogs.cs      recovery key and verification
  Model/                the app's model on the core: networks, buffers, lines, comics,
                        previews, uploads, notifications, the Credential Manager
installer/              the Inno Setup script
```
