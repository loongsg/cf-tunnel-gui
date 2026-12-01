# Cloudflare Tunnel 控制面板

**简体中文** | [English](README.en.md)

一个面向 Windows 的 Cloudflare Tunnel 图形面板：调用 Cloudflare 官方 `cloudflared.exe`，把快速隧道、Token 命名隧道和本地托管隧道的常用操作收进一个约 6 MB 的单文件 EXE，界面支持简体中文与 English。v2.2.7 把「这条隧道现在由谁在跑」讲清楚：服务卡片可启动/停止服务，状态与侧栏/顶栏同源；服务属于别的配置时明确提示并禁止误操作；页面顶部说明本页能做什么、去哪配置；日志重启后回填上次最近 300 行；事件查看器、服务日志、`tunnel info`、`ingress rule`、`cleanup` 都能在面板里直接打开。

[![Release](https://img.shields.io/github/v/release/loongsg/cf-tunnel-gui?label=release&color=orange)](https://github.com/loongsg/cf-tunnel-gui/releases/latest)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20x64-lightgrey)](#系统要求)
[![cloudflared](https://img.shields.io/badge/cloudflared-2026.11.2-blue)](https://github.com/cloudflare/cloudflared/releases/tag/2026.11.2)

> 非 Cloudflare 官方项目。程序只负责拼装参数、启动/停止 `cloudflared.exe` 并展示状态，流量走 Cloudflare 官方隧道网络。

## 截图

| 深色主界面（默认主题） | 深色设置页 |
| --- | --- |
| ![深色主界面](docs/screenshots/main-dark.png) | ![深色设置页](docs/screenshots/settings-dark.png) |

| 服务卡片（含归属与启停） | 关于页 |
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

**服务状态一条线**

- 服务卡片新增「启动服务 / 停止服务」，管理员直接执行，普通用户走 UAC。
- 服务归属写进注册表并在卡片显示；服务属于别的配置时，重启/同步/停止/卸载禁用并给出提示，安装前弹「覆盖」确认。
- 侧栏、顶栏、服务卡片共用一个运行载体：服务在跑就显示「服务运行中」，顶栏按钮变成「停止服务」，不会再出现「服务在跑、面板还能启动」的重复连接器。

**说明与排障**

- Token 页、本地页顶部说明「这页做什么、配置在哪、官方文档在哪」，附可点击链接。
- 事件查看器一键打开；可读取最近 20 条 cloudflared 事件；服务日志路径可见可打开。
- 重启面板后日志自动回填上次运行最近 300 行（灰色「历史」标记），可切「只看本次」，清空只清视图；旁边有「打开日志目录」。
- 本地页新增 `tunnel info`（活跃连接）、`ingress rule`（URL 命中哪条规则）、`tunnel cleanup`（断开旧连接器，带确认）。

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

1. 到 [Releases](https://github.com/loongsg/cf-tunnel-gui/releases/latest) 下载 [`CloudflareTunnelPanel-v2.2.6.exe`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/CloudflareTunnelPanel-v2.2.6.exe)。
2. 把 EXE 放到一个可写目录，例如 `D:\CloudflareTunnelPanel\`。
3. 准备 `cloudflared.exe`：在「设置 → cloudflared 运行文件」点「一键下载官方 cloudflared」，或按下一节手动下载，也可以点「选择…」指定已有文件。
4. 选择模式、填写参数，点右上角「启动隧道」。

发布包的 SHA256 可在 [`SHA256SUMS.txt`](https://github.com/loongsg/cf-tunnel-gui/releases/latest/download/SHA256SUMS.txt) 中核对。

## cloudflared 版本与下载

当前观察到的版本：**2026.11.2**（Windows amd64）。面板按 `cloudflared version` 输出解析版本，未把 cloudflared 内置到面板 EXE。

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

在 Cloudflare Zero Trust 控制台创建隧道，复制 Tunnel Token 粘贴进来。Token 使用 Windows DPAPI 加密后保存在配置里，**换电脑或换用户账户后需要重新粘贴**。普通启动链路不再把 Token 放在命令行参数中，而是通过官方支持的 `TUNNEL_TOKEN` 环境变量传给 `cloudflared`；日志和错误摘要默认脱敏。

### 本地托管隧道

1. 「Cloudflare 账号授权」→「浏览器授权登录」，按提示完成登录。
2. 「命名隧道」里刷新列表，选择已有隧道或新建。
3. 配置 ingress（域名 → 本地服务；同域名可填 `/admin` 这类路径做分流），可单独校验配置，或为第一条/全部规则添加 DNS 路由。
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
- `cloudflared service install` 是官方全机唯一的服务，**无法让多条隧道同时以服务方式常驻**。多隧道常驻需要计划任务或自写服务包装，本项目未内置；官方服务安装会在本机服务配置中保留远程隧道运行凭据。
- 同一命名隧道的同一 Token 不建议跑两份：那只是同一条隧道的两个连接器，不会增加入口，还可能互相抢连接。
- EXE 未做代码签名，首次运行可能触发 SmartScreen；正式分发建议自行签名。
- 程序不分流、不代理、不修改 `cloudflared` 的传输内容。
- HTTP 域名/路径分流由 ingress 规则描述；TCP、SSH、数据库等非 HTTP 服务需要按官方文档额外配置，面板当前不把它们伪装成 HTTP 入口。

## 常见问题

**首次运行被 SmartScreen 拦截？**

EXE 未签名，Windows 会提示“未知发布者”。确认文件来自本仓库 Release 且 SHA256 一致后，可选择「更多信息 → 仍要运行」。正式分发建议自行签名。

**换电脑后 Token 不能用？**

Token 用 Windows DPAPI 加密，只对保存它的 Windows 用户可解密。换机或换用户后重新粘贴 Token。

**提示找不到 cloudflared？**

把 `cloudflared.exe` 放到面板 EXE 同目录，或在「设置 → cloudflared 运行文件」里手动选择/一键下载。路径失效时程序会回退自动探测并提示。

**启动后很快退出，日志显示 `no more connections active and exiting`？**

这表示 `cloudflared` 没有保持与 Cloudflare 边缘网络的活跃连接。面板会自动展开日志并聚合最近 12 条脱敏记录；先按下面顺序区分：

1. **账号/令牌/凭据**：Token 模式确认令牌未被吊销且属于当前隧道；本地模式确认 `cert.pem`、`<tunnel-id>.json` 凭据文件存在、可读且与隧道 UUID 匹配。
2. **边缘网络/协议**：检查防火墙、代理、VPN 和公司网络是否拦截 QUIC/UDP 7844；可在高级参数里临时把协议改为 `http2` 再试。
3. **DNS 路由**：本地托管模式需要在 Cloudflare 后台或面板中为域名添加对应隧道的 CNAME；DNS 未添加通常表现为域名 NXDOMAIN/502，不应单独导致所有边缘连接退出。若返回 `code: 1003` 或 `record already exists`，先在 Cloudflare DNS 后台清理同名 A/CNAME 记录，再重新路由。
4. **本地源站**：确认 `http://localhost:8000` 已监听并有响应。源站不可达会造成访问 502/503，但通常不是边缘连接全部退出的唯一原因。
5. **协议拦截**：若日志出现 QUIC/UDP 7844 被拦截、`context canceled` 或连接反复退出，可在高级参数中临时把传输协议切换为 `http2`。

**隧道列表刷新后为空？**

面板先解析 JSON 输出，再兼容名称在前/UUID 在前两种表格；如果仍解析为空，错误卡片会附带最近 12 条已脱敏的原始 CLI 输出。请先确认浏览器授权生成的 `cert.pem` 属于当前账号，再在本机命令行执行 `cloudflared tunnel list` 对照原始输出。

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
# 若工具链已解压到非标准位置，可指定 MINGW_ROOT；脚本会把 $MINGW_ROOT/usr/bin 加到 PATH。
export MINGW_ROOT=/path/to/mingw-root
./scripts/build-windows.sh
```

产物在 `target/x86_64-pc-windows-gnu/release/tunnel-panel.exe`。

检查语言包 key、占位符和硬编码中文：

```bash
python3 scripts/check-i18n.py
```

> 仓库只保留 1.6 MB 的中文字体子集 `assets/ui-subset.otf`，不包含 16 MB 的全量 Noto Sans SC。若需重新生成子集，下载全量字体后用 `fontTools` 的 `pyftsubset` 按界面用字重新裁剪即可。

## 版本更新

### v2.2.6

- 修「[SC] StartService 失败 2：系统找不到指定的文件」：便携模式把 `cloudflared.exe` 存成相对路径，旧代码又把相对串原样写进服务 `ImagePath`，SCM 从 `System32` 启动时自然找不到文件。现在解析、提权子进程、`ImagePath` 一律用绝对路径；写注册表后立刻用 `sc qc cloudflared` 读回校验，不一致就当场报错，不再等到启动才失败。
- `sc start` 失败后等 600ms 重试一次（应对新建服务时的状态延迟），并按错误码 2 / 5 / 1053 给出对症中文提示，附带系统实际注册的启动命令行。
- 修复服务失败后状态不刷新：安装/重启无论成功失败都会重新查询服务状态并重绘，卡片不再停在旧状态。
- 修复托盘「退出」出现空白窗口：没有隧道在跑时直接从托盘退出，不再先把窗口显示出来；有隧道时先恢复窗口、立即取消残留关闭请求，再弹退出确认。
- 修复托盘唤回后 1–2 秒内点关闭无效：原实现按「帧」计数压掉两次关闭请求，窗口隐藏期间几乎不重绘，导致保护期被拉得过长；改为固定的 250ms 时间窗，过期立即恢复，真实点击照常关闭。
- 托盘唤回加强前台提升：`SetForegroundWindow` 失败时用 `AttachThreadInput` 兜底。
- 服务卡片新增「服务诊断」按钮，一键执行 `sc qc cloudflared` 并把系统注册的启动命令写进错误卡，方便排查启动失败。
- 版本资源更新为 2.2.6.0。

完整说明见 [Release v2.2.6](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.6)。

### v2.2.5

- 点「重启服务」前先查服务状态：未安装时直接提示「cloudflared 服务尚未安装，无法重启」，不再执行 `net start`，也不会再出现 `□` 乱码和 `NET HELPMSG 2185`。
- 控制台命令输出统一按 UTF-8 → OEM（简体中文系统为 936）→ ANSI 逐级解码，`net`、`sc` 的输出不再成片变成方块；失败信息只保留末尾几行并脱敏。
- 本地托管隧道支持一键安装为 Windows 服务：自动创建 `%SystemRoot%\System32\config\systemprofile\.cloudflared`，备份并复制 `cert.pem` 与 `<隧道ID>.json`，生成指向系统目录的 `config.yml`，执行 `cloudflared service install`，用注册表写入 `ImagePath`，最后启动服务；另新增「同步凭据到服务目录」，重新登录后一键同步。
- 修复 ingress 正则路径被补前导斜杠的问题：`^/admin$` 以前会写成 `/^/admin$` 而永远匹配不上，导致同一域名只有第一条规则生效。
- 修复最小化到托盘后唤不回窗口：托盘线程直接调用 Win32 显示窗口并主动请求一帧重绘，窗口隐藏期间保留 400ms 心跳，双击图标或右键「显示主界面」即可恢复，不必再重开 EXE。
- 版本资源更新为 2.2.5.0。

完整说明见 [Release v2.2.5](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.5)。

### v2.2.4

- 重新登录前检测已有 `cert.pem`，确认后先把旧证书移动到同目录时间戳备份；登录失败且未生成新证书时尽量自动还原，避免被旧证书保护提示卡住。
- 删除远程隧道成功后自动刷新隧道列表，并清空本地配置中已匹配的隧道名/ID。
- ingress 保存前检查同域名规则遮蔽：前一条未写路径会匹配全部路径并遮蔽后一条同域名规则；界面文案明确 `path` 是可选正则，示例为 `^/admin$`、`^/kf(/.*)?$`。
- 侧栏配置卡片统一边距、背景范围和文字对齐；改名按钮改为带边框/背景的短文案按钮，窄卡片下不越界。
- 全新配置首次启动默认浅色主题；已保存的深色、浅色或跟随系统偏好保持不变。
- 版本资源更新为 2.2.4.0。

### v2.2.3

- 修复本地托管隧道启动参数顺序：运行级 flag 放在 `run <tunnel-name>` 之前，避免 `cloudflared tunnel run` 把后续参数误判为第二个隧道名。
- 登录进程退出时保留最近 12 条脱敏输出；未生成 `cert.pem` 时把退出码和尾部日志写入错误卡片，不再只提示“登录进程已退出”。
- ingress 规则新增可选 `path` 字段，支持同域名按 `/admin`、`/api` 等路径分流；配置文件自动写入 `path` 规则并保留 404 兜底。
- DNS 路由支持为全部 ingress 规则批量添加；识别 `code: 1003`、A/CNAME 已存在等冲突，并提示先清理后台同名记录。
- 新增独立「校验配置」入口，保存后调用官方 `cloudflared tunnel ingress validate`；本地页面显示服务状态、重启/重载入口和事件查看器排查提示。
- 诊断提示补充 QUIC/UDP 7844 拦截后切换 HTTP2、本地源站不可达、DNS 记录冲突等常见原因。
- 侧栏改名按钮改为紧凑图标按钮，英文窄卡片下不再越界；双语语言包补齐到 310 个对等 key。
- 版本资源更新为 2.2.3.0。

### v2.2.1

- Token 普通启动链路不再使用 `--token` 命令行参数，改为通过 `TUNNEL_TOKEN` 环境变量传递；日志与错误摘要默认脱敏 JWT/Base64 长串。
- 启动子进程同时采集 stdout 与 stderr；非 JSON 纯文本行也会进入日志面板，不再静默丢弃。
- 本地托管启动前预检隧道名、UUID、`cert.pem`、凭据 JSON、凭据可读性/格式和至少一条 ingress 规则；界面显示已定位的凭据路径或缺失警告。
- 隧道列表解析先尝试 JSON，再回退表格；兼容 UUID 在第一列或第二列，跳过表头、分隔线和空行；解析为空时返回脱敏后的原始 CLI 尾部输出。
- 创建隧道成功后自动刷新列表；异常退出后自动展开日志、切到当前配置，并聚合最近 12 条脱敏日志，附加边缘网络/本地源站排查提示。
- 版本资源更新为 2.2.1.0。

### v2.2.0

- 新增简体中文 / English 双语界面，仍为单文件 EXE。
- 侧栏左上角新增地球图标语言按钮，位于版本号左侧；主按钮一键中英切换，箭头菜单支持跟随系统或指定语言。
- 切换语言即时更新界面、窗口标题和托盘提示，不重启正在运行的隧道。
- 语言选择写入 `config.json`；旧配置没有 `language` 字段时按 `auto` 加载。
- 新增 `README.en.md`、`docs/i18n.md`、`scripts/check-i18n.py` 和英文界面截图。
- 版本资源更新为 2.2.0.0。

完整说明见 [Release v2.2.4](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.2.4)。

### v2.1.1

- 首次启动默认深色，设置页复选框在深色下清晰可见。
- ingress 域名/本地服务输入框改为响应式，窄窗口不再被压窄。
- 删除配置、删除 ingress、删除远程隧道、清空日志、卸载服务、运行中退出均加二次确认。
- 关于页增加 GitHub 仓库、Releases、Issues 链接。
- 版本资源更新为 2.1.1.0。

完整说明见 [Release v2.1.1](https://github.com/loongsg/cf-tunnel-gui/releases/tag/v2.1.1)。

## 已知限制

- v2.2.6 已完成 i18n 对等检查（350 个 key）、Windows GNU 目标 `cargo check`、40 个单元测试（Wine 运行通过，含新增的 `sc qc` 解析、`sc start` 错误码识别、路径绝对化用例）、release EXE 交叉编译，以及在云环境 Wine 6.0.3 + 虚拟显示器中的界面冒烟：本地托管页服务卡片、服务诊断按钮、安装确认框、托盘唤回与退出路径、直接调用 `--service-install-local` 观察 systemprofile 目录落盘与 config.yml 内容；未在该环境连接真实 Cloudflare 账号、cloudflared 或公网源站；Wine 也没有 `sc.exe`/SCM，无法复现真实的「错误 2」，该项由实机复测确认。
- Windows 原生托盘图标交互、UAC 提权、真实服务安装与启动、DPAPI 跨用户、高 DPI 多屏、真实 Cloudflare 账号连通和长时稳定性仍需实机回归；Wine 无法复现系统托盘。
- 官方 `cloudflared service install` 按设计会把远程隧道运行参数写入 Windows 服务配置；本面板普通启动链路已改为环境变量传 Token，但服务安装路径仍受官方命令形态限制，不能把该持久化配置中的 Token 完全移除。
- 当前只提供简体中文和英语；繁体中文、日语、韩语、俄语、阿拉伯语尚未提供语言包/RTL 布局。
- 本地托管模式依赖 Cloudflare 账号与域名权限，未登录时只能使用快速隧道。

## 许可证

代码使用 MIT License，见 [LICENSE](LICENSE)。内置的中文字体子集来自 Noto Sans SC，遵循 SIL Open Font License 1.1，见 [assets/LICENSE-NOTO.txt](assets/LICENSE-NOTO.txt)。
