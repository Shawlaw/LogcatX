<p align="center">
  <img src="icons/icon_128.png" width="128">
</p>

<h1 align="center">LogcatX</h1>

A small desktop GUI tool for collecting `adb logcat` logs from multiple Android devices in parallel.

- [English Changelog](./CHANGELOG.en.md)
- [中文 README](./README.md)
- [中文更新日志](./CHANGELOG.md)
- [Update signing & release guide](./docs/update-signing.md) (中文)
- [Recording, text input, and clipboard](./docs/recording-and-clipboard.md) (中文)
- [MIT License](./LICENSE)

## Release target

- platform: **Windows**
- distribution: **portable zip** (ships the app plus an update helper; in-app updates included)
- current milestone: **v0.9.7**

## Screenshots

These screenshots show the current Windows UI for the Devices page and the Settings page.

<p align="center">
  <img src="assets/screenshots/readme-en-devices.png" alt="LogcatX English Devices page screenshot" width="49%">
  <img src="assets/screenshots/readme-en-settings.png" alt="LogcatX English Settings page screenshot" width="49%">
</p>

## Core capabilities

- show currently connected ADB devices in the main window
- start logcat collection by double-clicking a device row
- stop collection manually per device
- collect from multiple devices in parallel
- save device aliases, pins, and recent connection history
- resolve the default device title as **alias > manufacturer + model > serial**
- show each `IP:port` connection independently, even when endpoints share an IP or report the same device serial
- merge USB with at most one network connection whose device serial matches, preserve existing pairings, and prefer USB when both transports are ready
- connect directly with an `IP:port` endpoint
- refresh the device list automatically after USB changes
- show the Android version for each device in the device list
- show clearer device states such as ready, offline, unauthorized, and disconnected
- use a redesigned main window layout with a left sidebar, a main content area (overview cards, action buttons, and device list), and a fixed bottom log panel on the Devices page
- copy a device serial directly from the device-row menu
- open a device shell directly from the device-row menu
- edit aliases, pin devices, and open the device log folder or latest log file from the device-row menu
- capture the current device screen from the device-row menu and copy it to the Windows clipboard as an image
- record the device screen: quick `screenrecord` clips (up to 30 minutes on Android 14+, 180 s on Android 13 and older; pulled back automatically) or long scrcpy recordings with a hidden window (no three-minute limit), saved to a chosen path (by default a `recordings` subfolder inside the device log directory); Log management shows recording storage and supports age-based cleanup with active recordings protected
- send multi-line text to the selected ADB device. The dialog stays open with the target and text so you can edit or resend. ASCII uses `input text`, with clipboard paste as a fallback when the device rejects non-ASCII text.
- manual two-way text clipboard: write the PC clipboard to the device or read the device clipboard back; a ~6 KB shell helper dex is pushed on demand (no APK install, no background service)
- mirror a device with scrcpy or create an independent virtual display from the device-row menu
- let a virtual display follow the primary display or use a portrait `720×1600` / `320 DPI` configuration, with a package-name field and filter for the launch target
- inspect the current foreground app and run force-stop, clear-data, or uninstall shortcuts from the device-row menu
- disconnect the selected network endpoint directly from the list without affecting other endpoints
- restart the ADB Server from the UI as a recovery action
- drag APK files into the window to install them on a device
- drag regular files into the window to copy them to `/sdcard/Download`
- device file browser (Device Files page): browse device directories (breadcrumbs, sorting, multi-select, quick paths, favorites), new folder, rename, move and delete, with uploads and downloads on a unified transfer queue (progress, cancel, failed retry), plus run-as browsing of debuggable app data
- right-click context menus (cut/copy/paste/select-all with precise multi-byte text handling) on every text input
- generate both log directories and log file prefixes from the saved alias when available
- configure the `adb` executable path and the device-log output directory
- refresh device list and historical log size
- clear historical device logs while protecting active sessions
- inspect historical log usage and preview cleanup by device or time range
- write a separate **application runtime log** for diagnostics
- embedded English and Simplified Chinese UI with system-language default on first launch
- in-app update checks plus a once-daily automatic check (first window open after 08:00); updates are signature-verified and install with one download-and-restart action
- network proxy configuration can automatically use `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`, or a custom unauthenticated HTTP / SOCKS5 proxy; settings can test the proxy configuration against the GitHub homepage or a custom HTTPS URL
- shared infrastructure now comes from the public [DeskFoundry](https://github.com/Shawlaw/DeskFoundry) monorepo

## Selecting items in Device Files

To download every regular file in the current folder, click **Select files only**, check the count in the toolbar, then click **Download**. Folders and symbolic links stay unchecked.

| Action | Result |
| --- | --- |
| Click or `Ctrl`+click a name or checkbox | Toggle that item and keep the rest of the selection |
| Click a starting item, then `Shift`+click an ending item | Replace the selection with the range in the current sort order, including both endpoints |
| `Ctrl+Shift`+click an ending item | Add the range to the existing selection |
| Click **Select all** in the header or press `Ctrl+A` | Select every item in the current folder, including off-screen items, folders and symbolic links |
| Click **Clear selection** or click **Select all** again when all items are selected | Clear the selection |

Selection skips the parent shortcut (`..`) and stops at the current folder level. In a text field, `Ctrl+A` selects only the text. Refreshing the list or changing folders or devices clears the selection.

## scrcpy launch options

Both **Mirror current screen** and **Mirror in new virtual display** under the device **More → Device screen (scrcpy)** menu provide:

- **Disable device control**: adds `--no-control` to show the screen without controlling the device.
- **Disable audio forwarding**: adds `--no-audio` to disable device audio forwarding.
- **Extra launch arguments**: one independent argv item per line, for example:

  ```text
  --max-size=1280
  --video-bit-rate=8M
  --window-title=My Phone
  ```

Blank lines are ignored; internal spaces and Windows backslashes are preserved, and shell quotes are unnecessary. An option and its value may also occupy separate lines. Device overrides through `--serial` / `-s` (including getopt abbreviations and clustered short options) are forbidden. Support for every other argument depends on the installed scrcpy version.

Mirror and New Display share one common launch configuration saved by device identity. Launch saves the current options; Cancel does not, and saved options return after an app restart. New Display also remembers its follow-main-display toggle, custom width/height/DPI, and start-app package per device. Switching back to the main display does not erase the custom draft, which returns when custom mode is selected again.

scrcpy rejects `--start-app` together with `--no-control`. To start an app, turn off **Disable device control** or clear the package name. When scrcpy exits during startup, the error dialog includes its original stdout/stderr, with an additional explanation for this known conflict. These options **never affect** quick `screenrecord` clips or long scrcpy recordings.

## Portable behavior

The Windows release prefers `config.json` next to the exe, and falls back to AppData when the exe directory is not writable.

This keeps the normal zip download usable as a portable tool while still working in restricted directories.

## Logs

The app writes two different kinds of logs:

1. **Device logs** — the `adb logcat` output collected from Android devices
2. **Application log** — startup/runtime diagnostics for the collector itself

The application log is stored separately from device logcat output.

## First run

On first launch, the app asks the user to confirm:

- the `adb` executable path
- the directory used to store collected device logs

The settings dialog supports:

- choosing the UI language (English / Simplified Chinese)
- opening the config directory directly
- opening the application runtime log directly
- showing whether the app is currently running in portable mode or AppData mode
- showing a Google official Platform-Tools download link when ADB is not detected automatically

## Configuration example

See `config.example.json` for the current config shape.

## Windows build

```bash
cargo xwin build --target x86_64-pc-windows-msvc --release
```

## Windows release packaging

```bash
./scripts/package_windows_release.sh
```

This produces:

- `dist/LogcatX.exe`
- `dist/LogcatX_<version>_windows_x64_portable_<commit>.zip`

## GitHub Release CI

This repository includes a GitHub Actions release workflow. When you push a tag such as `v0.9.0`, it will:

1. verify that the tag matches the version in `Cargo.toml`
2. build the Windows release artifacts
3. create a GitHub Release
4. upload the matching portable zip package

## Troubleshooting

- If normal startup shows no console, that is expected for the Windows GUI build.
- For troubleshooting builds, enable the console feature or run with `--console`.
- If device collection fails, check the configured `adb` path and the application runtime log first.
