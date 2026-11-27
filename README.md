# Cloudflare Tunnel 控制面板

**简体中文** | [English](README.en.md)

一个面向 Windows 的 Cloudflare Tunnel 图形面板：调用 Cloudflare 官方 `cloudflared.exe`，把快速隧道、Token 命名隧道和本地托管隧道的常用操作收进一个约 6 MB 的单文件 EXE，界面支持简体中文与 English。

[![Release](https://img.shields.io/github/v/release/loongsg/cf-tunnel-gui?label=release&color=orange)](https://github.com/loongsg/cf-tunnel-gui/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-lightgrey)](#系统要求)
[![cloudflared](https://img.shields.io/badge/cloudflared-2026.11.2-blue)](https://github.com/cloudflare/cloudflared/releases/tag/2026.11.2)

> 非 Cloudflare 官方项目。程序只负责拼装参数、启动/停止 `cloudflared.exe` 并展示状态，流量走 Cloudflare 官方隧道网络。

## 截图

| 深色主界面（默认主题） | 深色设置页 |
| --- | --- |
| ![深色主界面](docs/screenshots/main-dark.png) | ![深色设置页](docs/screenshots/settings-dark.png) |

| 入口规则（ingress） | 关于页 |
| --- | --- |
| ![入口规则](docs/screenshots/ingress.png) | ![关于页](docs/screenshots/about.png) |

英文界面：

| Main window | Settings |
| --- | --- |
| ![English main](docs/screenshots/en/main-dark.png) | ![English settings](docs/screenshots/en/settings.png) |

<details>
<summary>查看浅色主题</summary>

![浅色主界面](docs/screenshots/main-light.png)

</details>

## 功能

**三种隧道模式**

- 快速隧道：一条命令拿到 `*.trycloudflare.com` 临时地址，适合临时演示。
- Token 命名隧道：粘贴 Cloudflare 控制台生成的 Tunnel Token，使用后台绑定的固定域名。
- 本地托管隧道：浏览器授权登录 Cloudflare，创建/选择隧道、维护 ingress、绑定 DNS 路由，再由本地 `cloudflared` 运行。

**多配置与并行**

- 左侧可建多条配置；每个配置有独立进程、日志、metrics 端口和公网地址。
- 不同隧道可以同时运行；同一命名隧道/同一 Token 不允许重复启动，避免跑出两个连接器。
- 支持内联改名、单配置启停和全部停止。

**便携与桌面集成**

- 默认把 `config.json`、`logs/`、`profiles/` 写在 EXE 同目录，整个目录复制走即可换机继续用。
- 记住手动选择的 `cloudflared.exe`；路径失效时回退到 EXE 同目录并提示。
- 关闭可最小化到托盘；支持开机自启、启动后自动运行上次隧道。
- 调用官方 `cloudflared service install/uninstall`，通过 UAC 提权安装或卸载服务。

**界面与安全**

- 简体中文 / English 共用同一个 EXE；侧栏左上角版本号左侧有地球图标语言按钮，点击直接中英切换，箭头菜单可选「跟随系统 / System」。
- 语言切换立即刷新窗口标题、托盘提示和界面，不停止正在运行的隧道；选择写入 `config.json`，重启后保持。
- 默认深色主题，支持明/暗/跟随系统；公网地址一键复制/打开、二维码、单实例运行。
- 日志按配置/级别过滤、搜索、暂停滚动、导出；默认对邮箱和 Token 脱敏。
- 删除配置、删除 ingress 规则、删除远程隧道、清空日志、卸载服务、运行中退出都有二次确认。
- 关于页内置 GitHub 仓库、Releases、Issues 链接和复制仓库地址。

## 系统要求

| 项目 | 要求 |
| --- | --- |
| 系统 | Windows 10 / 11 x64 |
| 面板 | 约 6 MB，单文件，无需安装运行时 |
| cloudflared | 约 53 MB，需单独下载，不内置在面板 EXE 中 |
| 网络 | 能访问 GitHub 与 Cloudflare 官方服务 |

> 建议把面板 EXE 放在可写目录，不要放 `Program Files`。

## 快速开始

1. 到 [Releases](https://github.com/loongsg/cf-tunnel-gui/releases/latest) 下载 [`CloudflareTunnelPanel-v2.2.0.exe`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/CloudflareTunnelPanel-v2.2.0.exe)。
2. 把 EXE 放到一个可写目录，例如 `D:\CloudflareTunnelPanel\`。
3. 准备 `cloudflared.exe`：在「设置 → cloudflared 运行文件」点「一键下载官方 cloudflared」，或按下一节手动下载，也可以点「选择…」指定已有文件。
4. 选择模式、填写参数，点右上角「启动隧道」。

发布包的 SHA256 可在 [`SHA256SUMS.txt`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/SHA256SUMS.txt) 中核对。

## cloudflared 版本与下载

当前验证版本：**2026.11.2**（Windows amd64，截至 2026-11-27 为官方最新版）。

程序本身不内置 `cloudflared.exe`；首次使用需要单独准备。面板里的「一键下载」直接走 Cloudflare 官方 GitHub Release，不经过第三方。

| 用途 | 地址 |
| --- | --- |
| 最新版直接下载 | https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe |
| 固定 2026.11.2 版本 | https://github.com/cloudflare/cloudflared/releases/download/2026.11.2/cloudflared-windows-amd64.exe |
| 官方 Releases 页面 | https://github.com/cloudflare/cloudflared/releases |

PowerShell 手动下载：

```powershell
Invoke-WebRequest `
  -Uri "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe" `
  -OutFile "cloudflared.exe"
```

下载后建议在官方 Release 页面核对发布方提供的校验信息。把文件改名为 `cloudflared.exe` 放在面板 EXE 同目录，程序会自动识别；也可以在设置页手动选择路径。

> 面板按 `cloudflared version` 的输出解析版本，当前 2026.11.2 已实测兼容。若未来版本改变输出格式，面板会提示无法识别，但仍可尝试启动。

## 语言切换

- 位置：侧栏左上角，版本号左侧。
- 主按钮：地球图标 + 当前语言（`中文` / `EN`），点击在中英之间一键切换。
- 箭头菜单：跟随系统、简体中文、English；以后新增语言会追加到同一菜单。
- `auto` 读取 Windows 用户区域设置；不支持的语言回退英语。`zh-Hant` / `zh-TW` / `zh-HK` 暂不映射简体，先回退英语。
- 语言包编译期嵌入 EXE，不产生额外文件；`config.json` 的 `ui.language` 取值为 `auto | zh-CN | en-US`。
- 扩展新语言的步骤见 [docs/i18n.md](docs/i18n.md)。

## 三种模式

| 模式 | 适用场景 | 需要准备 | 公网地址 |
| --- | --- | --- | --- |
| 快速隧道 Quick | 临时演示、开发联调 | 本地服务地址（默认 `http://localhost:8000`） | `https://xxx.trycloudflare.com`，每次重启变化 |
| Token 命名隧道 | 已有 Cloudflare 隧道 | 后台生成的 `eyJ…` Token | 后台绑定的自有域名 |
| 本地托管隧道 | 用面板完成登录、创建和路由 | Cloudflare 账号授权 + 域名 | ingress 中配置的域名 |

### 快速隧道

「本地服务」填 `http://localhost:8000` 或 `8000`，启动后在「公网地址」显示临时 URL 和二维码。临时地址每次重启都会变化，只适合测试与演示。

### Token 命名隧道

在 Cloudflare Zero Trust 控制台创建隧道，复制 Tunnel Token 粘贴进来。Token 使用 Windows DPAPI 加密后保存在配置里，**换电脑或换用户账户后需要重新粘贴**。

### 本地托管隧道

1. 「Cloudflare 账号授权」→「浏览器授权登录」，按提示完成登录。
2. 「命名隧道」里刷新列表，选择已有隧道或新建。
3. 配置 ingress（域名 → 本地服务），需要时点「为第一条规则加 DNS 路由」。
4. 启动隧道。

## 配置与数据

默认便携模式（EXE 同目录）：

```text
CloudflareTunnelPanel.exe
config.json
logs/
profiles/
  <profile-id>/
    config.yml
```

设置页可切到 `%APPDATA%\CloudflareTunnelPanel`。`portable.txt` 强制便携，`use-appdata.txt` 强制用户目录。

配置中只有 `token_enc` 是 DPAPI 密文；导出的「不含令牌配置」会清掉它。日志默认脱敏邮箱与 Token，但**不要把完整日志直接公开**。

## 安全边界

- 二维码/公网地址就是入口，发给谁等于允许谁访问，请自行加访问控制。
- `cloudflared service install` 是官方全机唯一的服务，**无法让多条隧道同时以服务方式常驻**。多隧道常驻需要计划任务或自写服务包装，本项目未内置。
- 同一命名隧道的同一 Token 不建议跑两份：那只是同一条隧道的两个连接器，不会增加入口，还可能互相抢连接。
- EXE 未做代码签名，首次运行可能触发 SmartScreen；正式分发建议自行签名。
- 程序不分流、不代理、不修改 `cloudflared` 的传输内容。

## 常见问题

**首次运行被 SmartScreen 拦截？**

EXE 未签名，Windows 会提示“未知发布者”。确认文件来自本仓库 Release 且 SHA256 一致后，可选择「更多信息 → 仍要运行」。正式分发建议自行签名。

**换电脑后 Token 不能用？**

Token 用 Windows DPAPI 加密，只对保存它的 Windows 用户可解密。换机或换用户后重新粘贴 Token。

**提示找不到 cloudflared？**

把 `cloudflared.exe` 放到面板 EXE 同目录，或在「设置 → cloudflared 运行文件」里手动选择/一键下载。路径失效时程序会回退自动探测并提示。

**为什么服务模式只能跑一条隧道？**

官方 `cloudflared service install` 全机只能注册一个服务。多隧道常驻需要计划任务或自写服务包装，面板会明确提示这一限制。

## 构建

环境：Rust 2021、Windows 10/11 x64。Linux 交叉编译需要 `mingw-w64` 与 `x86_64-pc-windows-gnu` target。

原生 Windows：

```powershell
cargo build --release
```

Linux 交叉编译：

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt-get install mingw-w64
./scripts/build-windows.sh
```

产物在 `target/x86_64-pc-windows-gnu/release/tunnel-panel.exe`。

检查语言包 key、占位符和硬编码中文：

```bash
python3 scripts/check-i18n.py
```

> 仓库只保留 1.6 MB 的中文字体子集 `assets/ui-subset.otf`，不包含 16 MB 的全量 Noto Sans SC。若需重新生成子集，下载全量字体后用 `fontTools` 的 `pyftsubset` 按界面用字重新裁剪即可。

## 版本更新

### v2.2.0

- 新增简体中文 / English 双语界面，仍为单文件 EXE。
- 侧栏左上角新增地球图标语言按钮，位于版本号左侧；主按钮一键中英切换，箭头菜单支持跟随系统或指定语言。
- 切换语言即时更新界面、窗口标题和托盘提示，不重启正在运行的隧道。
- 语言选择写入 `config.json`；旧配置没有 `language` 字段时按 `auto` 加载。
- 新增 `README.en.md`、`docs/i18n.md`、`scripts/check-i18n.py` 和英文界面截图。
- 版本资源更新为 2.2.0.0。

完整说明见 [Release v2.2.0](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.0)。

### v2.1.1

- 首次启动默认深色，设置页复选框在深色下清晰可见。
- ingress 域名/本地服务输入框改为响应式，窄窗口不再被压窄。
- 删除配置、删除 ingress、删除远程隧道、清空日志、卸载服务、运行中退出均加二次确认。
- 关于页增加 GitHub 仓库、Releases、Issues 链接。
- 版本资源更新为 2.1.1.0。

完整说明见 [Release v2.1.1](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.1.1)。

## 已知限制

- 发布版在 Linux/Wine 下完成了启动、主题切换、配置落盘、便携目录、双实例并行和重命名的验证；Windows 原生托盘、UAC、服务、DPAPI 跨用户、高 DPI 多屏尚未在实机回归。
- Wine 没有 Windows DNS 解析，真实隧道连通性需在 Windows 上验证。
- 当前只提供简体中文和英语；繁体中文、日语、韩语、俄语、阿拉伯语尚未提供语言包/RTL 布局。
- 本地托管模式依赖 Cloudflare 账号与域名权限，未登录时只能使用快速隧道。

## 许可证

代码使用 MIT License，见 [LICENSE](LICENSE)。内置的中文字体子集来自 Noto Sans SC，遵循 SIL Open Font License 1.1，见 [assets/LICENSE-NOTO.txt](assets/LICENSE-NOTO.txt)。
