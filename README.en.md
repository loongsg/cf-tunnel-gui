# Cloudflare Tunnel Panel

[简体中文](README.md) | **English**

A Windows GUI for Cloudflare Tunnel. It drives the official `cloudflared.exe` and puts Quick Tunnel, Token Tunnel and locally managed tunnel workflows into one portable, single-file EXE of about 6 MB.

[![Release](https://img.shields.io/github/v/release/loongsg/cf-tunnel-gui?label=release&color=orange)](https://github.com/loongsg/cf-tunnel-gui/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-lightgrey)](#requirements)
[![cloudflared](https://img.shields.io/badge/cloudflared-2026.11.2-blue)](https://github.com/cloudflare/cloudflared/releases/tag/2026.11.2)

> Unofficial project. The panel only assembles arguments, starts/stops the official `cloudflared.exe` and displays status. Tunnel traffic still goes through Cloudflare's official network.

## Screenshots

| Main window (dark) | Settings |
| --- | --- |
| ![Main window](docs/screenshots/en/main-dark.png) | ![Settings](docs/screenshots/en/settings.png) |

## Features

**Three tunnel modes**

- Quick Tunnel: one command gives you a temporary `*.trycloudflare.com` URL, useful for demos.
- Token Tunnel: paste a Tunnel Token generated in the Cloudflare dashboard and use the hostname bound to that tunnel.
- Locally managed tunnel: sign in through the browser, create/select a tunnel, edit ingress rules, create DNS routes, then run it with the local `cloudflared`.

**Multiple profiles and parallel tunnels**

- Create multiple profiles in the sidebar. Each profile has its own process, logs, metrics port and public URL.
- Different tunnels can run at the same time. The same named tunnel/Token cannot be started twice.
- Inline rename, per-profile start/stop and stop-all are supported.

**Portable and desktop integration**

- By default, `config.json`, `logs/` and `profiles/` live next to the EXE. Copy the whole folder to move to another PC.
- Remembers a manually selected `cloudflared.exe`, and falls back to the EXE folder with a notice if the path disappears.
- Minimize to tray on close, start with Windows, and optionally start the last tunnel after sign-in.
- Calls the official `cloudflared service install/uninstall` through UAC elevation.

**Interface and safety**

- Dark by default; light and follow-system themes are available. Copy/open public URLs, QR code, single-instance protection.
- Log filtering by profile/level, search, pause scrolling and export. Emails and tokens are redacted by default.
- Confirmation dialogs before deleting a profile, deleting an ingress rule, deleting a remote tunnel, clearing logs, uninstalling the service or exiting while tunnels are running.
- About page with GitHub repository, Releases and Issues links.

**Languages**

- Simplified Chinese and English share one EXE.
- A globe icon and language switch sit in the top-left sidebar, immediately left of the version number. Click it to toggle Chinese/English, or use the arrow for “Follow system”, 简体中文 and English.
- `auto` follows the Windows user locale; unsupported locales fall back to English. `zh-Hant` / `zh-TW` / `zh-HK` currently fall back to English until a Traditional Chinese pack is added.
- See [docs/i18n.md](docs/i18n.md) for adding another language.

## Requirements

| Item | Requirement |
| --- | --- |
| OS | Windows 10 / 11 x64 |
| Panel | About 6 MB, single file, no runtime installation |
| cloudflared | About 53 MB, downloaded separately, not bundled |
| Network | Access to GitHub and Cloudflare services |

> Put the panel EXE in a writable folder. Avoid `Program Files`.

## Quick start

1. Download [`CloudflareTunnelPanel-v2.2.0.exe`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/CloudflareTunnelPanel-v2.2.0.exe) from [Releases](https://github.com/loongsg/cf-tunnel-gui/releases/latest).
2. Put the EXE in a writable folder, for example `D:\CloudflareTunnelPanel\`.
3. Get `cloudflared.exe`: use **Settings → cloudflared executable → Download official cloudflared**, download it manually below, or choose an existing file.
4. Pick a mode, fill in the parameters and click **Start tunnel**.

Verify the release with [`SHA256SUMS.txt`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/SHA256SUMS.txt).

## cloudflared version and downloads

Validated version: **2026.11.2** (Windows amd64, latest official release as of 2026-11-27).

The panel does not bundle `cloudflared.exe`. The built-in download button uses Cloudflare's official GitHub Release directly.

| Purpose | URL |
| --- | --- |
| Latest direct download | https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe |
| Pinned 2026.11.2 | https://github.com/cloudflare/cloudflared/releases/download/2026.11.2/cloudflared-windows-amd64.exe |
| Official Releases | https://github.com/cloudflare/cloudflared/releases |

PowerShell:

```powershell
Invoke-WebRequest `
  -Uri "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe" `
  -OutFile "cloudflared.exe"
```

Check the checksum published on the official Release page. Rename it to `cloudflared.exe`, put it next to the panel EXE, or select it in Settings.

## Modes

| Mode | Use case | Required | Public URL |
| --- | --- | --- | --- |
| Quick Tunnel | Demos and development | Local service address (default `http://localhost:8000`) | `https://xxx.trycloudflare.com`, changes on restart |
| Token Tunnel | Existing Cloudflare tunnel | `eyJ…` Tunnel Token | Hostname bound in the dashboard |
| Locally managed tunnel | Login, create and route inside the panel | Cloudflare account authorization + domain | Hostname configured in ingress |

### Quick Tunnel

Enter `http://localhost:8000` or `8000`, start it and the temporary URL plus QR code appear under **Public URL**. The URL changes on every restart.

### Token Tunnel

Create a tunnel in the Cloudflare Zero Trust dashboard and paste its Tunnel Token. The Token is encrypted with Windows DPAPI and stored in the config. **Paste it again after moving to another PC or user account.**

### Locally managed tunnel

1. **Cloudflare account authorization → Sign in with browser**.
2. Refresh the tunnel list, then select or create a tunnel.
3. Configure ingress (hostname → local service), and optionally add the DNS route for the first rule.
4. Start the tunnel.

## Configuration and data

Portable mode (next to the EXE) by default:

```text
CloudflareTunnelPanel.exe
config.json
logs/
profiles/
  <profile-id>/
    config.yml
```

Settings can switch to `%APPDATA%\CloudflareTunnelPanel`. `portable.txt` forces portable mode; `use-appdata.txt` forces the user folder.

Only `token_enc` is DPAPI-encrypted. The “export config without tokens” action removes it. Logs redact emails and tokens by default, but **do not publish raw logs**.

## Safety boundaries

- A QR code/public URL is an entry point. Anyone who has it can access the tunnel; add access control yourself.
- `cloudflared service install` registers one machine-wide service. It **cannot keep multiple tunnels running as a service**. Use Task Scheduler or a custom wrapper for that.
- Do not run the same Token twice. That creates two connectors for one tunnel and may fight over connections.
- The EXE is not code-signed, so SmartScreen may warn on first run. Sign it yourself for distribution.
- The panel does not proxy, inspect or modify tunnel traffic.

## FAQ

**SmartScreen blocked the first run?**

The EXE is unsigned. Confirm it came from this repository's Release and the SHA256 matches, then choose **More info → Run anyway**.

**Token stopped working after moving PCs?**

DPAPI encryption is tied to the Windows user that saved it. Paste the Token again.

**cloudflared not found?**

Put `cloudflared.exe` next to the panel EXE, or use **Settings → cloudflared executable** to download or choose it. If a saved path disappears, the panel falls back to auto-detection and shows a notice.

**Why only one tunnel in service mode?**

The official `cloudflared service install` registers a single machine-wide service. The panel states this limitation explicitly.

## Build

Rust 2021, Windows 10/11 x64. Linux cross-compilation needs `mingw-w64` and the `x86_64-pc-windows-gnu` target.

Native Windows:

```powershell
cargo build --release
```

Linux cross-compile:

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt-get install mingw-w64
./scripts/build-windows.sh
```

Output: `target/x86_64-pc-windows-gnu/release/tunnel-panel.exe`.

Language pack check:

```bash
python3 scripts/check-i18n.py
```

> The repository only keeps a 1.6 MB Chinese font subset at `assets/ui-subset.otf`. English uses egui's built-in Latin fonts first, with the CJK subset as fallback.

## Changelog

### v2.2.0

- Added a shared Simplified Chinese / English UI in the same single-file EXE.
- Added a globe-icon language switch in the sidebar, left of the version number. Click to toggle; use the arrow menu for “Follow system” or a specific language.
- Language changes apply immediately to the window title, tray tooltip and open views without stopping running tunnels.
- Language choice persists in `config.json`; old configs without `language` load as `auto`.
- Added `README.en.md`, `docs/i18n.md`, `scripts/check-i18n.py` and English screenshots.
- Version resource updated to 2.2.0.0.

See [Release v2.2.0](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.0).

## Known limitations

- The release was exercised under Linux/Wine for startup, language switching, dark/light themes, portable folders, single-instance and layout at 1000×780 and 900×580. Native Windows tray, UAC, service installation, DPAPI across users and high-DPI multi-monitor setups still need native regression.
- Wine has no Windows DNS stack; real tunnel connectivity must be checked on Windows.
- The locally managed mode needs a Cloudflare account and domain permissions.
- Traditional Chinese, Japanese, Korean, Russian and Arabic are not included yet. RTL layout is reserved but not implemented.

## License

MIT License, see [LICENSE](LICENSE). The bundled Chinese font subset comes from Noto Sans SC under the SIL Open Font License 1.1; see [assets/LICENSE-NOTO.txt](assets/LICENSE-NOTO.txt).
