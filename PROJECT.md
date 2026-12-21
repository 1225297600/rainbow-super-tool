# PROJECT.md — Rainbow Super Tool 工程事实

## 仓库

- 远端：`https://github.com/1225297600/rainbow-super-tool`（默认分支 `main`）
- 版本 0.1.0；workspace members：`crates/rainbow-core`、`crates/rainbow-cli`（bin `rbt`）、`crates/rainbow-gui`（bin `rainbow-super-tool`）、`plugins/system-info`（bin `rainbow-plugin-system-info`）
- 本机交叉编译 Windows：`.cargo/config.toml` 用 mingw-w64 + `x86_64-pc-windows-gnu`，`-static -static-libgcc` 必加；GUI 的 `build.rs` 用 `x86_64-w64-mingw32-windres` 把 `assets/branding/rainbow.ico` 嵌进 exe。

## 硬约束（需求口径）

1. CLI 不能依赖 GUI：`cargo tree -p rainbow-cli | grep -c eframe` 必须为 0。
2. 功能都是插件（方案 B：外部进程 + stdio JSON-RPC）；`system-info` 与 `stress-test` 是默认插件，随安装包附带，首次启动由 `plugin::manager::ensure_bundled` 解包到数据目录；卸载后记在 `state.json.removed`，不会再自动装回。
3. 默认语言英文；界面里手动切换语言时写一次 `<data>/settings.toml` 的 `lang = "zh"|"en"`，下次启动 `Settings::apply_lang()` 沿用；`RBST_LANG=zh|en` 只覆盖当次运行、不落盘（`settings::resolve_lang` 有单测）。
4. Logo 只在特殊位置出现：`rbt version`/`about`、CLI TUI About 页、GUI About 页、Windows NSIS 安装完成页。系统信息等功能页不显示 logo。唯一来源 `scripts/gen-logo.py` → `assets/branding/*`。
5. 破坏性操作必须二次确认，策略表唯一源 `crates/rainbow-core/src/confirm.rs`；带确认词的操作（uninstall=插件 id、update.install=INSTALL、cache.purge=PURGE、config.reset=RESET）裸 `--yes` 不通过。
6. 审计日志 JSONL 落 `<data>/logs/audit-YYYY-MM-DD.jsonl`，GUI 底部面板、日志页、`rbt log` 读同一份。
7. 文档分工：根 `README.md` 只做产品介绍（功能、截图、安装、用法、FAQ），**不写「方案 A/B」、JSON-RPC/协议、品牌/logo 生成脚本等内部设计**——那些只进 `PROJECT.md` / `docs/plugin-development.md`；每个插件在自己目录下有 `README.md` 做详细介绍（功能、截图、参数、FAQ），主 README 的功能表链接到它们；截图放 `docs/images/`（打包时随 README 进安装包）。插件开发指南：`docs/plugin-development.md` + Hermes skill `rainbow-plugin-dev`。

## 路径

- `data_dir()`：`RBST_DATA_DIR` > Windows `%APPDATA%\rainbow-super-tool` > `$XDG_DATA_HOME/rainbow-super-tool` > `~/.local/share/rainbow-super-tool`
- 插件目录 `<data>/plugins/<id>/{plugin.toml,bin/<exe>}`；`state.json` 记录 `seeded`/`removed`
- 内置插件包查找顺序（`paths::bundled_dirs`）：`RBST_BUNDLED_DIR` > exe 同目录 `plugins/` > `../lib/rainbow-super-tool/plugins` > `../share/rainbow-super-tool/plugins` > debug 构建加 `target/bundled`
- 默认更新源 `.../releases/latest/download/update.json`、插件索引 `.../releases/latest/download/plugins-index.json`（仓库 `plugins/index.json` 是副本，由 `gen-release-meta.py` 同时写），分别可用 `RBST_UPDATE_URL` / `RBST_INDEX_URL` 覆盖
- **代理**：ureq 2 的 `try_proxy_from_env` 在未开 `proxy-from-env` feature 时默认关闭 → `net::get_bytes` 自己按 `RBST_PROXY` > `HTTPS_PROXY` > `ALL_PROXY` > `HTTP_PROXY` 选代理并 `AgentBuilder::proxy(Proxy::new)` 显式传入；`settings.toml` 的 `proxy` 字段在 CLI/GUI 启动时由 `Settings::apply_proxy_env()` 写入 `RBST_PROXY`。0.1.0 曾因此直连 GitHub 超时（Linux 读超时报 `Resource temporarily unavailable (os error 11)`），0.1.1 修复：连接 10s / 读 30s / 写 10s，瞬时错误重试一次，错误信息带代理提示
- GUI 启动页可用 `RBST_PAGE=plugins|stress|sysinfo|update|logs|about` 预设（默认 plugins；sysinfo/stress 打开对应插件视图，截图/排障用）；字体覆盖 `RBST_FONT`

## 插件协议要点

- 行分隔 JSON：`{"id":N,"method":"describe|poll|action|shutdown","params":{...}}` → `{"id":N,"ok":true,"result":...}` / `{"id":N,"ok":false,"error":"..."}`
- `poll` 返回 `rainbow_core::view::View`（title + sections[{title, rows[label,value,note], meters[label,value,total,unit,text]}] + 可选 `charts[{title, unit, series[{name, points, color}]}]`，points 是最近 120 个采样，`Series::push_capped`/`sparkline` 提供环形缓冲与字符迷你图）；宿主在 params 里带 `lang/toolbox_version/data_dir/installed_plugins`
- `action`：`params.name` + `params.arg`，插件自定义（stress-test 支持 `start {targets[], intensity, duration_s}` / `stop` / `status`）；CLI `rbt plugin action <id> <name> [--arg json] [--yes]` 或 `--targets/--intensity/--duration`；`start` 成功后 CLI 保持进程滚动打印视图直到停止；GUI 走 `Cmd::PluginAction` + `Msg::ActionResult`
- GUI 插件窗口：主窗口（Plugins / Update / Logs / About）不再有独立 System Info 页签；插件从插件页「打开」→ **独立的原生窗口**（`ctx.show_viewport_immediate(ViewportId::from_hash_of(("rbt-plugin", id)), ...)`，960x760，可同时开多个）；`App.windows: Vec<PluginWindow>`，confirm 弹窗按 `ConfirmState.window` 画在触发它的那个窗口里（`confirm_ui` 自由函数），`plugin_windows()` 里先 `std::mem::take(&mut self.windows)` 再逐个渲染，动作收集到 `WinAction` 关窗后统一 apply；`RBST_PAGE=stress|sysinfo` 启动即开对应插件窗口
- GUI worker：多订阅 `subs: HashMap<id, Sub>`，`Cmd::Subscribe/Unsubscribe/PollNow(Option<id>)`，`Msg::View(id, result)`；所有网络操作（RefreshIndex / InstallPlugin / CheckUpdate / DownloadUpdate）放 detached thread 用 clone 的 `Sender<Msg>` 回传，worker 主循环只做本地命令与轮询（解决「打开插件正在采集要等很久 / 卸载卡住」：以前单线程被 GitHub 请求阻塞）；卸载前先 `shutdown_sub` 停进程再删目录（Windows exe 占用）
- GUI 字体：`fonts::apply_text_styles` 设 Heading 26 / Body 17 / Monospace 15 / Button 16.5 / Small 14；app.rs 里内联字号同步放大（section 标题 18、note 13、图表高 160、进度条 260x16）
- 更新下载：`net::get_bytes_with_progress` 流式分块 + 进度回调；`update::download_with_progress` 向上报 `(done, total)`。CLI `rbt update download` 打印百分比；TUI 更新页把 check/download 放后台线程（`UpdateJobMsg` channel，150 ms 唤醒，画进度条）不再阻塞 event loop；GUI worker 发 `Msg::UpdateProgress`，Update 页显示百分比+进度条、状态栏同步。以前 TUI 在 event loop 里同步联网（无代理时直连 GitHub 超时+重试 ~1 分钟且界面无任何变化）看起来像卡死
- `stress_running(view)` 同时匹配 label `State`/`状态` 与 value 前缀 `running`/包含 `运行中`（本地化状态曾导致中文界面 Stop 按钮灰掉）
- 拆分安装包：`package-linux.sh` 出 `rainbow-super-tool_<v>_amd64.deb` + `rbt_<v>_amd64.deb`（CLI deb 只依赖 libc6/libgcc-s1）和两个 tar.gz；`package-win.sh` 出 GUI zip + setup.exe 与 `rbt-<v>-win-x64.zip`（NSIS 不再带 rbt.exe/快捷方式）；每个包各自带 plugins + docs；`gen-release-meta.py` 的 update.json 里 GUI 资产 platform=`linux-x64`/`windows-x64`，CLI 资产=`linux-x64-cli`/`windows-x64-cli`（update check 取精确匹配，不会选到 CLI 包）；`[profile.release]` 加 `codegen-units = 1`、`panic = "abort"` 压 CLI 体积
- 卸载插件后：GUI 弹「需要重启」模态窗（`Msg::Uninstalled` 刷新已安装列表、若正在看该插件则退回插件页并清空订阅），CLI TUI 状态行与 `rbt plugin uninstall` 输出都带「请重启程序使卸载生效」
- 插件进程按 `(plugin_id)` 常驻，宿主每次 poll 复用；`PluginProc::spawn` 校验 `protocol == 1`
- 插件索引条目带 `platform`（`linux-x64`/`windows-x64`/`any`），安装时优先匹配本平台；**所有页面渲染与选择必须用同一份 `plugin::index::platform_entries(&entries)`（按本平台过滤并按 id 去重，精确平台优先于 any）**——0.3.0 的 CLI TUI Index 页渲染了全平台 4 行而选择逻辑只索引过滤后的 2 行，导致光标错位、system-info 选不中；0.3.2 修复并加单测
- 插件包 `.rbtp` 是 zip：根 `plugin.toml` + `bin/<exe>`；解包用 `enclosed_name()` 拒路径穿越，`bin/` 下强制 0755
- 新增插件：在 `plugins/<id>/` 建 crate（依赖 `rainbow-core` 用 `plugin::sdk::{serve, Handler}`），写 `plugin.toml`，`scripts/build-all.sh` 或 `scripts/package-plugin.sh <id> <crate-dir> <bin-name> <host|x86_64-pc-windows-gnu> <out-dir>` 出包

## 系统信息插件

- 静态：架构、CPU 型号、物理/逻辑核、核心类型（Linux：`/sys/devices/cpu_core/cpus` + `cpu_atom/cpus` 按 `(package, core_id)` 去物理核；否则按 `cpu_capacity` 分组 big.LITTLE；Windows 暂报 unknown）、频率、缓存、主板/BIOS（Linux `/sys/class/dmi/id`，Windows `reg query HKLM\HARDWARE\DESCRIPTION\System\BIOS` 启动时一次）
- 动态：CPU 使用率、温度（聚合 Package/NVMe/acpitz）、RAM/Swap/Disk meters、负载、uptime、网卡 IP/MAC/速率（sysinfo `Networks`；`received()/transmitted()` 是每轮增量，按 poll 间隔换算 /s）
- OS 名称用 `/etc/os-release` PRETTY_NAME（sysinfo 的 long_os_version 顺序是反的）
- GPU 段（`plugins/system-info/src/gpu.rs`）：Linux 优先 `nvidia-smi --query-gpu=name,driver_version,memory.total,memory.used,utilization.gpu,temperature.gpu`；否则读 `/sys/class/drm/card*/device`（vendor/device id + `lspci -D` 取型号名，AMD `gpu_busy_percent`/`mem_info_vram_*`/hwmon `temp1_input`）；Windows `Get-CimInstance Win32_VideoController`（静态、缓存）+ `nvidia-smi.exe` 动态。都没有时报 `none detected` 不报错
- `rainbow-plugin-system-info --once` 可直接看一次输出（调试用）

## 压力测试插件（stress-test）

- 状态机：`stopped → running → stopped`；`stop` 幂等；`duration_s=0` 表示不限时，`poll` 里到点自动 `stop()`；进程退出（stdin 关闭）`Drop` 也会停并删临时文件
- 工人（`load.rs`）：CPU（`cpus().len()` 个线程，20 ms 窗口按强度占空比跑浮点，强度=整体 CPU%）、内存（`min(1GiB×强度/30, 可用/4)` 循环写读，上限可用 25%）、磁盘（`<data>/cache/stress-test.bin`，`min(256MiB×强度/30, 2GiB)` 写+每 16 MiB fsync+读回，按秒计 MiB/s）、OS 延迟探针（`sleep 5ms` 漂移 + 写 `/dev/null`/`NUL` 的 syscall 往返，取窗口内最大值，µs）；共享 `Shared{stop, disk_bytes, lat_max_us}`
- GPU（`gpu.rs`）：监控 `nvidia-smi`；加压先试 `python3`/`python` 能 `import torch; torch.cuda.is_available()` 就起子进程跑 matmul 循环（强度决定矩阵边长 1024–3024、duty cycle），否则 `gpu_burn`，都没有返回明确错误（只监控）
- 曲线 4 张：Usage（CPU%/RAM%/GPU%）、Temperature（CPU/GPU °C）、Disk throughput（MiB/s）、OS latency（µs）；每轮 poll 采样一次进 120 点环；`start` 清空历史，`stop` 保留曲线供回看
- 审计/确认：`stress.start` 为简单确认（CLI TUI / GUI 弹窗 / `--yes`），`stress.stop` 无需确认；参数裁剪：强度 10–100、时长 10–7200 或 0、目标只认 cpu/gpu/disk/mem 且至少一个
- 实测（本机 i7-12700KF + RTX 4090）：CPU 30% → 整体 ~34%、OS 延迟峰值 ~4 ms；磁盘 30% → ~2.1 GB/s、停后无残留文件；GPU 30% → `python+torch.cuda` 模式，util 14%→47%、温度 43→49 °C，无残留进程；时长到自动停

## 测试与验证

**每次改动/发版前先跑完 `bash scripts/test_all.sh`**（只本地验证、不发布）：
`cargo fmt --check` → `cargo test --workspace` → 构建 debug + 打包插件 → `test_tui.py` → `test_gui.sh` →（有 `release/v*` 时）`smoke_packages.sh`。

- `scripts/testlib.py`：本地 fixture HTTP 服务（索引/更新源/假安装包，含错误 sha、慢响应、流式进度）+ `TuiSession` 伪终端驱动（按帧断言）
- `scripts/test_tui.py`：CLI/TUI/网络回归 35 项——索引页平台去重与光标对齐、TUI 安装、更新检查/下载进度与 sha 校验、中文压测启停、中英文切换落盘与 `RBST_LANG` 覆盖、断网快速失败与代理提示、慢源等待、错 sha 拒绝、CLI 安装
- `scripts/test_gui.sh`（xvfb-run + python3-xlib/XTEST）：11 项——主窗口启动、插件独立窗口与进程生命周期、可同时开两个窗口、关闭窗口停进程、切换中文落盘与下次启动中文
- `scripts/smoke_packages.sh [ver]`：26 项——拆包后 CLI/GUI deb、tar.gz、win zip、setup 布局与 `rbt` 可执行性（英/中）、update.json 资产平台、SHA256SUMS 全量校验
- 单测：`cargo test --workspace`（core 24 项含 `platform_entries` 去重、`is_running_state` 中英双语、`resolve_lang` 优先级、更新进度格式；GUI 字体 1；stress 插件 1）
- 手工/历史验证方法（保留）：
- CLI TUI 验法：`printf ' '; sleep; printf 'q' | script -q -c "stty rows 45 cols 130; ./target/debug/rbt" /tmp/x.log`（`\r` 经 script 管道不可靠，用空格/回车真终端）
- GUI 截图：`xvfb-run -a --server-args="-screen 0 1400x900x24" bash -c './target/debug/rainbow-super-tool & sleep 4; import -window root /tmp/x.png; kill $!'`，配 `RBST_DATA_DIR`/`RBST_BUNDLED_DIR`/`RBST_PAGE`。自动化点击/输入用 python3 + Xlib XTEST（`/tmp/rbt-click.py`、`/tmp/rbt-type.py`，输入前必须先 `set_input_focus` 到窗口，否则按键不到）；测插件页卸载需设 `RBST_PROXY`，否则 worker 卡在索引网络请求上命令排队
- Windows 静态验：`file` 要 PE32+；`objdump -p | grep Subsystem` 对 GUI 是 Windows GUI；导入表不得含 `libgcc_s_seh-1.dll`/`libwinpthread-1.dll`

## 打包与发布

- `scripts/build-all.sh [ver]`：fmt check → test → 所有插件包（`PLUGIN_SPECS`：system-info、stress-test）→ linux/win 构建 → 打包 → 元数据。产物 `release/v<ver>/{linux,win,plugins}/`，`update.json`、`SHA256SUMS`；同时改写仓库 `plugins/index.json`（插件 id/名称/描述表在 `gen-release-meta.py` 的 `plugin_meta`，新插件要在这里加一行）
- `release/` 被 gitignore；历史版本只在 GitHub Release 页
- `scripts/publish-release.sh <ver>`：用 `~/.git-credentials` 的 github token 通过 API 建 release 并上传 `linux/*`、`win/*`、`plugins/*`、`update.json`、`SHA256SUMS`；`TAG_PUSH=1` 时先推 main 与 tag `v<ver>`
- 版本号唯一源：根 `Cargo.toml` 的 `version`；`plugin.toml`、deb、NSIS、文件名、update.json 都由此派生
