<div align="center">

# (Alt)TabHere

**Alt+Tab for multiple monitors: only the windows on the monitor under your mouse cursor.**

![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square)
![Rust](https://img.shields.io/badge/Rust-native-B7410E?style=flat-square)
[![MIT](https://img.shields.io/badge/license-MIT-3DA639?style=flat-square)](LICENSE)
![Vibe coded](https://img.shields.io/badge/vibe-coded-8A63D2?style=flat-square)

**English** · [Türkçe](README.tr.md)

<img src="docs/preview.svg" alt="The list opens on the monitor with the cursor and shows only its windows" width="760">

</div>

With two or more monitors, Windows 11 Alt+Tab lists the windows from every screen. Windows can
limit it to the current virtual desktop, but not to one monitor. (Alt)TabHere replaces the
Alt+Tab screen with one that lists only the windows on the monitor your cursor is on, and opens
it on that monitor. Optionally, Win+D works the same way: it shows the desktop only on the
monitor under the cursor and leaves the other screens as they are.

> [!NOTE]
> **This project is vibe coded.** The code was written with an AI assistant. It runs with
> administrator rights, so look through the code before you trust it.

> [!WARNING]
> **Not tested yet:** other resolutions and display scales, and games or other full screen
> apps. So far it has been used only on one PC with a 2560×1440 and a 1920×1080 monitor.

## Features

- **Live previews**, drawn by Windows itself
- **Follows your theme**: light or dark mode and accent color
- **Works over administrator windows** such as Task Manager
- **Light**: a native program of about 330 KB that does nothing until you press Alt+Tab
- **Private**: no network access and no data collection
- **Optional Win+D for one monitor**: shows the desktop only on the monitor under the cursor
- **English and Turkish**

## Install

1. Download `AltTabHere-Setup-<version>.exe` from the [Releases](../../releases) page.
2. Run it and accept the administrator prompt.

The installer is not signed, so Windows shows an unknown publisher warning. If SmartScreen
stops it, choose **More info**, then **Run anyway**.

Requires 64-bit Windows 11.

## Use

| Input | Action |
|---|---|
| <kbd>Alt</kbd> + <kbd>Tab</kbd> | Next window |
| <kbd>Alt</kbd> + <kbd>Shift</kbd> + <kbd>Tab</kbd> | Previous window |
| <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd> | Move the selection while Alt is held |
| Mouse | Point to select, click to switch |
| <kbd>Esc</kbd> | Cancel |
| Release <kbd>Alt</kbd> | Switch to the selected window |

A quick Alt+Tab goes to the previous window without showing the list.

If the window you are using is on another monitor, the first Alt+Tab selects the most recently
used window on the monitor under the cursor.

Click the icon in the notification area to turn the program on or off, start it with Windows,
change the language or exit.

**Win+D on one monitor** is off by default. Turn on "Win+D on this monitor only" from the icon:
Win+D then minimizes only the windows on the monitor under the cursor, and pressing it again on
that monitor brings them back. Win+M stays with Windows and still minimizes everything.

## Why administrator rights?

Windows does not let a normal program see key presses while an administrator window is in
front. Without these rights, Alt+Tab would go back to the Windows one in that case.

- The program is installed in `C:\Program Files\AltTabHere`, where normal programs cannot
  replace it.
- "Start with Windows" uses a Task Scheduler task, so there is no prompt each time you sign in.
  The option is available only when the program runs from Program Files.

## Limitations

- Ctrl+Alt+Tab, AltGr+Tab and Win+Tab stay with Windows.
- Some games with anti-cheat may not accept programs that listen to the keyboard. Turn
  (Alt)TabHere off from its icon if you have a problem.
- Screen readers may not announce the selected window.
- With many Store apps open, the list can appear late on a slow disk.
- With Sticky Keys, the list may stay open until you press Alt again.
- "Start with Windows" supports one administrator account per PC.

## Uninstall

Use **Settings > Apps > Installed apps**. This also removes the startup task and the settings
of the account that uninstalls it.

<details>
<summary><b>Build from source</b></summary>

You need [Rust](https://rustup.rs) with the MSVC toolchain, the Visual Studio C++ build tools
and, for the installer, [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
cargo test
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

The installer is written to `target\installer`. Pass `-Iscc <path>` if Inno Setup is
elsewhere. Release builds ask for administrator rights; debug builds do not.

To add a language, copy `locales/en.txt`, translate it and add it to `LOCALES` in `src/i18n.rs`.

</details>

## License

[MIT](LICENSE)
