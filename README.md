# Rainbow Super Tool

跨平台系统工具箱：**GUI（egui） + CLI（`rbt`，menuconfig 风格 TUI） + 插件宿主**。
核心不内置功能，功能都来自插件；`system-info` 是随安装包附带的默认插件。
CLI 可独立安装、独立运行，不依赖 GUI。

| 组件 | 二进制 | 说明 |
|---|---|---|
| 核心库 | `crates/rainbow-core` | 插件宿主（外部进程 + stdio JSON-RPC）、操作日志、二次确认、更新检查、路径/设置 |
| CLI | `rbt`（`crates/rainbow-cli`） | 无参数进 menuconfig 风格 TUI；子命令 `sysinfo / plugin / log / update / version / about` |
| GUI | `rainbow-super-tool`（`crates/rainbow-gui`） | 系统信息 / 插件 / 更新 / 操作日志 / 关于 五个页面，默认英文可切中文 |
| 默认插件 | `rainbow-plugin-system-info`（`plugins/system-info`） | 硬件参数、GPU、温度/RAM/磁盘、系统信息、网络信息，top 式动态刷新 |
| 默认插件 | `rainbow-plugin-stress-test`（`plugins/stress-test`） | 压力测试：可选 CPU / GPU / 磁盘 / 内存，强度与时长可调，实时用量、温度、磁盘吞吐、OS 延迟曲线 |

## 安装

GitHub Release 页：<https://github.com/1225297600/rainbow-super-tool/releases>

- **Linux（.deb）**：`sudo apt install ./rainbow-super-tool_0.2.1_amd64.deb`
  - 安装后：`rbt`（命令行）、`rainbow-super-tool`（GUI，应用菜单里也有）
  - 只想要 CLI：解压 `rainbow-super-tool-0.2.1-linux-x64.tar.gz`，把 `rbt` 拷到 `PATH`，`plugins/system-info.rbtp` 与 `plugins/stress-test.rbtp` 放在 `rbt` 同目录的 `plugins/` 下（或 `/usr/lib/rainbow-super-tool/plugins/`）
- **Windows（安装包）**：运行 `rainbow-super-tool-0.2.1-win-x64-setup.exe`（NSIS，需管理员安装到 Program Files）
  - 安装完成页显示字符画 logo、版本与作者；开始菜单有 GUI 与 `rbt (CLI)` 快捷方式
  - 便携版：`rainbow-super-tool-0.2.1-win-x64.zip`
  - GNU 产物未签名，首次运行 SmartScreen 会提示「未知发布者」

首次启动会把随包的默认插件（`system-info.rbtp`、`stress-test.rbtp`）解到数据目录并记审计日志；之后可以卸载它们，不会自动重装（可再从插件索引装回）。

## CLI 用法

```
rbt                              # menuconfig 风格交互界面
rbt version                      # 版本 + 作者 + 彩虹字符画 R
rbt sysinfo [--once|--watch] [--interval MS] [--json]
rbt plugin list [--json]
rbt plugin install <id> --yes
rbt plugin uninstall <id> --confirm <id>     # 破坏性操作：确认词必须等于插件 id
rbt plugin run <id> [--json]
rbt plugin action <id> <action> [--arg '<json>'] [--yes]
rbt plugin action stress-test start --targets cpu,mem --intensity 30 --duration 60 --yes
                                 # 启动压力测试并跟打印实时曲线，时长到或 Ctrl-C 结束
rbt plugin action stress-test stop
rbt log [--tail N] [--json]
rbt update check [--json]
rbt update download --yes
rbt update apply --confirm INSTALL           # 预留：v0.1 只提示运行安装包
```

语言：默认英文，`RBST_LANG=zh` 或界面里按 `L` / 点 `中文` 切换（不落盘）。

## GUI

- 顶部：插件 / 更新 / 操作日志 / 关于 + 右上角 `English | 中文`（系统信息不再单独占一个页签，从插件页「打开」进入）
- 系统信息页（插件页打开 system-info）：刷新间隔（0.5/1/2/5 s）、暂停、立即刷新；RAM/Swap/磁盘用进度条；GPU 段显示型号/驱动/显存/占用/温度
- 压力测试页（插件页「打开」stress-test）：勾选 CPU / GPU / 磁盘 / 内存、强度滑块（10–100%）、时长（30/60/120/300 s 或不限），开始需确认弹窗；固定每 1 s 自动采样，没有刷新/暂停控件；运行时以折线图显示用量、温度、磁盘吞吐、OS 延迟曲线
- 插件页：已安装列表（卸载需输入插件 id 确认，卸载后弹窗提示重启程序）、索引列表（安装需确认）
- 更新页：当前版本、检查更新、下载更新（确认）、应用更新（预留，确认词 `INSTALL`）
- 底部：状态行 + 最近 3 条操作日志；「操作日志」页可看全部
- 「关于」页显示彩虹字符画 logo、版本、作者 `zzl+why`、数据目录（logo 只出现在这类特殊位置，其它功能页不引用）

## 插件体系（方案 B）

插件是**独立可执行文件** + `plugin.toml` 清单 + **stdio 逐行 JSON-RPC**，与 Rust ABI 无关，跨平台、跨语言。

```
plugins/<id>/plugin.toml
plugins/<id>/bin/<exe>
```

`plugin.toml`：

```toml
id = "system-info"
name = "System Info"
version = "0.2.1"
description = "..."
protocol = 1                     # 必须等于宿主的 protocol（1），否则拒绝加载
exec = "bin/rainbow-plugin-system-info"   # Windows 自动补 .exe
kind = "view"
default = true                   # 随安装包附带的默认插件
```

协议（stdin/stdout 各一行 JSON）：

```
-> {"id":1,"method":"describe","params":{}}
-> {"id":2,"method":"poll","params":{"lang":"en","toolbox_version":"0.2.1","data_dir":"...","installed_plugins":1}}
-> {"id":3,"method":"action","params":{"name":"start","arg":{"targets":["cpu"],"intensity":30,"duration_s":60}}}   # 插件自定义动作
-> {"id":4,"method":"shutdown","params":{}}
<- {"id":2,"ok":true,"result":{ "title":"System Info", "sections":[...], "charts":[{"title":"Usage","unit":"%","series":[{"name":"CPU %","points":[12.5,34.0],"color":"#32ade6"}]}] }}
<- {"id":2,"ok":false,"error":"..."}
```

宿主把 `View`（sections → rows / meters，外加可选的 `charts` 历史曲线：`series[].points` 为最近 120 个采样）交给 CLI 和 GUI 各自渲染，插件不画任何界面。CLI 把曲线画成字符迷你图（`▁▂▃▄▅▆▇█`），GUI 画成折线图。

## 压力测试插件（stress-test）

- 目标可选：CPU（按物理/逻辑核数起线程，按强度占空比）、内存（按强度分配并循环读写，上限 25% 可用内存）、磁盘（在 `<数据目录>/cache/stress-test.bin` 写+fsync+读，停止即删）、GPU（优先 `python3 + torch.cuda` 跑 matmul 循环，其次 `gpu_burn`；都没有时只监控并明确提示）
- 强度 10–100%（默认 30%），时长 30/60/120/300 s 或不限（默认 60 s）
- 曲线：用量（CPU/RAM/GPU %）、温度（CPU/GPU °C）、磁盘吞吐（MiB/s）、OS 延迟（µs，`sleep 5ms` 漂移 + 写 syscall 往返，压测期间看调度抖动）
- 启动是简单确认（`stress.start`），停止无需确认；`rbt plugin action stress-test start --yes ...` 会保持进程并滚动打印曲线直到时长结束
- 参数：`--targets cpu,gpu,disk,mem --intensity 30 --duration 60 --yes`

插件包 `.rbtp` = zip（根目录 `plugin.toml` + `bin/<exe>`），安装时校验 sha256，解压拒绝路径穿越。
索引 `plugins-index.json`（发布在 Release 资产上，默认地址 `.../releases/latest/download/plugins-index.json`）按平台区分：

```json
{"plugins":[{"id":"system-info","name":"System Info","version":"0.2.1","description":"...",
  "url":"https://github.com/1225297600/rainbow-super-tool/releases/download/v0.2.1/system-info-0.2.1-linux-x64.rbtp",
  "sha256":"...","protocol":1,"platform":"linux-x64"}]}
```

## 操作日志与二次确认

- 日志：`<数据目录>/logs/audit-YYYY-MM-DD.jsonl`，字段 `ts/actor/action/target/result/detail`；所有安装/卸载/下载/拒绝/取消都记一条
- 数据目录：Linux `$XDG_DATA_HOME/rainbow-super-tool`（默认 `~/.local/share/rainbow-super-tool`），Windows `%APPDATA%\rainbow-super-tool`；可用 `RBST_DATA_DIR` 覆盖
- 破坏性操作分级（`crates/rainbow-core/src/confirm.rs` 是唯一策略表）：

| 操作 | 级别 | 交互（CLI TUI / GUI） | 非交互 CLI |
|---|---|---|---|
| plugin.install / plugin.update / update.download / stress.start | 简单确认 | y / N 或 确认/取消 | `--yes` |
| plugin.uninstall | 输入确认词 | 输入插件 id | `--confirm <id>` |
| update.install | 输入确认词 | 输入 `INSTALL` | `--confirm INSTALL` |
| cache.purge / config.reset | 输入确认词 | 输入 `PURGE` / `RESET` | `--confirm <词>` |

裸 `--yes` 不能通过输入确认词级别的操作。

## 更新设计

- 更新源：`https://github.com/1225297600/rainbow-super-tool/releases/latest/download/update.json`（可用 `RBST_UPDATE_URL` 覆盖）
- `update.json` 列出版本、说明、各平台安装包 URL 与 sha256
- `rbt update check` / GUI 更新页检查；`download` 下载到 `<数据目录>/cache/downloads/` 并校验 sha256；`apply` 是预留接口（自替换未做，只提示手动运行安装包）

## 网络与代理

程序访问 GitHub 的更新源 / 插件索引 / 插件包时，按以下顺序找代理：`RBST_PROXY` > `HTTPS_PROXY` > `https_proxy` > `ALL_PROXY` > `HTTP_PROXY`；也可以在 `<数据目录>/settings.toml` 里写一行（桌面菜单启动的 GUI 没有 shell 环境变量，用这个）：

```toml
proxy = "http://127.0.0.1:7897"
```

连不上时（Linux 下读超时会显示 `Resource temporarily unavailable (os error 11)`）会重试一次并打印带提示的错误：
`network timeout/unreachable ... hint: ... set a proxy ... Endpoints can be overridden with RBST_INDEX_URL / RBST_UPDATE_URL`。

## 构建与打包

```bash
cargo test --workspace
cargo run -p rainbow-gui                                # 开发运行 GUI
RBST_BUNDLED_DIR=$PWD/target/bundled cargo run -p rainbow-cli -- sysinfo

# 一键打包（Linux + Windows 交叉编译，产物落 release/v<ver>/）
bash scripts/build-all.sh 0.2.1
bash scripts/build-all.sh --only linux 0.2.1

# 上传到 GitHub Release 页（读取 ~/.git-credentials，创建 tag/release 并上传资产）
TAG_PUSH=1 bash scripts/publish-release.sh 0.2.1
```

要求：Linux 主机 + rust（含 `x86_64-pc-windows-gnu` 目标）+ `mingw-w64` + `nsis`（makensis）+ `dpkg-deb`。
打包脚本：`scripts/package-linux.sh`（tar.gz + deb）、`scripts/package-win.sh`（zip + NSIS setup.exe）、
`scripts/package-plugin.sh`（插件 `.rbtp`）、`scripts/gen-release-meta.py`（`update.json` / `SHA256SUMS` / `plugins/index.json`）。
`release/` 不进 git（见 `.gitignore`），历史版本只放在 GitHub Release 页。

## 品牌资源

`scripts/gen-logo.py` 是唯一来源：字符画（只用 `z/z/l/+/w/h/y`，45° 彩虹条纹 `(行+列)%7`）生成
`assets/branding/logo.txt`、`rainbow.ico`（16–256 多尺寸）、`rainbow-256.png`。
