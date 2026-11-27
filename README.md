# Cloudflare Tunnel 控制面板

一个面向 Windows 的 Cloudflare Tunnel 图形面板：调用 Cloudflare 官方 `cloudflared.exe`，把快速隧道、Token 命名隧道和本地托管隧道的常用操作收进一个 6 MB 的单文件 EXE。

> 非 Cloudflare 官方项目。程序只负责拼装参数、启动/停止 `cloudflared.exe` 并展示状态，流量走 Cloudflare 官方隧道网络。

## 截图

浅色主题：

![浅色主界面](docs/screenshots/main-light.png)

深色主题：

![深色主界面](docs/screenshots/main-dark.png)

深色设置页（默认主题）：

![深色设置页](docs/screenshots/settings-dark.png)

入口规则（ingress）：

![入口规则](docs/screenshots/ingress.png)

关于页：

![关于页](docs/screenshots/about.png)

## 功能

- **三种模式**
  - 快速隧道：一条命令拿到 `*.trycloudflare.com` 临时地址，适合临时演示。
  - Token 命名隧道：粘贴 Cloudflare 控制台给的 Tunnel Token，后台常驻固定域名。
  - 本地托管隧道：浏览器授权登录 Cloudflare，创建/选择隧道、维护 ingress、绑定 DNS 路由，再由本地 `cloudflared` 运行。
- **多配置**：左侧可建多条配置；每个配置有独立进程、日志、metrics 端口和公网地址，可同时运行不同的隧道。
- **配置隔离**：同一命名隧道/同一 Token 不允许在另一个配置里重复启动，避免同一条隧道跑出两个连接器。
- **便携存储**：默认把 `config.json`、`logs/`、`profiles/` 写在 EXE 同目录；整个目录复制走即可换机继续用。
- **路径记忆**：记住手动选择的 `cloudflared.exe`；路径失效时回退到 EXE 同目录并提示。
- **托盘与启动项**：关闭可最小化到托盘；支持开机自启、启动后自动运行上次隧道。
- **服务模式**：调用官方 `cloudflared service install/uninstall`，通过 UAC 提权执行。
- **日志**：按配置/级别过滤、搜索、暂停滚动、导出；默认对邮箱和 Token 做脱敏。
- **界面**：默认深色主题、明/暗/跟随系统、公网地址一键复制/打开、二维码、单实例运行。
- **防误删**：删除配置、删除 ingress 规则、删除远程隧道、清空日志、卸载服务、运行中退出都有二次确认；只剩一个配置时禁止删除。
- **关于页**：内置 GitHub 仓库、Releases、Issues 链接和一键复制仓库地址。

## 下载与使用

1. 到 [Releases](https://github.com/loongsg/cf-tunnel-gui/releases/latest) 下载 `CloudflareTunnelPanel-v2.1.1.exe`。
2. 把 EXE 放到一个**可写目录**（不要放 `Program Files`）。
3. 首次启动后，在「设置 → cloudflared 运行文件」点「一键下载官方 cloudflared」，或点「选择…」指定已有的 `cloudflared.exe`。也可以直接把 `cloudflared.exe` 放在 EXE 同目录，程序会自动检测。
4. 选择模式、填写参数，点右上角「启动隧道」。

> EXE 约 6 MB，`cloudflared.exe` 约 53 MB，两者独立。程序不会把 cloudflared 打进 EXE。

### 快速隧道

「本地服务」填 `http://localhost:8000` 或 `8000`，启动后会在「公网地址」显示临时 URL 和二维码。临时地址每次重启都会变化，只适合测试与演示。

### Token 命名隧道

在 Cloudflare Zero Trust 控制台创建隧道，复制 Tunnel Token 粘贴进来。Token 使用 Windows DPAPI 加密后保存在配置里，**换电脑或换用户账户后需要重新粘贴**。

### 本地托管隧道

1. 「Cloudflare 账号授权」→「浏览器授权登录」，按提示完成登录。
2. 「命名隧道」里刷新列表，选择已有隧道或新建。
3. 配置 ingress（域名 → 本地服务），需要时点「为第一条规则加 DNS 路由」。
4. 启动隧道。

## 配置与数据

默认便携模式（EXE 同目录）：

```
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

> 仓库只保留 1.6 MB 的中文字体子集 `assets/ui-subset.otf`，不包含 16 MB 的全量 Noto Sans SC。若需重新生成子集，下载全量字体后用 `fontTools` 的 `pyftsubset` 按界面用字重新裁剪即可。

## v2.1.1 更新

- 首次启动默认深色，不再跟随系统落进浅色主题；已保存的主题设置不强制迁移。
- 重做复选框与输入框边框：深色卡片上「开机自启 / 启动后自动运行 / 跳过证书校验」等控件有明确亮边和选中态。
- ingress 改为响应式布局：宽窗口时域名与本地服务分列并保证最小宽度，窄窗口自动换行，不再被压成 `app.e` / `http://`。
- 所有删除类操作加确认弹窗，Esc 可取消，危险动作使用红色确认按钮。
- 关于页增加 GitHub 仓库 / Releases / Issues 链接与复制仓库地址按钮。
- 版本资源更新为 2.1.1.0。

## 已知限制

- 发布版在 Linux/Wine 下完成了启动、主题切换、配置落盘、便携目录、双实例并行和重命名的验证；Windows 原生托盘、UAC、服务、DPAPI 跨用户、高 DPI 多屏尚未在实机回归。
- Wine 没有 Windows DNS 解析，真实隧道连通性需在 Windows 上验证。
- 本地托管模式依赖 Cloudflare 账号与域名权限，未登录时只能使用快速隧道。

## 许可证

代码使用 MIT License，见 [LICENSE](LICENSE)。内置的中文字体子集来自 Noto Sans SC，遵循 SIL Open Font License 1.1，见 [assets/LICENSE-NOTO.txt](assets/LICENSE-NOTO.txt)。
