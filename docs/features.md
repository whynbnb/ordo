**English** | [中文](features.zh-CN.md) · [Back to README](../README.md)

# Features

**Local files**
- Browse internal storage, SD cards and USB drives with capacity usage; storage hot-plug is detected and refreshed automatically.
- Quick folders, tappable path breadcrumb, favorites, recent items, in-folder back / forward.
- New folder / file, rename, delete (to the recycle bin by default), create symlinks; multi-select copy / cut / paste with progress and a background transfer queue (cancel / retry).
- Sorting, show / hide hidden files, file color labels, image / video thumbnails.

**Tabs & session**
- Multi-tab browsing with a bottom bar (switch / new / close), plus a **Home** button that jumps straight back to the home page.
- Returning home records the session and shows a **Continue browsing** entry that restores every tab and its location; the in-memory session lives until the app is fully closed.
- Settings → General: **Remember last session** (off by default); **show / hide the tab bar** (hidden = single-tab browsing); and whether opening from Home **appends** to the current session or **resets** it (default reset).
- Back navigation is per screen: the system back walks the current tab's in-page history one step at a time before returning home.

**Viewing & tools**
- In-app preview for images / PDF / audio / text (text can be lightly edited); video and other types go to the system "Open with"; share files.
- EXIF / media info, rotate, save as, set as wallpaper; audio background playback from the notification / lock screen.
- File checksums (SHA-256 / MD5) and on-demand folder size.
- Search: recursive by name, filters (size / time / extensions / kind), full-text content search and saved searches.
- Appearance: theme (system / light / dark / pure black), custom accent color, home layout, list / grid with icon size.
- Default "open with" apps; UI language (system / 简体中文 / English, follows the system by default).

**Archives**
- Create / extract / browse ZIP, TAR and TAR.GZ; ZIP supports AES-256 encryption with an optional password.

**Storage analysis**
- Usage by category, largest files, duplicate detection, smart cleanup (empty files / folders, temp files) and storage trend.

**Remote locations** (WebDAV / FTP / SFTP / SMB — all implemented in Rust)
- Connection management (add / edit / delete, test) with import / export and QR sharing.
- Browse, create, rename and delete like local storage; copy / move between local and remote; remote recursive search by name.
- Remote files can be previewed in-app or downloaded to cache and opened with the system; files dragged in from other apps can be dropped into a remote folder.

**On-device file server** (HTTP/WebDAV + FTP)
- Serve the phone to the LAN: browsers can browse / download, and upload files / create folders.
- Mount as a network drive over WebDAV (Windows / macOS / Linux); FTP supports passive and active modes.
- Multiple users (per-account sub-folder and / or read-only), plus an access log and current connections.

**Security & privacy**
- App lock: verifies the device lock-screen credential on launch and on return to the foreground.
- Private vault: moves files into the app's private directory so they are hidden from regular file managers.
- Secure delete: overwrites file contents before deleting (limited value on SSDs due to wear levelling).

**Privileged modes** (Root / Shizuku / ADB)
- On Android 11+, "All files access" still excludes `Android/data`, `Android/obb` and other apps' `/data/data`; Ordo can borrow a higher privilege to manage them.
- **Root** sees everything; **Shizuku** and **ADB** see `Android/data` and `Android/obb` (ADB needs no Shizuku app — pair once with the code in Developer options).
- All three share one Rust helper process (`ordo-privd`) that talks to the app over a token-protected loopback socket. Configure in Settings → Security & privacy → Privileged mode.

**Diagnostics & drag & drop**
- Uncaught Flutter / Dart errors and Rust panics are logged to a file you can view / export / clear from Settings.
- Drag files from other apps (e.g. the gallery) into an Ordo window and they are copied into the folder you are viewing.

## Notes and limitations

- FTP is plaintext (no FTPS); WebDAV supports HTTPS with an option to trust self-signed certificates. The built-in FTP server is plaintext too — use it on a trusted LAN only.
- SMB share name may be left empty; the connection root then lists every share on the server.
- Connection passwords are stored in plaintext in the app's private directory (`ordo_connections.json`).
- No analytics or telemetry is collected; network traffic only comes from the remote connections you configure and the local file server you start.
- Privileged modes are opt-in and do not survive a reboot. Root sees everything; Shizuku and ADB cannot read other apps' `/data/data`. Deleting inside privileged folders skips the recycle bin, and some direct-read modules (thumbnails, EXIF, archives, analysis) may not work there.
- On some devices that do not expose a USB volume's underlying path to apps, the volume is still listed and marked "access not granted" instead of being hidden (a system limitation).
