# Cloudflare Tunnel Panel

[简体中文](README.md) | **English**

A Windows GUI for Cloudflare Tunnel. It drives the official `cloudflared.exe` and puts Quick Tunnel, Token Tunnel and locally managed tunnel workflows into one portable, single-file EXE of about 6 MB. v2.2.7 makes "who is running this tunnel" explicit: the service card can start/stop the service, and its state is shared with the sidebar and header; when the service belongs to another profile the panel warns instead of fighting it; each page explains what it does and where to configure it; logs restore the last 300 lines from the previous run; Event Viewer, the service log, `tunnel info`, `ingress rule` and `cleanup` are one click away.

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

**One source of truth for service state**

- Start/stop buttons on the service card; admins run them directly, others get a UAC prompt.
- Service ownership is stored in the registry and shown on the card. If it belongs to another profile, restart/sync/stop/uninstall are disabled with an explanation, and installing asks before overwriting.
- Sidebar, header and service card share one carrier: a running service shows "Service running" and the header turns into "Stop service", so you cannot accidentally spawn a second connector.

**Guidance and diagnostics**

- Token and local pages start with a short "what this page does / where to configure" card plus official doc links.
- Open Event Viewer in one click, read the last 20 cloudflared events, or open the service log file directly.
- Logs restore the previous run's last 300 lines in grey with a `history` tag; you can switch to "this run only". Clear affects the view only, and there is an "Open log folder" button.
- The local page exposes `tunnel info`, `ingress rule` (which rule a URL matches) and `tunnel cleanup` (with confirmation).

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

1. Download [`CloudflareTunnelPanel-v2.2.6.exe`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/CloudflareTunnelPanel-v2.2.6.exe) from [Releases](https://github.com/loongsg/cf-tunnel-gui/releases/latest).
2. Put the EXE in a writable folder, for example `D:\CloudflareTunnelPanel\`.
3. Get `cloudflared.exe`: use **Settings → cloudflared executable → Download official cloudflared**, download it manually below, or choose an existing file.
4. Pick a mode, fill in the parameters and click **Start tunnel**.

Verify the release with [`SHA256SUMS.txt`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/SHA256SUMS.txt).

## cloudflared version and downloads

Observed version: **2026.11.2** (Windows amd64). The panel parses the `cloudflared version` output and does not bundle cloudflared into the panel EXE.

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

Create a tunnel in the Cloudflare Zero Trust dashboard and paste its Tunnel Token. The Token is encrypted with Windows DPAPI and stored in the config. **Paste it again after moving to another PC or user account.** In the normal startup path, the Token is no longer passed as a command-line argument; it is injected through the official `TUNNEL_TOKEN` environment variable. Logs and error summaries are redacted by default.

### Locally managed tunnel

1. **Cloudflare account authorization → Sign in with browser**.
2. Refresh the tunnel list, then select or create a tunnel.
3. Configure ingress (hostname → local service; use a path such as `/admin` on the same hostname for path routing). Validate the config independently, or add DNS routes for the first/all rules.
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
- `cloudflared service install` registers one machine-wide service. It **cannot keep multiple tunnels running as a service**. Use Task Scheduler or a custom wrapper for that; the official service installation persists the remote-tunnel runtime credentials in the local service configuration.
- Do not run the same Token twice. That creates two connectors for one tunnel and may fight over connections.
- The EXE is not code-signed, so SmartScreen may warn on first run. Sign it yourself for distribution.
- The panel does not proxy, inspect or modify tunnel traffic.
- HTTP hostname/path routing is described by ingress rules. TCP, SSH, database and other non-HTTP services require extra official configuration; the panel does not pretend they are HTTP entry points.

## FAQ

**SmartScreen blocked the first run?**

The EXE is unsigned. Confirm it came from this repository's Release and the SHA256 matches, then choose **More info → Run anyway**.

**Token stopped working after moving PCs?**

DPAPI encryption is tied to the Windows user that saved it. Paste the Token again.

**cloudflared not found?**

Put `cloudflared.exe` next to the panel EXE, or use **Settings → cloudflared executable** to download or choose it. If a saved path disappears, the panel falls back to auto-detection and shows a notice.

**It exits quickly with `no more connections active and exiting`?**

This means `cloudflared` did not keep active connections to the Cloudflare edge. The panel opens the log area and aggregates the last 12 redacted records. Check in this order:

1. **Account/token/credentials**: for Token mode, confirm the token was not revoked and belongs to this tunnel. For local mode, confirm `cert.pem` and `<tunnel-id>.json` exist, are readable, match the UUID and belong to the account.
2. **Edge network/protocol**: check firewall, proxy, VPN and corporate-network rules for QUIC/UDP 7844. Temporarily switch the advanced protocol to `http2` to isolate a QUIC block.
3. **DNS route**: local mode needs a CNAME for the hostname pointing to this tunnel. A missing DNS record usually causes NXDOMAIN/502 and should not by itself close every edge connection. If the result is `code: 1003` or `record already exists`, remove the conflicting A/CNAME record in Cloudflare DNS first, then route again.
4. **Local origin**: confirm `http://localhost:8000` is listening and responds. An unreachable origin causes 502/503 but is usually not the sole reason all edge connections exit.
5. **Protocol block**: if the log shows QUIC/UDP 7844 blocked, `context canceled`, or repeated connection exits, temporarily switch the protocol to `http2` in advanced options.

**Why is the tunnel list empty after refresh?**

The parser first tries JSON, then falls back to table output with UUID in either the first or second column. If parsing still returns no entries, the error card shows the last 12 redacted raw CLI lines. Confirm the browser sign-in `cert.pem` belongs to the current account, then compare against manual `cloudflared tunnel list` output.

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
# If the toolchain was extracted elsewhere, set MINGW_ROOT; the script adds $MINGW_ROOT/usr/bin to PATH.
export MINGW_ROOT=/path/to/mingw-root
./scripts/build-windows.sh
```

Output: `target/x86_64-pc-windows-gnu/release/tunnel-panel.exe`.

Language pack check:

```bash
python3 scripts/check-i18n.py
```

> The repository only keeps a 1.6 MB Chinese font subset at `assets/ui-subset.otf`. English uses egui's built-in Latin fonts first, with the CJK subset as fallback.

## Changelog

### v2.2.6

- Fixed "[SC] StartService failed 2: the system cannot find the file specified": in portable mode `cloudflared.exe` was stored as a relative path and that relative string was written verbatim into the service `ImagePath`, so the SCM could not find it when starting from `System32`. Path resolution, the elevated helper and `ImagePath` now always use an absolute path; the value is read back with `sc qc cloudflared` right after writing and a mismatch is reported immediately.
- `sc start` retries once after 600ms (to absorb SCM lag on newly created services) and maps error codes 2 / 5 / 1053 to actionable messages, including the command line Windows actually registered.
- The service card now refreshes on failure too: install/restart re-query the service state and repaint either way, so the card no longer stays stale.
- Tray Exit no longer flashes a blank window: with no tunnel running the app quits straight from the tray without showing the window; with tunnels running it restores the window, cancels any stale close request, then asks for confirmation.
- The close button now works immediately after the tray restores the window: the old guard counted frames, and a hidden window barely repaints, stretching the guard to 1-2 seconds. It is now a fixed 250ms window that expires on its own.
- Foreground promotion strengthened: `AttachThreadInput` is used as a fallback when `SetForegroundWindow` fails.
- New Diagnostics button on the service card runs `sc qc cloudflared` and writes the registered command line into the error card.
- Version resource updated to 2.2.6.0.

Complete notes: [Release v2.2.6](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.6).

### v2.2.5

- "Restart service" now checks the service state first: when the service is not installed it reports "not installed, cannot restart" instead of running `net start`, so the `□` garbage and `NET HELPMSG 2185` are gone.
- Console output from `net`/`sc` is decoded as UTF-8, then OEM (936 on Simplified Chinese Windows), then ANSI; failures keep only the last few lines and are redacted.
- Locally managed tunnels can now install as a Windows service in one click: the panel creates `%SystemRoot%\System32\config\systemprofile\.cloudflared`, backs up and copies `cert.pem` and `<Tunnel-ID>.json`, writes a `config.yml` pointing at that directory, runs `cloudflared service install`, sets `ImagePath` through the registry, and starts the service. A separate "Sync credentials to service" button re-copies credentials after a fresh login.
- Ingress regex paths no longer get a stray leading slash: `^/admin$` used to be written as `/^/admin$` and never matched, which made only the first rule on a hostname work.
- The tray now restores the window: the tray thread calls Win32 to show the window directly and requests a repaint, with a 400ms heartbeat while hidden, so double-clicking the icon or choosing "Show" works without re-launching the EXE.
- Version resource updated to 2.2.5.0.

Complete notes: [Release v2.2.5](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.5).

### v2.2.4

- Before sign-in, an existing `cert.pem` is detected and, after confirmation, moved to a timestamped backup in the same folder. If sign-in fails without creating a new certificate, the panel tries to restore the backup automatically.
- After a remote tunnel is deleted successfully, the tunnel list refreshes automatically and the matching local tunnel name/ID are cleared.
- Ingress save validation detects shadowing: an earlier rule without a path matches every path on that hostname and shadows later rules for the same hostname. The UI clarifies that `path` is an optional regex, such as `^/admin$` or `^/kf(/.*)?$`.
- Sidebar profile cards use consistent margins, background extent and text alignment. The rename control is a bordered, filled short-label button that stays inside narrow cards.
- Fresh configurations now default to a light theme; saved dark, light, or follow-system preferences remain unchanged.
- Version resource updated to 2.2.4.0.

### v2.2.3

- Fix local-managed tunnel argument ordering: runtime flags now go before `run <tunnel-name>`, so later flags are not mistaken for a second tunnel name.
- The sign-in thread keeps the last 12 redacted output lines. If `cert.pem` is not created, the error card shows the exit code and tail output instead of only “sign-in process exited”.
- Ingress rules gain an optional `path` field for same-hostname routing such as `/admin` or `/api`; the generated config keeps the 404 catch-all.
- DNS routing can batch-add routes for all ingress rules. The panel recognizes `code: 1003` and existing A/CNAME conflicts, and tells you to remove the conflicting dashboard record first.
- Add a standalone **Validate config** entry that runs the official `cloudflared tunnel ingress validate`. The local page shows service status, a restart/reload entry and Event Viewer troubleshooting guidance.
- Diagnostics add hints for QUIC/UDP 7844 blocks and HTTP2 fallback, unreachable local origin, and DNS record conflicts.
- The sidebar rename control is now a compact icon button that no longer overflows narrow English cards. Locale packs are aligned with 310 keys.
- Version resource updated to 2.2.3.0.

### v2.2.1

- The normal Token startup path no longer uses `--token` on the command line; the token is passed through the supported `TUNNEL_TOKEN` environment variable. JWT/Base64 long strings are redacted in logs and error summaries.
- Both stdout and stderr are captured; non-JSON plain-text lines still reach the log panel instead of being dropped silently.
- Local-mode preflight checks tunnel name, UUID, `cert.pem`, credentials JSON, readability/format and at least one ingress rule. The UI shows the resolved credentials path or a missing-file warning.
- Tunnel-list parsing tries JSON first, then a table that supports UUID in either the first or second column, skipping headers, separators and blank lines. Empty parsing returns redacted raw CLI tail output.
- The list refreshes automatically after tunnel creation. On unexpected exit the logs open, the current profile is selected, and the last 12 redacted logs are attached with edge-network/origin-origin hints.
- Version resource updated to 2.2.1.0.

### v2.2.0

- Added a shared Simplified Chinese / English UI in the same single-file EXE.
- Added a globe-icon language switch in the sidebar, left of the version number. Click to toggle; use the arrow menu for “Follow system” or a specific language.
- Language changes apply immediately to the window title, tray tooltip and open views without stopping running tunnels.
- Language choice persists in `config.json`; old configs without `language` load as `auto`.
- Added `README.en.md`, `docs/i18n.md`, `scripts/check-i18n.py` and English screenshots.
- Version resource updated to 2.2.0.0.

### v2.1.1

- First launch defaulted to dark; settings-page checkboxes stay legible under the dark theme.
- Ingress hostname/local-service inputs are responsive and no longer squeezed in narrow windows.
- Delete-profile, delete-ingress, delete-remote-tunnel, clear-logs, uninstall-service and exit-while-running now require a second confirmation.
- The About page links to the GitHub repository, Releases and Issues.
- Version resource updated to 2.1.1.0.

See [Release v2.2.4](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.4).

## Known limitations

- v2.2.6 passed the i18n parity check (350 keys), Windows GNU `cargo check`, 40 unit tests run under Wine (including new cases for `sc qc` parsing, `sc start` error-code detection and absolute-path resolution), release EXE cross-compilation, and Wine 6.0.3 virtual-display smoke checks: the local-managed service card, the Diagnostics button, the install confirmation dialog, the tray restore/exit paths, and a direct `--service-install-local` run whose systemprofile staging and generated `config.yml` were inspected. No real Cloudflare account, cloudflared process, origin service or public network was connected in this cloud environment, and Wine has no `sc.exe`/SCM, so the real "error 2" cannot be reproduced there; that item needs a native retest.
- Native Windows tray, UAC, service installation, DPAPI across users, high-DPI multi-monitor setups, real Cloudflare account connectivity and long-term stability still need native regression.
- The official `cloudflared service install` writes remote-tunnel runtime parameters into the Windows service configuration by design. The normal startup path already uses an environment variable for the token, but the service-install path remains constrained by the official command form and cannot remove that persisted credential completely.
- The locally managed mode needs a Cloudflare account and domain permissions.
- Traditional Chinese, Japanese, Korean, Russian and Arabic are not included yet. RTL layout is reserved but not implemented.

## License

MIT License, see [LICENSE](LICENSE). The bundled Chinese font subset comes from Noto Sans SC under the SIL Open Font License 1.1; see [assets/LICENSE-NOTO.txt](assets/LICENSE-NOTO.txt).
