# PROJECT.md — Rainbow Super Tool 工程事实

## 仓库

- 远端：`https://github.com/1225297600/rainbow-super-tool`（默认分支 `main`）
- 版本 0.1.0；workspace members：`crates/rainbow-core`、`crates/rainbow-cli`（bin `rbt`）、`crates/rainbow-gui`（bin `rainbow-super-tool`）、`plugins/system-info`（bin `rainbow-plugin-system-info`）
- 本机交叉编译 Windows：`.cargo/config.toml` 用 mingw-w64 + `x86_64-pc-windows-gnu`，`-static -static-libgcc` 必加；GUI 的 `build.rs` 用 `x86_64-w64-mingw32-windres` 把 `assets/branding/rainbow.ico` 嵌进 exe。

## 硬约束（需求口径）

1. CLI 不能依赖 GUI：`cargo tree -p rainbow-cli | grep -c eframe` 必须为 0。
2. 功能都是插件（方案 B：外部进程 + stdio JSON-RPC）；`system-info` 是默认插件，随安装包附带，首次启动由 `plugin::manager::ensure_bundled` 解包到数据目录；卸载后记在 `state.json.removed`，不会再自动装回。
3. 默认语言英文，`RBST_LANG=zh` / 界面切换；语言不落盘（`core::i18n`）。
4. Logo 只在特殊位置出现：`rbt version`/`about`、CLI TUI About 页、GUI About 页、Windows NSIS 安装完成页。系统信息等功能页不显示 logo。唯一来源 `scripts/gen-logo.py` → `assets/branding/*`。
5. 破坏性操作必须二次确认，策略表唯一源 `crates/rainbow-core/src/confirm.rs`；带确认词的操作（uninstall=插件 id、update.install=INSTALL、cache.purge=PURGE、config.reset=RESET）裸 `--yes` 不通过。
6. 审计日志 JSONL 落 `<data>/logs/audit-YYYY-MM-DD.jsonl`，GUI 底部面板、日志页、`rbt log` 读同一份。

## 路径

- `data_dir()`：`RBST_DATA_DIR` > Windows `%APPDATA%\rainbow-super-tool` > `$XDG_DATA_HOME/rainbow-super-tool` > `~/.local/share/rainbow-super-tool`
- 插件目录 `<data>/plugins/<id>/{plugin.toml,bin/<exe>}`；`state.json` 记录 `seeded`/`removed`
- 内置插件包查找顺序（`paths::bundled_dirs`）：`RBST_BUNDLED_DIR` > exe 同目录 `plugins/` > `../lib/rainbow-super-tool/plugins` > `../share/rainbow-super-tool/plugins` > debug 构建加 `target/bundled`
- 默认更新源 `.../releases/latest/download/update.json`、插件索引 `.../releases/latest/download/plugins-index.json`（仓库 `plugins/index.json` 是副本，由 `gen-release-meta.py` 同时写），分别可用 `RBST_UPDATE_URL` / `RBST_INDEX_URL` 覆盖
- **代理**：ureq 2 的 `try_proxy_from_env` 在未开 `proxy-from-env` feature 时默认关闭 → `net::get_bytes` 自己按 `RBST_PROXY` > `HTTPS_PROXY` > `ALL_PROXY` > `HTTP_PROXY` 选代理并 `AgentBuilder::proxy(Proxy::new)` 显式传入；`settings.toml` 的 `proxy` 字段在 CLI/GUI 启动时由 `Settings::apply_proxy_env()` 写入 `RBST_PROXY`。0.1.0 曾因此直连 GitHub 超时（Linux 读超时报 `Resource temporarily unavailable (os error 11)`），0.1.1 修复：连接 10s / 读 30s / 写 10s，瞬时错误重试一次，错误信息带代理提示
- GUI 启动页可用 `RBST_PAGE=sysinfo|plugins|update|logs|about` 预设（截图/排障用）；字体覆盖 `RBST_FONT`

## 插件协议要点

- 行分隔 JSON：`{"id":N,"method":"describe|poll|action|shutdown","params":{...}}` → `{"id":N,"ok":true,"result":...}` / `{"id":N,"ok":false,"error":"..."}`
- `poll` 返回 `rainbow_core::view::View`（title + sections[{title, rows[label,value,note], meters[label,value,total,unit,text]}]）；宿主在 params 里带 `lang/toolbox_version/data_dir/installed_plugins`
- 插件进程按 `(plugin_id)` 常驻，宿主每次 poll 复用；`PluginProc::spawn` 校验 `protocol == 1`
- 插件索引条目带 `platform`（`linux-x64`/`windows-x64`/`any`），安装时优先匹配本平台
- 插件包 `.rbtp` 是 zip：根 `plugin.toml` + `bin/<exe>`；解包用 `enclosed_name()` 拒路径穿越，`bin/` 下强制 0755
- 新增插件：在 `plugins/<id>/` 建 crate（依赖 `rainbow-core` 用 `plugin::sdk::{serve, Handler}`），写 `plugin.toml`，`scripts/build-all.sh` 或 `scripts/package-plugin.sh <id> <crate-dir> <bin-name> <host|x86_64-pc-windows-gnu> <out-dir>` 出包

## 系统信息插件

- 静态：架构、CPU 型号、物理/逻辑核、核心类型（Linux：`/sys/devices/cpu_core/cpus` + `cpu_atom/cpus` 按 `(package, core_id)` 去物理核；否则按 `cpu_capacity` 分组 big.LITTLE；Windows 暂报 unknown）、频率、缓存、主板/BIOS（Linux `/sys/class/dmi/id`，Windows `reg query HKLM\HARDWARE\DESCRIPTION\System\BIOS` 启动时一次）
- 动态：CPU 使用率、温度（聚合 Package/NVMe/acpitz）、RAM/Swap/Disk meters、负载、uptime、网卡 IP/MAC/速率（sysinfo `Networks`；`received()/transmitted()` 是每轮增量，按 poll 间隔换算 /s）
- OS 名称用 `/etc/os-release` PRETTY_NAME（sysinfo 的 long_os_version 顺序是反的）
- `rainbow-plugin-system-info --once` 可直接看一次输出（调试用）

## 测试与验证

- `cargo test --workspace`：core 16 项 + GUI 字体 1 项等
- CLI TUI 验法：`printf ' '; sleep; printf 'q' | script -q -c "stty rows 45 cols 130; ./target/debug/rbt" /tmp/x.log`（`\r` 经 script 管道不可靠，用空格/回车真终端）
- GUI 截图：`xvfb-run -a --server-args="-screen 0 1400x900x24" bash -c './target/debug/rainbow-super-tool & sleep 4; import -window root /tmp/x.png; kill $!'`，配 `RBST_DATA_DIR`/`RBST_BUNDLED_DIR`/`RBST_PAGE`
- Windows 静态验：`file` 要 PE32+；`objdump -p | grep Subsystem` 对 GUI 是 Windows GUI；导入表不得含 `libgcc_s_seh-1.dll`/`libwinpthread-1.dll`

## 打包与发布

- `scripts/build-all.sh [ver]`：fmt check → test → 插件包 → linux/win 构建 → 打包 → 元数据。产物 `release/v<ver>/{linux,win,plugins}/`，`update.json`、`SHA256SUMS`；同时改写仓库 `plugins/index.json`
- `release/` 被 gitignore；历史版本只在 GitHub Release 页
- `scripts/publish-release.sh <ver>`：用 `~/.git-credentials` 的 github token 通过 API 建 release 并上传 `linux/*`、`win/*`、`plugins/*`、`update.json`、`SHA256SUMS`；`TAG_PUSH=1` 时先推 main 与 tag `v<ver>`
- 版本号唯一源：根 `Cargo.toml` 的 `version`；`plugin.toml`、deb、NSIS、文件名、update.json 都由此派生
