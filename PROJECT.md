# PROJECT.md — Rainbow Super Tool 工程事实

## 仓库

- 远端：`https://github.com/1225297600/rainbow-super-tool`（默认分支 `main`）
- 当前版本 0.4.1；workspace members：`crates/rainbow-core`、`crates/rainbow-cli`（bin `rbt`）、`crates/rainbow-gui`（bin `rainbow-super-tool`）、`plugins/system-info`（bin `rainbow-plugin-system-info`）、`plugins/stress-test`、`plugins/device-tree`、`plugins/boot-log`
- **只支持 Linux x64**：0.4.0 起取消 Windows 版本，源码里的 `cfg(windows)` / `.exe` / `%APPDATA%` / Win32/WMI/PowerShell 分支与 `build.rs`（ico 嵌入）、`package-win.sh`、NSIS 脚本全部删除

## 硬约束（需求口径）

1. CLI 不能依赖 GUI：`cargo tree -p rainbow-cli | grep -c eframe` 必须为 0。
2. 功能都是插件（方案 B：外部进程 + stdio 行 JSON-RPC，`protocol = 2`，**不兼容旧插件**：protocol 1 的插件目录/插件包一律忽略或拒绝）。**只有 `system-info` 是默认插件随安装包附带**；`stress-test`、`device-tree`、`boot-log` 只作为 Release 资产/索引包，用户从索引或本地 `.rbtp` 文件安装。
3. 默认语言英文；界面里手动切换语言时写 `<data>/settings.toml` 的 `lang = "zh"|"en"`，下次启动 `Settings::apply_lang()` 沿用；`RBST_LANG=zh|en` 只覆盖当次运行不落盘（`settings::resolve_lang` 单测）。
4. Logo 只在特殊位置出现：`rbt version`/`about`、CLI TUI About 页、GUI About 页。功能页不显示 logo。唯一来源 `scripts/gen-logo.py` → `assets/branding/*`。
5. 破坏性操作必须二次确认，策略表唯一源 `crates/rainbow-core/src/confirm.rs`；带确认词的操作（uninstall=插件 id、update.install=INSTALL、cache.purge=PURGE、config.reset=RESET）裸 `--yes` 不通过；`stress.start`、`plugin.install`（索引或文件）、`plugin.update`、`update.download` 为简单确认；通用 `plugin.action` 无需确认。
6. 审计日志 JSONL 落 `<data>/logs/audit-YYYY-MM-DD.jsonl`，GUI 底部面板、日志页、`rbt log` 读同一份。
7. 文档分工：根 `README.md` 只做产品介绍，不写「方案 A/B」、JSON-RPC/协议等内部设计；插件各自 `plugins/<id>/README.md`，根 README 功能表带编号链接过去；内部设计与测试口径进本文件；开发指南 `docs/plugin-development.md` + skill `rainbow-plugin-dev`。
8. **Release 页只保留当前版本**：发新版时删除 GitHub 上旧 Release 与对应 tag（本地 `release/` 旧版本目录也清掉）；发 Release 前先等用户确认。

## 路径

- `data_dir()`：`RBST_DATA_DIR` > `$XDG_DATA_HOME/rainbow-super-tool` > `~/.local/share/rainbow-super-tool`
- 插件目录 `<data>/plugins/<id>/{plugin.toml,bin/<exe>}`；`state.json` 只记 `removed`（用户显式卸载过的 id，不再自动装回）；设备树默认导出在 `<data>/exports/`
- 内置插件包查找（`paths::bundled_dirs`）：`RBST_BUNDLED_DIR` > exe 同目录 `plugins/` > `../lib/rainbow-super-tool/plugins` > `../share/rainbow-super-tool/plugins` > debug 构建加 `target/bundled`
- 默认更新源 `.../releases/latest/download/update.json`、插件索引 `.../releases/latest/download/plugins-index.json`（仓库 `plugins/index.json` 由 `gen-release-meta.py` 同时写），可用 `RBST_UPDATE_URL` / `RBST_INDEX_URL` 覆盖
- **代理**：`net::get_bytes` 自己按 `RBST_PROXY` > `HTTPS_PROXY` > `ALL_PROXY` > `HTTP_PROXY` 选代理并显式传给 ureq；`settings.toml` 的 `proxy` 由 `Settings::apply_proxy_env()` 写入 `RBST_PROXY`；连接 10s / 读 30s / 写 10s，瞬时错误重试一次，错误带代理提示
- GUI 启动页 `RBST_PAGE=plugins|stress|sysinfo|update|logs|about|device-tree|boot-log`（默认 plugins；插件 id 值会启动即打开对应插件窗口，测试用）；字体覆盖 `RBST_FONT`
- 设备树插件的测试/调试环境变量：`RBST_FDT_PATH`（fixture FDT blob 文件）、`RBST_DT_DIR`（fixture 实时树目录），优先于真实 `/sys/firmware/fdt`、`/proc/device-tree`

## 插件协议与宿主

- `rainbow_core::version::PROTOCOL = 2`；`PluginManifest::validate` 拒绝不匹配的 protocol；`manager::installed()` 跳过无法解析/协议不符的目录，`manager::incompatible()` 列出它们给 GUI 提示
- `ensure_bundled(actor)`：每次启动都检查 bundled 包；跳过 `removed` 里的 id；已安装同版本跳过；版本不同或旧协议残留时用随包版本替换（解决旧数据目录 0.3.x 插件不升级）
- `.rbtp` 严格布局：zip 只能含 `plugin.toml` 与 `bin/<exe>`（`inspect_archive` 在解压前逐条校验 `enclosed_name` 并拒绝其他条目）；解包临时目录 `.id.tmp` → 原子 rename；`bin/` 强制 0755
- 从文件安装：`manager::install_from_file(path, actor)`（≤64 MiB，仅校验包本身，无索引 sha）；CLI `rbt plugin install-file <path.rbtp> [--yes]`；TUI 插件页 `[ Install plugin from file… ]` 路径输入页（`Page::InstallFile`，注意输入页禁用 `L` 语言切换，否则路径里的字母 l 会被吞掉）；GUI 插件页「从文件安装」输入框 + 简单确认弹窗 → `Cmd::InstallPluginFile` detached thread
- 行分隔 JSON：`{"id":N,"method":"describe|poll|action|shutdown","params":{...}}` → `{"id":N,"ok":true,"result":...}` / `{"id":N,"ok":false,"error":"..."}`
- `poll` 返回 `View`：`title`、`sections[{title, rows[label,value,note], meters[label,value,total,unit,text]}]`、`charts[{title,unit,series[{name,points,color}]}]`（120 点环）、**0.4.0 新增** `items[{id,label,detail,selected}]`（可选择列表）、`actions[{id,label,key,input,prompt}]`（按钮/热键；`input` 非空或 `prompt=true` 表示路径输入框：TUI 对 `prompt=true` 先开文本输入提示、否则用预填值发 `{"path":...}`，GUI 可编辑）、`lines[String]`（等宽文本块，可含 ANSI SGR 真彩色，TUI 直接透传、GUI 解析为着色文本、`plain_text()` 剥掉；helper `rainbow_core::ansi::{strip_ansi,parse_ansi}`）。宿主 params：`lang/toolbox_version/data_dir/installed_plugins`
- 通用 action 约定：`select` 带 `{"item": id}`；插件自定义动作（如 `export`/`load`/`boots`/`errors`/`reload`/`refresh`）；返回 `{"message": "...", "path": "..."}` 会被 TUI 状态栏 / GUI 插件窗显示，随后宿主 poll 刷新视图；若返回 `{"view": View}` 也可直接替换
- TUI 插件视图（`on_view_key`）：有 items 时 ↑↓/jk 移动光标、Enter 发 select；任意字母先匹配 actions 的 `key`（如 `e` 导出、`o` 打开 dtb、`b` 返回启动列表、`e` 切错误过滤、`g` 刷新日志），再走内置 `p`/`r`；`prompt=true` 的 action 进入底部文本输入提示（`view_prompt`，Esc 取消/Enter 发送 `{"path":...}`）；`plugin_action()` 统一发 action + 审计 + 刷新
- TUI 确认提示：底部固定两行（第一行问题、第二行反显答案行 `[Y] 确认 / [N] 取消` 或 `输入确认词 [id]: <input>  Esc 取消`），确认期间不显示快捷键 hint，`body_h = h - 4 - 底部行数`，保证窄终端也不截断答案行；索引拉取 / 从索引安装走后台线程（`PluginJobMsg` + `plugin_job` channel，150ms 唤醒）状态栏显示「正在加载插件索引… / 正在安装 <id>…」，不再阻塞事件循环
- GUI 插件窗口：`PluginWindow` 每窗独立进程，960x760；新增字段 `action_input`（首个 `!input.is_empty() || prompt` 的 action 预填）、`message`（最近一次通用 action 结果）；`plugin_ui` 渲染 items 为 `selectable_label`、actions 为输入框+按钮，`Msg::ActionResult{id,name,result}` 按 id 路由到对应窗口；stress 专属控制条保持原样；`lines` 含 ANSI 时用 `LayoutJob` 逐段着色（`core::ansi::parse_ansi`）
- GUI worker：多订阅 `subs: HashMap<id, Sub>`，`Cmd::Subscribe/Unsubscribe/PollNow/InstallPluginFile/PluginAction`，`Msg::View(id,result)`、`Msg::ActionResult{id,name,result}`；网络操作全 detached thread；卸载前先停进程再删目录
- 插件索引：`platform` 只有 `linux-x64`/`linux-arm64`/`any`；所有页面渲染与选择必须用同一份 `plugin::index::platform_entries(&entries)`（按本平台过滤并按 id 去重）
- TUI 渲染硬约束：`render()` 末尾把每行截到终端宽度（`char_cells`/`truncate_cells`：CJK/全角=2、ANSI 不计宽）、内嵌 `\n` 拆独立行、补齐/截断到恰好 `h` 行；否则真实终端长行换行会把屏幕顶上去花屏，看起来像插件页「弹一下就不见了」（0.3.3 修复 + 窄终端测试）
- TUI 主菜单：`── Features ──` 下 4 个功能带编号 `1. System Info` / `2. Stress Test` / `3. Device Tree` / `4. Boot History`，`── Basic settings ──` 下未编号 Plugins/Update/Operation Log/About/Quit；插件的「实时」页标题用插件自己的 `view.title`，未安装时错误提示给出对应 `rbt plugin install <id>`

## 插件功能要点

### system-info（默认、随包）
- 静态：架构、CPU 型号、物理/逻辑核、核心类型（`/sys/devices/cpu_core/cpus` + `cpu_atom/cpus` 去物理核，或 `cpu_capacity` 分 big.LITTLE）、频率、缓存、主板/BIOS（`/sys/class/dmi/id`）
- 动态：CPU 使用率、温度（Package/NVMe/acpitz）、RAM/Swap/Disk meters、负载、uptime、网卡 IP/MAC/速率；OS 名称取 `/etc/os-release` PRETTY_NAME
- GPU（`gpu.rs`）：优先 `nvidia-smi --query-gpu=name,driver_version,memory.total,memory.used,utilization.gpu,temperature.gpu`；否则 `/sys/class/drm/card*/device` + `lspci -D`（AMD `gpu_busy_percent`/`mem_info_vram_*`/hwmon）；无 GPU 显示占位不报错

### stress-test（索引安装）
- 状态机 `stopped → running → stopped`；`stop` 幂等；`duration_s=0` 不限时到点自动 stop；进程退出 `Drop` 也停并删临时文件
- CPU（占空比线程，强度=整体 CPU%）、内存（`min(1GiB×强度/30, 可用/4)`）、磁盘（`<data>/cache/stress-test.bin`，`min(256MiB×强度/30, 2GiB)` 写+fsync+读回）、OS 延迟探针（sleep 5ms 漂移 + 写 `/dev/null`）
- GPU 加压：`python3`/`python` + torch.cuda matmul → `gpu_burn` → 仅监控；曲线 4 张（用量/温度/磁盘吞吐/OS 延迟）；`stress.start` 简单确认、`stress.stop` 无需确认

### device-tree（索引安装；`plugins/device-tree/src/{main.rs,fdt.rs,probe.rs}`）
- 内置 FDT→DTS 转换（不依赖 `dtc`）：`parse_fdt` 读头（magic 0xd00dfeed、off_dt_struct/off_dt_strings/size_dt_struct/size_dt_strings），逐 token 解析（BEGIN_NODE=1 / END_NODE=2 / PROP=3 / NOP=4 / END=9），节点名与属性值按 4 字节对齐（含 root 空名）；`format_prop_value` 输出字符串/字符串列表、32 位大端十六进制 cells `<0x...>`、非 4 字节倍数的字节串 `[..]`；`render_dts` 输出完整 `/dts-v1/;` 源码
- 数据源优先级：`RBST_FDT_PATH` > `RBST_DT_DIR` > `/sys/firmware/fdt`（parse_fdt）> `/proc/device-tree` 或 `/sys/firmware/devicetree/base`（`parse_live_tree` 目录树）> **反推探测** `probe.rs`（x86/ACPI 无内核设备树时不再报错）：DMI 型号/兼容串、`/proc/cmdline` → `/chosen/bootargs`+`stdout-path`、`/proc/iomem` System RAM（非 root 读到全 0 时回退 `/proc/meminfo` MemTotal + `reg-approximate`）→ `/memory@0`、`/sys/devices/system/cpu` → `/cpus/cpu@N`（model + status 来自 online）、`/sys/bus/pci/devices` → `/pci@0/pci@bus_dev.fn`（pciVVVV,DDDD / vid / did / class / reg）、`/sys/firmware/acpi/tables` 字母数字表名 → `/firmware/acpi` `tables` 列表；root 带 `generated-by = "rainbow-super-tool sysfs probe (approximate, not a kernel device tree)"`，概览加「说明/Note」行声明是近似反推、不能直接启动；`probe_at(sys_root, proc_root)` 可注入目录 fixture 单测
- View：概览（来源/型号/兼容串/大小/节点数/属性数/默认导出路径；探测模式多一行 Note）+ items（顶层节点，detail 含 compatible 与节点/属性计数）+ 选中节点属性 section + DTS 预览 lines（前 240 行）+ actions `export`（key `e`，input 默认 `<data>/exports/<host>-device-tree-<unix秒>.dts`）、`load`（key `o`，`prompt=true`，打开任意本地 `.dtb` 文件反推为树，source 变为 `<path> (reverse-engineered from .dtb file)`，`synthetic=false`）
- 动作：`select {item}` 改选中；`export {path}`（空则默认路径，若 path 是目录则拼默认文件名，自动建父目录，返回 `path/bytes/message`）；`load {path}`（读文件 → parse_fdt，错误明确）；`reload`
- 单测：内置最小 DTB blob 构造 → 解析/渲染/计数/非法 blob 拒绝/值格式化；probe fixture 目录 → 树结构/缺失文件不 panic/PCI 地址解析

### boot-log（索引安装；`plugins/boot-log/src/main.rs`）
- `journalctl --list-boots --no-pager` 表格输出解析（本机 systemd 版本忽略 `--output=json`）：`idx bootid Start—End`（em dash U+2014 切分），按 idx 降序保留最近 12 条（0=本次）
- 日志：`journalctl -b <idx> -o json --no-pager -n 800`（+`-p err` 只看错误）解析 `__REALTIME_TIMESTAMP/PRIORITY/_HOSTNAME/SYSLOG_IDENTIFIER|_COMM/MESSAGE`，用 `date +%z` 得到本地偏移格式化成 `YYYY-MM-DDTHH:MM:SS±HHMM`；**解析失败/不支持 JSON 时回退 `-o short-iso` + 关键字着色**；控制字符清洗、单行截到 400 字符
- **顺序**：取最近 800 行后反转 → **最新日志在最上面**（两种输出路径都反转）
- **颜色**：按 PRIORITY 输出 ANSI 真彩色整行：0-3 红 `255;45;85`、4 橙 `255;149;0`、5 默认、6-7 灰 `138;138;138`；回退路径用关键字（error/fail/denied… 红，warn/timeout… 橙，started/reached target… 绿）；`View::plain_text()` 自动剥 ANSI，CLI/`--once` 无乱码
- 语言中英随 poll lang。View：列表页 items（启动 idx、起止时间、`[current]`）+ action `refresh`（key `f`）；选中后日志页 section（启动/结束重启时间/Boot ID/过滤/排序「最新在上」/颜色图例/行数）+ `lines` 日志 + actions `boots`(`b` 返回列表)、`errors`(`e` 切换错误过滤)、`reload`(`g`)；`select {item:"0"/"-1"}` 载入日志
- 无 `journalctl`/权限不足显示明确错误；解析单测含正常多行与无条目输出、JSON 条目+优先级颜色、反转、short-iso 回退、本地时间格式化与清洗

## 测试与验证

**每次改动/发版前先跑完 `bash scripts/test_all.sh`**（只本地验证、不发布）：`cargo fmt --check` → `cargo test --workspace` → debug 构建 + 4 个插件包（`target/plugin-packages`，system-info 另拷 `target/bundled`）→ `test_tui.py` → `test_gui.sh` →（有 `release/v*` 时）`smoke_packages.sh`。

- `scripts/testlib.py`：本地 fixture HTTP 服务（索引含 4 插件 × linux-x64/linux-arm64、更新源、假安装包、错误 sha、慢响应、流式进度）+ `TuiSession` 伪终端驱动 + `install_plugin_file(data, id)` 辅助（从 `target/plugin-packages/<id>-host.rbtp` 安装）
- `scripts/test_tui.py`（109 项）：只有 system-info 随包、索引平台过滤与光标、TUI/CLI 从文件安装、恶意 zip 路径穿越拒绝、旧 protocol 包/旧插件目录拒绝、更新检查/下载进度/sha、中文压测、窄终端（84×22、60×14）每帧行数=终端行数且不超宽、确认弹窗在窄终端两行可见（`[Y] Confirm/[N] Cancel`、确认词输入行）+ 索引异步加载不阻塞、4 功能编号与基本设置分组（中英）、语言落盘/覆盖、**设备树 TUI 预览 + `e` 导出 + CLI export 显式路径 + 导出内容断言 + x86 探测兜底 + TUI `o` 输入 `.dtb` 路径反推再导出**、**启动记录真实 journalctl 列表/进入/返回、日志最新在上**、断网快速失败/慢源/错 sha
- `scripts/test_gui.sh`（17 项）：主窗口、独立插件窗口与进程生命周期、双窗口、切换中文落盘与下次启动中文、**GUI 从文件安装（输入路径+确认弹窗）**、**device-tree 与 boot-log 独立窗口与进程**
- `scripts/smoke_packages.sh [ver]`：35 项，解包真实安装包——CLI/GUI deb 与 tar.gz 只 bundled `system-info.rbtp`（另三个不在安装包里）、文档含 4 个插件 README、deb 依赖/中英运行/sysinfo、用 `rbt plugin install-file` 装 release 里其余 3 个 `.rbtp` 并 `rbt plugin run`；release/plugins 4 个包且无 windows；update.json 只 linux-x64/linux-x64-cli；plugins-index 4 插件 protocol 2；SHA256SUMS 全覆盖
- 单测：core 28（View 往返含 items/actions/lines、`platform_entries`、`is_running_state`、`resolve_lang`、更新进度、confirm 策略、manager 归档校验/拒绝路径穿越、manifest 协议、`ansi` strip/parse/合并）、GUI 字体 1；stress 1；device-tree 6（fdt 3 + probe 3）；boot-log 6
- 手工/截图方法：GUI 截图用 `xvfb-run` + `import -window root`；自动化点击/输入用 python3 Xlib XTEST，键盘输入前必须 `set_input_focus` 到目标窗口（否则字打不进去）；TUI 截图可用 `scripts/test_tui.py` 的 `TuiSession` 抓帧后用 PIL 按 ANSI SGR 渲染（`/tmp/rbt-menu-png.py` 可参考）

## 打包与发布

- `scripts/build-all.sh [ver]`：fmt check → test → 4 个插件包（`PLUGIN_SPECS`）输出到 `target/plugin-packages`，仅 `system-info` 拷进 `target/bundled` → `cargo build --release` → `package-linux.sh` → `gen-release-meta.py`。产物 `release/v<ver>/{linux,plugins}/` + `update.json` + `plugins-index.json` + `SHA256SUMS`
- `scripts/package-linux.sh`：`PLUGIN_IDS=(system-info stress-test device-tree boot-log)`、`BUNDLED_IDS=(system-info)`；deb/tar 里 `plugins/` 只有 system-info.rbtp，`docs/plugins/<id>/README.md` 四个都带；`release/plugins/<id>-<ver>-linux-x64.rbtp` 四个都放；CLI deb 只依赖 libc6/libgcc-s1
- `scripts/gen-release-meta.py`：`PLUGIN_META` 四项；update.json 资产 `linux-x64`=GUI deb、`linux-x64-cli`=CLI deb；插件索引条目 platform 只 `linux-x64`、protocol=2；同时写仓库 `plugins/index.json` 与 release 的 `plugins-index.json`
- `release/` 被 gitignore；`scripts/publish-release.sh <ver>` 上传 `linux/*`、`plugins/*`、`update.json`、`plugins-index.json`、`SHA256SUMS`；`TAG_PUSH=1` 先推 main 和 tag；**旧 Release/tag 发布时删除，只留最新版本**
- 版本号唯一源：根 `Cargo.toml` 的 `version`；`plugin.toml`、deb、文件名、update.json 都由此派生（新插件 `plugin.toml` 的 `version` 由 `package-plugin.sh` 打包时用根版本覆盖）
