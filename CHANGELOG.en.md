# Changelog

All notable changes to this project will be documented in this file.

- 中文版更新日志：[`CHANGELOG.md`](./CHANGELOG.md)

## [0.9.7] - 2026-12-19

### Multiple selection in Device Files

- Use **Select files only** to download regular files from the current folder without including folders or symbolic links. The toolbar shows the selected count and offers **Clear selection**.
- Click a name or checkbox to toggle one item. After choosing a starting item, `Shift`+click the end of a range to select it in the current sort order. Use `Ctrl+Shift`+click to add that range to your existing selection.
- Click **Select all** in the header or press `Ctrl+A` to select every item in the current folder, including off-screen items, folders and symbolic links. Selection skips `..` and does not descend into subfolders. In text fields, `Ctrl+A` selects only the text.

### Fixed

- The header checkbox now selects and clears the entire list reliably and shows a mixed state for partial selections.
- Refreshing the list or changing folders or devices clears the previous selection immediately. Batch deletion uses the items selected when the confirmation dialog opened, so later changes cannot alter the deletion targets.

## [0.9.6] - 2026-11-26

### Added
- The scrcpy Mirror and New Display dialogs now offer per-device **Disable device control** (`--no-control`) and **Disable audio forwarding** (`--no-audio`) options. Both modes share one saved configuration per device identity, restore it after restart, and keep it across merged USB/Wi-Fi transports
- Extra scrcpy arguments can be entered one per line. Each line is passed as an independent argv item, preserving internal spaces and Windows backslashes without shell quotes or shell execution

### Enhanced
- Extra arguments are checked for NUL characters, input/count limits, and forbidden `--serial` / `-s` device overrides. Validation or persistence failures prevent launch while keeping the draft editable
- Legacy configs default to an empty options map, empty records are normalized away, and saving ordinary Settings preserves per-device scrcpy options
- New Display remembers its follow-main-display toggle, custom width/height/DPI, and start-app package per device. The custom draft survives follow mode and app restarts
- An invalid scrcpy path opens Settings with a modal acknowledgement dialog. Early scrcpy startup exits include the original stdout/stderr, with an additional explanation for the `--start-app` / `--no-control` conflict instead of exposing only a process exit status

### Notes
- Custom argument support depends on the installed scrcpy version. Quick recording and long scrcpy recording retain their independent fixed arguments and never read these mirror launch options

## [0.9.5] - 2026-11-14

### Enhanced

- The Send text dialog stays open after sending to the selected ADB device and keeps the target and text. Once sending finishes, you can resend or edit the text and send it again. Select Close to dismiss the dialog.

## [0.9.4] - 2026-11-10

### Added
- Local ADB auth key management: the Settings page gains an "ADB authorization key" section to view the machine's adb auth public key (`%USERPROFILE%\.android\adbkey.pub`) with one-click copy and open-folder actions; when no key exists yet it can be generated in one click (`adb keygen` on a background thread; never overwrites an existing key, and the private key is never displayed). Useful for cloud-device consoles and fleet pre-authorization flows that ask for your adb public key

### Notes
- Key directory resolution matches measured Windows adb behavior: always `%USERPROFILE%\.android` (current platform-tools ignores `ANDROID_USER_HOME`/`ANDROID_SDK_HOME` on Windows), so the displayed key is exactly the one local adb authenticates with

## [0.9.3] - 2026-11-08

### Added
- Screen recording: the device More menu can start/stop a recording and save it to a chosen path. Quick mode uses `adb shell screenrecord` (up to 30 minutes on Android 14+, 180 s on Android 13 and older; the dialog probes the device, pulls the MP4 automatically, and removes the device temp file). Long mode runs scrcpy with a hidden window (no 3-minute limit; the MP4 is finalized on stop). Recordings default to a `recordings` subfolder inside the device log directory; Settings can override it. Log management now shows recording storage and supports age-based cleanup (all/7/30/90 days) with active recordings protected; log stats and log cleanup exclude the recordings folder
- Send text to a selected device: multi-line input, with new lines/tabs sent as key events. ASCII uses `input text`; when the device rejects non-ASCII, LogcatX falls back to writing the segment to the device clipboard and sending PASTE (the last segment remains in the device clipboard)
- Two-way text clipboard: the device More menu can write the PC clipboard to the device clipboard or read the device clipboard back to the PC. A ~6 KB shell helper dex is pushed to `/data/local/tmp` on demand (no APK install, no background service, no IME changes); the approach matches scrcpy's shell-UID clipboard access

### Notes
- Recording and clipboard actions do not add background polling; clipboard operations are manual two-way actions
- Android 14+ removed the 180 s `screenrecord` clamp (this is the mechanism behind Android Studio's 30-minute screen recorder). LogcatX probes the device and offers the supported durations. Android 13 and older remain limited to 180 s; use long recording there
- See [`docs/recording-and-clipboard.md`](./docs/recording-and-clipboard.md) for limitations and the security model

## [0.9.2] - 2026-10-28

### Fixed
- Missing network devices: each `IP:port` connection is shown independently, even when endpoints share an IP or report the same device serial. Removed host-based identity inference that could combine separate forwarded devices, cloud phones, or cloned Android systems
- USB and network connections merge only when their device serials match, with at most one network endpoint per USB row. Existing pairings take priority; additional endpoints remain separate
- Device row and capture isolation: retained existing row identities across USB changes, prevented key collisions and replacement endpoints from taking over active sessions, and kept separately running sessions apart. Session callbacks and stop actions resolve exact row identities first
- Disconnect targets only the selected actual network endpoint, preventing an address that also names another row's retained identity from disconnecting the wrong connection
- mDNS handling hides discovery metadata advertisements while retaining real ready or offline service-name connections, preventing ghost rows and missing service-name devices

## [0.9.1] - 2026-10-05

### Enhanced
- Update checks are under user control: Settings gains a "Check now" button that works even with automatic checks disabled; the update dialog separates "Later" from "Skip this version" — closing the dialog no longer silently skips a version, it only keeps the version badge, and a skipped version stays quiet until a newer release; with automatic checks off, startup no longer restores the cached candidate or badge and never prompts

### Fixed
- ADB daemon survival: every short adb command ran inside a kill-on-close job object, so the shared adb daemon was killed the moment the command was reaped — wireless devices "connected but never listed", and the in-app "restart ADB server" looped on daemon-gone errors. Long-lived children (logcat capture, file transfers) keep crash-time cleanup and pre-flight a start-server so they can never become the daemon's parent
- ADB restart transients: fixed a discarded stale device poll leaving periodic discovery stopped forever; "restart ADB server" now pauses polls and manual refreshes while it runs, waits for the fresh daemon to answer before refreshing, retries the device list query once on transient faults, and aligns the wireless mDNS discovery timeout with other commands
- Large directory listings: the Files page listing protocol is now a single loop-free round-trip — 2000 entries measured 0.4-0.6 s on OEM-throttled devices, down from ~91 s; output past 16 MiB fails explicitly instead of truncating silently; a new end marker reports devices missing tr/xargs or a capable stat as an error instead of showing a phantom empty directory
- Symlink navigation: double-clicking a symlink that points to a directory (such as sdcard under /) enters it again — 0.9.0 listed it as a link, so a double-click recursively downloaded the entire target
- Large deletes: deleting a directory tree gets a dedicated 120 s budget — removing 3000 files takes ~60 s on throttled devices and always hit the shared 10 s short-command timeout

## [0.9.0] - 2026-09-28

### Added
- Device file browser (Device Files page): browse device directories with breadcrumbs and path jumping, name/size/modified-time sorting, multi-select, quick paths (/sdcard, Download, DCIM, Pictures, Documents, /data/local/tmp) and persistent favorites; new folder, rename, move and delete (one confirmation for batch deletes with the item count); drop files to upload into the current directory, dropped APKs offer install-or-upload; double-click downloads a file; run-as browsing of debuggable app data (/data/data), clearly labeled as app data (run-as)
- Unified transfer queue: uploads and downloads run through one queue showing progress and transferred bytes, with per-task cancel, cancel-all, failed retry and clear-finished; finished entries show start → end timestamps and offer open-file / open-folder / jump-to-destination shortcuts (targets verified first); identical behavior over USB and wireless, and multiple dropped batches no longer block each other
- Right-click context menus on every text input (cut/copy/paste/select-all with precise multi-byte text handling and Windows-like selection/focus behavior); file names offer copy-name / copy-full-path

### Enhanced
- ADB robustness: every adb call has timeouts, cancellation, bounded output capture and child reaping, so a hanging command can no longer freeze the UI; wireless pair/connect share the same process management; operations on different devices never block each other
- Steadier device list: static metadata (manufacturer/model/OS/serial) is cached across polls; discovery carries a generation guard so stale replies cannot overwrite newer state; USB and wireless transports of the same device merge into one row (USB preferred), rotating wireless ports fold by host, and handshake-state endpoints no longer render as "unknown" ghost rows
- Update experience: signature-verified candidates persist across restarts (download-ready without another network check); the update dialog shows release notes inline (fetch failure never blocks download/install, with retry and view-release fallback); automatic checks back off by outcome (24h after success, 3-6h on network failure, 24h on invalid manifests); the applied-update ACK is sent only after a healthy start (first rendered frame), with automatic rollback when bootstrap fails
- Diagnostics carry the build commit: settings and the update dialog show v0.9.0 (commit), `LogcatX.exe --version` works from the command line; the main UI stays version-only

### Fixed
- Log cleanup never follows symlinks/junctions and can never delete outside the configured log root; logcat sessions started mid-cleanup are protected by a live registry check
- Configuration and update state are written atomically, so an interrupted write no longer corrupts files; 0.8 configs migrate seamlessly to 0.9.0
- Windows numeric FILEVERSION now mirrors the semantic version (0.9.0.0) instead of the build date

## [0.8.0] - 2026-09-17

### Added
- Wireless debugging discovery, six-digit pairing and automatic connection after pairing; wireless history rediscovers the current dynamic port
- Quick and full TCP port scans for one device IP, with ADB handshake detection, progress, cancellation and manual connection fallback
- Dropping APKs now asks whether to install directly or send to the download directory, with a per-device "always install directly" option that skips further confirmations; the device more menu can restore the confirmation at any time

### Enhanced
- Single-file drops show the full install/push path and destination in the running messages; batch drops show a summary in the UI with per-file details in the application log
- Drag-and-drop install recognizes re-downloaded files such as `.apk.1` / `.apk.2` (browser numeric suffixes) as APKs; they are staged under an `.apk` suffix before installing to satisfy adb's filename check
- Connection addresses and pairing codes accept Chinese punctuation and full-width characters; legacy TCP/IP connections default to port 5555, with normalized-address previews and inline validation
- Stronger device-row selection background and blue border make the current target easier to identify
- Checkboxes draw an accent-colored check mark so the checked state is clearly visible; the manual wireless-debugging option now spells out its behavior

## [0.7.0] - 2026-09-04

### Added
- The device more menu can capture the current device screen and copy it to the Windows clipboard as an image
- A scrcpy submenu in the device more menu can mirror a device or create an independent virtual display; the display can follow the primary screen or use a portrait `720×1600` / `320 DPI` configuration, with a package-name field and filter for launch targets
- Historical log storage management can report usage, preview cleanup by device or time range, and protect actively written logs
- Application updates support automatic or custom HTTP / SOCKS5 proxies and settings-page proxy-configuration testing

### Changed
- The device-menu “Open” action is now labelled “Open latest log file” to make its intent explicit

### Fixed
- Fixed release packages that could be missing the application icon and version information on Windows

## [0.6.1] - 2026-08-27

### Fixed
- Fixed single-line text fields losing focus (and possibly dropping the committed text) when pressing Enter to confirm an IME composition, such as committing raw pinyin with Sogou; affected the device alias, logcat arguments, connect target and settings fields

## [0.6.0] - 2026-08-18

### Added
- In-app update checks: click the sidebar version badge to check for a new version and open the release notes
- Automatic update checks (on by default, can be disabled in settings): a silent check the first time the window opens after 08:00 local time each day; new versions light up the version badge and show a notice
- One-click "download and restart" updates: the package is signature-verified, installed automatically, and the app restarts into the new version; a failed startup rolls back to the previous version
- The update notice can be dismissed with "Later" until a newer version is published

### Changed
- The release is now a single portable zip (app plus docs); the bare exe is no longer published separately. 0.5.x and earlier builds need one final manual download of this zip; later versions update in-app
- Dropping APKs/files onto the window now names the default target device in the hover hint, making misdirected drops less likely with multiple devices

### Fixed
- Fixed garbled log directory and file names when a device alias contains Unicode characters such as Chinese
- All adb logcat child processes are now guaranteed to terminate when the app exits (including crashes), leaving no stray adb processes behind

## [0.5.3] - 2026-06-06

### Added
- "Copy latest log file path" action in the device more menu to copy the current or most recent log file path to clipboard
- Per-device logcat command arguments (e.g. `-v threadtime -s Tag:V *:E`) persisted in config and applied automatically on reconnection
- Logcat arguments edit dialog with save and clear actions

## [0.5.2] - 2026-05-12

### Added
- a minimum main-window size constraint so the UI cannot be resized down to an unusable state

### Fixed
- clearing foreground-app data now retries via `run-as <package> pm clear <package>` when direct `pm clear` fails with the expected permission error
- version bumped to `0.5.2`

## [0.5.1] - 2026-05-09

### Added
- a new default device-name rule: alias > manufacturer + model > serial
- current foreground-app detection directly from the device list
- foreground-app quick actions for force-stop, clear data, and uninstall
- confirmation dialogs for destructive foreground-app actions
- automatic grouping of USB and Wi-Fi ADB transports that belong to the same physical device

### Changed
- removed the dedicated "Selected device" detail panel to further simplify the Devices page
- moved device-alias editing into the device-row `More` menu
- updated the device-list hint to emphasize row selection as the default drop target plus `More` for device actions
- when the same device is available over both USB and Wi-Fi, the device list now prefers the USB transport
- version bumped to `0.5.1`

## [0.5.0] - 2026-05-06

### Added
- a redesigned main window with a left sidebar and a main content area
- a fixed-height (150px) bottom log panel on the Devices page, independent of the main content scroll area
- direct device-serial copy actions in both the list and the detail panel
- direct device-shell launch actions in both the list and the detail panel
- direct disconnect actions for network devices from the device list
- a one-click ADB Server restart action in the UI
- drag-and-drop APK installation onto a target device
- drag-and-drop file transfer to `/sdcard/Download`

### Changed
- dropped files now prefer the currently selected device; if none is selected, the app asks for the target device first
- batch drops can process multiple APKs and regular files in one pass
- removed the top toolbar; moved the GitHub button to the bottom of the sidebar
- removed "Settings" and "Clear History" buttons from the action row (functions overlap with the sidebar)
- shrunk overview stat cards for better information density
- changed device-list horizontal scrollbar to always-hidden; horizontal scrolling is now handled by the mouse wheel
- empty device-list card now shrinks to fit content instead of reserving a fixed height
- version bumped to `0.5.0`

## [0.4.0] - 2026-04-29

### Added
- GitHub project homepage button in the main window
- device alias persistence, pinned devices, and recent network connection history in `config.json`
- direct `adb connect` flow for `IP:port` targets with a recent-connections dialog
- friendlier device-state labels in the UI
- Android version display in the device list
- a Google official Platform-Tools download link when ADB is not detected on first launch

### Changed
- device logs are now grouped by alias-based directories when an alias is set
- log file names now use the alias prefix when an alias is available
- changing a device alias now renames the corresponding historical log directory when possible
- device ordering now respects pinned devices before the normal name sort
- the device list now auto-refreshes when ADB device snapshots change
- device rows now support click-to-select and click-again to clear the selection
- version bumped to `0.4.0`

## [0.3.1] - 2026-04-24

### Changed
- switched shared desktop infrastructure to the public `DeskFoundry` monorepo GitHub dependencies
- `desktop-logger`, `desktop-config`, `desktop-i18n`, and `desktop-fs` are now consumed as reusable SDK crates instead of app-local copies
- version bumped to `0.3.1`

## [0.3.0] - 2026-04-23

### Added
- MIT license for open-source distribution
- embedded English and Simplified Chinese UI resources with persisted language selection
- Chinese README plus English alias document for public repository use

### Changed
- project renamed from `adb-logcat-collector` to `LogcatX`
- version bumped to `0.3.0` for the first public open-source release
- default Windows release artifacts now use the `LogcatX` product name
- main window now emphasizes device status and quick actions instead of exposing raw filesystem paths
- user-facing Windows paths are normalized for display instead of showing `\\?\` verbatim prefixes

### Packaging
- public release output is standardized around `LogcatX.exe` and `LogcatX-v0.3.0-win64.zip`

## [0.2.0] - Internal milestone

### Added
- Windows-first portable release structure
- portable config resolution (exe directory first, AppData fallback)
- dedicated application runtime log with panic capture
- Windows branding resources via `build.rs`, icon assets, and embedded EXE metadata
- version display, config/app-log shortcuts, and richer device session information in the UI
- release planning docs under `plans/`
- release packaging helper script and `cargo xwin` build guidance
- embedded English and Simplified Chinese UI resources with persisted language selection

### Changed
- default project version bumped from `0.1.0` to `0.2.0`
- Windows builds now default to GUI subsystem mode instead of showing a console window
- first-run and settings flows now better explain config paths, app logs, and portable mode
- main window now emphasizes device status and quick actions instead of exposing raw filesystem paths
- user-facing Windows paths are normalized for display instead of showing `\\?\` verbatim prefixes

### Packaging
- release output is standardized around a Windows portable zip containing the exe, README, CHANGELOG, and config example
