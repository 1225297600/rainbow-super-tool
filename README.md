# Rainbow Super Tool

**彩虹超级工具箱** —— 开箱即用的 Linux 系统工具箱：硬件体检、压力测试、设备树导出、启动记录，插件扩展，图形界面与命令行双形态。
命令行工具 `rbt` 可以脱离图形界面单独安装和使用。

![Stress Test](docs/images/gui-stress-test.png)

## 功能

功能以插件形式提供。安装包默认只带系统信息插件，其余插件在「插件」页从索引或本地 `.rbtp` 文件按需安装。

| 编号 | 功能（插件） | 能做什么 | 详细介绍 |
|---|---|---|---|
| 1 | **系统信息** `system-info` | 架构 / CPU 型号与大小核 / 频率缓存 / 主板 BIOS、CPU·内存·磁盘·温度实时用量、GPU 型号驱动显存温度、系统版本、网卡 MAC/IP/收发速率；像 top 一样动态刷新 | [plugins/system-info/README.md](plugins/system-info/README.md) |
| 2 | **压力测试** `stress-test` | 任选 CPU / GPU / 磁盘 / 内存加压，强度与时长可调，实时曲线显示用量、温度、磁盘吞吐、OS 延迟；启动前二次确认 | [plugins/stress-test/README.md](plugins/stress-test/README.md) |
| 3 | **设备树** `device-tree` | 反推系统设备树：读实时 FDT/实时树、打开本地 `.dtb` 文件反推，或对 x86/ACPI 主机从 DMI/CMDLine/内存/CPU/PCI/ACPI 探测生成近似 DTS；浏览节点与属性，并导出为 `.dts` 文件 | [plugins/device-tree/README.md](plugins/device-tree/README.md) |
| 4 | **启动记录** `boot-log` | 列出前几次启动 / 重启时间（起止时间与启动 ID），进入某次启动查看该次 `journalctl` 日志（最新在上、按优先级着色），可只看错误 | [plugins/boot-log/README.md](plugins/boot-log/README.md) |

## 截图

| 图形界面 · 插件管理 | 图形界面 · 系统信息 |
|---|---|
| ![Plugins](docs/images/gui-plugins.png) | ![System Info](docs/images/gui-system-info.png) |
| **图形界面 · 压力测试** | **命令行 · 压力测试** |
| ![Stress Test](docs/images/gui-stress-charts.png) | ![TUI Stress Test](docs/images/tui-stress-test.png) |

命令行主菜单（menuconfig 风格）：

![TUI Main Menu](docs/images/tui-main-menu.png)

## 基本配置

### 安装

GitHub Release 页：<https://github.com/1225297600/rainbow-super-tool/releases>

图形界面与命令行**分开打包**，按需下载（两者都自带默认的系统信息插件，互不依赖）。

#### Linux

- **图形界面（.deb）**：`sudo apt install ./rainbow-super-tool_0.4.1_amd64.deb`
- **图形界面（便携）**：解压 `rainbow-super-tool-0.4.1-linux-x64.tar.gz` 运行其中的 `rainbow-super-tool`
- **命令行（.deb）**：`sudo apt install ./rbt_0.4.1_amd64.deb`（只装 `rbt`，体积很小）
- **命令行（便携）**：解压 `rbt-0.4.1-linux-x64.tar.gz`，把 `rbt` 放进 `PATH`（同目录 `plugins/` 跟着放）
- **其他插件**：压力测试 / 设备树 / 启动记录在「插件」页从索引安装，或下载对应的 `<id>-0.4.1-linux-x64.rbtp`，用 `rbt plugin install-file <路径> --yes` 安装

首次启动会把随包的默认插件（系统信息）解到数据目录并记入操作日志；卸载后不会自动装回，可以在插件页重新安装。

### 使用

#### 图形界面

- **主窗口**：顶栏 插件 / 更新 / 操作日志 / 关于，右上角 `English | 中文`（切换后记住到 `settings.toml`，下次启动沿用）
- **插件页**：已安装插件列表（打开 / 卸载；卸载需要输入插件 id，完成后提示重启程序）；下方是「从文件安装」（填本地 `.rbtp` 路径）和插件索引（一键安装）
- **打开插件 = 新开一个窗口**：从插件页点「打开」，插件在独立窗口里显示，主窗口可以继续管理其他插件（可同时打开多个）
  - 系统信息窗口：刷新间隔 0.5–5 秒、暂停、立即刷新；卡片式指标 + 进度条
  - 压力测试窗口：顶部是目标 / 强度 / 时长 / 开始 / 停止控制条，固定每秒采样，下方是四条实时曲线
  - 设备树窗口：概览 + 顶层节点列表（点击切换）+ 选中节点属性 + DTS 预览，底部是导出路径输入框与「导出 DTS」按钮
  - 启动记录窗口：启动列表（点击一次启动），日志页逐行显示该次启动的 journal，可切换只看错误或返回列表
- **更新页**：检查更新、下载安装包、应用更新（预留）
- **操作日志页**：安装、卸载、更新、压力测试等操作全部留痕
- **关于页**：版本、作者 `zzl+why`

#### 命令行 `rbt`

不带参数直接进入 menuconfig 风格交互界面：`↑↓` 移动、`Enter` 选择、`Space` 勾选、`←→` 调参、`L` 切换语言、`Q` 退出。

```
rbt                                  # menuconfig 风格交互界面
rbt version                          # 版本 + 作者
rbt sysinfo [--once|--watch] [--interval MS] [--json]
rbt plugin list [--json]
rbt plugin install <id> --yes               # 从插件索引安装
rbt plugin install-file <路径.rbtp> --yes    # 从本地插件包文件安装
rbt plugin uninstall <id> --confirm <id>     # 卸载需输入插件 id 作为确认词
rbt plugin run <id> [--json]
rbt plugin action stress-test start --targets cpu,mem --intensity 30 --duration 60 --yes
rbt plugin action stress-test stop
rbt log [--tail N] [--json]
rbt update check [--json]
rbt update download --yes
rbt update apply --confirm INSTALL           # 预留：提示手动运行安装包
```

常用环境变量：

| 变量 | 作用 |
|---|---|
| `RBST_LANG=zh` | 本次运行使用中文界面（默认英文；界面里手动切换会写入 `settings.toml` 的 `lang`，下次启动沿用；环境变量只覆盖当次运行） |
| `RBST_PROXY` / `<数据目录>/settings.toml` 的 `proxy` | 访问 GitHub 更新源与插件索引时使用的代理 |
| `RBST_FONT` | 覆盖界面字体路径 |
| `RBST_DATA_DIR` | 覆盖数据目录 |
| `RBST_INDEX_URL` / `RBST_UPDATE_URL` | 覆盖插件索引 / 更新源地址 |

### 操作保护与日志

- **破坏性操作二次确认**：卸载插件需输入插件 id；应用更新安装需输入 `INSTALL`；启动压力测试、安装插件、下载更新需确认（命令行对应 `--yes` / `--confirm <词>`，裸 `--yes` 不能通过需要确认词的操作）
- **操作日志**：`<数据目录>/logs/audit-YYYY-MM-DD.jsonl`，记录时间、来源（gui / cli）、动作、对象、结果与详情；图形界面底部和「操作日志」页、`rbt log` 读同一份
- **数据目录**：`~/.local/share/rainbow-super-tool`（或 `$XDG_DATA_HOME/rainbow-super-tool`）；设备树导出默认写到 `<数据目录>/exports/`

### 更新

- `rbt update check` 或图形界面「更新」页检查新版本
- 下载安装包到 `<数据目录>/cache/downloads/` 并校验 sha256
- 应用更新为预留流程：当前提示手动运行已下载的安装包
- 更新源与插件索引都发布在 GitHub Release 资产上

### 网络与代理

程序访问 GitHub 时按以下顺序选择代理：`RBST_PROXY` > `HTTPS_PROXY` / `https_proxy` > `ALL_PROXY` / `all_proxy` > `HTTP_PROXY` / `http_proxy`；也可以在 `<数据目录>/settings.toml` 里写：

```toml
proxy = "http://127.0.0.1:7897"
```

桌面菜单启动的图形界面没有 shell 环境变量，推荐用 `settings.toml` 里的 `proxy`。

## 开发者文档

- 目录结构、构建与打包脚本：[PROJECT.md](PROJECT.md)
- 插件开发指南（协议、视图 schema、最小示例、打包发布、测试清单）：[docs/plugin-development.md](docs/plugin-development.md)
- 插件介绍：[系统信息](plugins/system-info/README.md)、[压力测试](plugins/stress-test/README.md)、[设备树](plugins/device-tree/README.md)、[启动记录](plugins/boot-log/README.md)

## 许可证

[MIT](LICENSE) © 2026 zzl+why
