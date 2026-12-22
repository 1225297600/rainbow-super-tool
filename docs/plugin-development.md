# 插件开发指南

Rainbow Super Tool 的功能全部以插件形式提供。本指南面向想写新插件（或改现有插件）的开发者，介绍插件结构、协议、视图 schema、打包与发布步骤。

想直接用现成功能请看根 [README](../README.md)；现有插件示例见 [system-info](../plugins/system-info/README.md)、[stress-test](../plugins/stress-test/README.md)、[device-tree](../plugins/device-tree/README.md)、[boot-log](../plugins/boot-log/README.md)。

## 1. 插件长什么样

插件是**独立可执行文件** + 一个 `plugin.toml` 清单，与宿主通过 **stdin/stdout 逐行 JSON-RPC** 通信，不依赖 Rust ABI，可以用任何语言写。只支持 Linux。

安装后的目录（`<数据目录>/plugins/<id>/`）：

```
<id>/plugin.toml
<id>/bin/<可执行文件>
```

`plugin.toml`（打包时 `version` 会用根 `Cargo.toml` 的版本覆盖）：

```toml
id = "device-tree"
name = "Device Tree"
version = "0.4.1"
description = "Reverse-engineer the live device tree (FDT) and export it as a .dts file"
protocol = 2                      # 必须等于宿主的 protocol（目前为 2）
exec = "bin/rainbow-plugin-device-tree"
kind = "view"
default = false                   # true 才会随安装包附带（目前只有 system-info）
```

插件包 `.rbtp` 是 zip，**只允许**根目录 `plugin.toml` 与 `bin/<exe>` 两个条目（多余文件或路径穿越直接拒绝）。从索引安装还会校验 sha256。

**不兼容旧插件**：宿主只接受 `protocol = 2`。`protocol = 1`（0.3.x）的插件目录/插件包会被忽略或拒绝；数据目录里残留的旧插件会在插件页提示「不兼容，请从索引重新安装」。

## 2. 协议

每行一个 JSON 对象。`id` 由宿主生成，原样回传。

```
-> {"id":1,"method":"describe","params":{}}
-> {"id":2,"method":"poll","params":{"lang":"en","toolbox_version":"0.4.1","data_dir":"...","installed_plugins":1}}
-> {"id":3,"method":"action","params":{"name":"select","arg":{"item":"0"}}}
-> {"id":4,"method":"shutdown","params":{}}

<- {"id":2,"ok":true,"result":{ ... View ... }}
<- {"id":2,"ok":false,"error":"message"}
```

| method | 作用 |
|---|---|
| `describe` | 返回 `protocol`、`id`、`name`、`version`、`views`（字符串数组）、可选 `actions` |
| `poll` | 返回当前视图 `View`（周期调用；`params.lang` 是 `"en"` / `"zh"`） |
| `action` | 宿主转发的动作：通用交互 `select`（`arg: {"item": "<ViewItem.id>"}`）加插件自定义动作（如 `export` / `boots` / `errors` / `start` / `stop`） |
| `shutdown` | 释放资源并退出（宿主关闭窗口或退出时发送） |

要点：

- 插件进程**常驻**：宿主每个订阅的插件只启一个进程，反复 `poll`；进程退出即视为插件断开。
- 宿主每轮 `poll` 带 `lang`、`toolbox_version`、`data_dir`、`installed_plugins`。
- 单次 `poll` / `action` 应尽快返回（建议 < 1 秒）；长时间采集不要阻塞协议循环。
- 插件崩溃不影响宿主和其他插件（每个插件独立进程）。
- `action` 约定返回一个 JSON 对象：带 `message`（或 `path`）字符串时，界面会显示在状态栏 / 插件窗口里；`poll` 随后会重新拉取最新 `View`。

## 3. 视图 schema（View）

宿主用同一套 `View` 渲染 GUI 与 CLI。Rust 定义在 `crates/rainbow-core/src/view.rs`：

```json
{
  "title": "Device Tree (DTS)",
  "sections": [
    {
      "title": "Overview",
      "rows": [{ "label": "Model", "value": "RK3588 EVB", "note": "" }],
      "meters": [{ "label": "RAM", "value": 5.2, "total": 16.0, "unit": "GiB", "text": "" }]
    }
  ],
  "charts": [
    {
      "title": "Usage", "unit": "%",
      "series": [{ "name": "CPU %", "points": [12.5, 34.0, 36.1], "color": "#32ade6" }]
    }
  ],
  "items": [
    { "id": "0", "label": "soc", "detail": "[42 nodes / 120 props]", "selected": true }
  ],
  "actions": [
    { "id": "export", "label": "Export DTS", "key": "e", "input": "/tmp/out.dts" }
  ],
  "lines": ["/dts-v1/;", "/ {", "    ..."]
}
```

| 字段 | 说明 |
|---|---|
| `sections` | `rows` 键值对（可带 `note` 小字）与 `meters` 进度条（`value/total`，`text` 非空时优先显示） |
| `charts` | 可选：`series[].points` 最近 120 个采样，`color` 用 `#RRGGBB`；GUI 画折线图，CLI 画彩色迷你图 |
| `items` | 可选：可选择列表。TUI 用 `↑↓` 移动、`Enter` 确认；GUI 渲染为可点击行。确认时宿主发送 `action name="select" arg={"item":"<id>"}`；`selected` 仅作初始选中提示 |
| `actions` | 可选：动作按钮 / 热键。`key` 是 TUI 单字符热键（如 `"e"`）；`input` 非空表示该动作带路径输入，TUI 使用默认值发送 `{"path": "<input>"}`，GUI 显示可编辑输入框并把编辑后的值作为 `arg.path` 发送 |
| `lines` | 可选：等宽文本块（DTS 预览、journal 日志等）；TUI 追加在视图末尾参与滚动，GUI 用等宽字体逐行显示 |

- 语言：用 `lang` 参数决定返回中文还是英文文本（可参考 `rainbow_core::i18n::{set_zh, t}`）
- 没有数据时各可选字段返回 `[]`；`sections` 建议至少给一个，方便看清状态
- 0.4.1 起不保证兼容旧协议/旧字段；改动 `View` 时直接全仓库一起改

## 4. 用 Rust 写一个插件（最小例子）

`Cargo.toml`：

```toml
[package]
name = "rainbow-plugin-hello"
version.workspace = true
edition.workspace = true
license.workspace = true
authors.workspace = true
description = "Hello plugin"

[dependencies]
rainbow-core = { path = "../../crates/rainbow-core" }
serde_json = "1"

[[bin]]
name = "rainbow-plugin-hello"
path = "src/main.rs"
```

把 crate 加入根 `Cargo.toml` 的 `workspace.members`（如 `plugins/hello`）。

`plugins/hello/plugin.toml`：

```toml
id = "hello"
name = "Hello"
version = "0.4.1"
description = "Minimal example plugin"
protocol = 2
exec = "bin/rainbow-plugin-hello"
kind = "view"
default = false
```

`plugins/hello/src/main.rs`：

```rust
use rainbow_core::i18n::{set_zh, t};
use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Row, Section, View};
use serde_json::{json, Value};

struct Hello { exit: bool }

impl Handler for Hello {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "hello", "name": t("Hello", "你好"),
                "version": env!("CARGO_PKG_VERSION"), "views": ["hello"],
            })),
            "poll" => {
                set_zh(params.get("lang").and_then(|v| v.as_str()) == Some("zh"));
                let view = View {
                    title: t("Hello", "你好").to_string(),
                    sections: vec![Section {
                        title: t("Info", "信息").into(),
                        rows: vec![Row {
                            label: t("Message", "消息").into(),
                            value: t("Hello from a plugin", "来自插件的问候").into(),
                            note: String::new(),
                        }],
                        meters: vec![],
                    }],
                    ..View::default()
                };
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "shutdown" => { self.exit = true; Ok(json!({"bye": true})) }
            other => Err(format!("unsupported method '{other}'")),
        }
    }
    fn should_exit(&self) -> bool { self.exit }
}

fn main() {
    // 方便手工调试：--once 打印一次视图就退出
    if std::env::args().any(|a| a == "--once") {
        let mut p = Hello { exit: false };
        let v = p.handle("poll", json!({"lang": "en"})).unwrap();
        let view: View = serde_json::from_value(v).unwrap();
        print!("{}", view.plain_text());
        return;
    }
    serve(&mut Hello { exit: false });
}
```

`rainbow_core::plugin::sdk::serve` 负责读 stdin、分发方法、写 stdout（唯一实现，插件侧不要自己写协议循环）。

### action 与二次确认

- 插件动作由宿主转发：GUI 走 `Cmd::PluginAction`，CLI 走 `rbt plugin action <id> <name> [--arg json]`；TUI 里通过 `plugin_action()` 发送
- 破坏性动作要在宿主侧登记确认级别：`crates/rainbow-core/src/confirm.rs` 的 `requirement()` 策略表是唯一来源（`stress.start` → 简单确认，`plugin.uninstall` → 输入确认词）。通用 `plugin.action` 为无需确认
- 交互示例：
  - `device-tree`：`items` 列顶层节点，`select` 切换，`actions` 的 `export` 带 `input` 默认导出路径，`load` 用 `prompt=true`（+空 `input`）让 TUI 先弹输入框再发 `{"path": ...}`
  - `boot-log`：`items` 列启动记录，`select` 进入日志页（`lines` 显示日志，可含 ANSI 真彩色，宿主 GUI 解析着色、`plain_text()` 自动剥掉），`boots` 返回列表，`errors` 切换只显示错误
- 容易出错的地方（如「运行中」状态判断）不要依赖单一语言文案：用中英双匹配或稳定状态词

## 5. 打包、索引与发布

1. **本地打包**：

```bash
bash scripts/package-plugin.sh <id> <crate-dir> <bin-name> host <out-dir>
```

2. **加入构建与发布**（缺一处都会漏包/缺索引）：

   - `scripts/build-all.sh` 的 `PLUGIN_SPECS=("id|dir|bin" ...)`：所有插件都列出；只有默认插件进 `target/bundled`（随安装包），其余进 `target/plugin-packages`（只作为 Release 资产与索引包）
   - `scripts/package-linux.sh` 的 `PLUGIN_IDS=(...)` 列出全部插件，`BUNDLED_IDS=(system-info)` 决定哪些随安装包附带
   - `scripts/gen-release-meta.py` 的 `PLUGIN_META = { "id": ("名称", "描述"), ... }`（少了会 warning 并跳过，索引就缺条目）

3. **发布**：`bash scripts/build-all.sh <ver>` 重新出全部产物并生成 `plugins/index.json` 与 `plugins-index.json`（Release 资产），然后 `TAG_PUSH=1 bash scripts/publish-release.sh <ver>` 上传。

4. **安装/卸载（用户侧）**：

```bash
rbt plugin list
rbt plugin install hello --yes                      # 从插件索引
rbt plugin install-file ./hello-0.4.1-linux-x64.rbtp --yes   # 从本地文件
rbt plugin run hello
rbt plugin uninstall hello --confirm hello
```

只有 `default = true` 且随包附带的插件（目前仅 `system-info`）会在首次启动自动解包；升级安装包时随包插件版本更高会自动替换；卸载过的插件记在 `state.json.removed`，不会自动装回。

## 6. 测试清单

- `cargo test --workspace`（View / FDT 解析 / journalctl 列表解析 / 确认策略 / 更新进度等单测）
- 打包后跑全套：`bash scripts/test_all.sh`（fmt → 单测 → 调试构建 + 4 个插件包 → TUI/网络测试 → GUI 测试 → 安装包冒烟）
- `./target/debug/<plugin-bin> --once` 看视图文本；`rbt plugin run <id>` 看真实宿主输出
- 有 action 的插件：`rbt plugin action <id> <name> --arg '{}' --yes`
- 交互元素（`items` / `actions` / `input`）：在 TUI 里验证 `↑↓`、`Enter`、热键；GUI 验证按钮/输入框/消息
- 网络相关功能（安装、更新）在没有直连 GitHub 的网络下记得配代理（`RBST_PROXY` 或 `settings.toml` 的 `proxy`）

## 7. 常见坑

- **语言切换**：`poll` 的 `lang` 每次都会变，插件要 `set_zh(zh)` 后再用 `t()`；状态文案若参与逻辑判断，别只按英文匹配
- **表头/标签**：`Row.label` 也走 `t()`，跨语言的展示与判断要同时兼容中英文
- **图表点数**：用 `Series::push_capped(v, 120)` 保持环形缓冲，别无限增长
- **进程生命周期**：GUI 窗口关闭会发 `Unsubscribe` → 宿主发 `shutdown`；在 `Drop` 里也清理临时文件 / 子进程（参考 stress-test）
- **路径**：用 `rainbow_core::paths::data_dir()`；项目只支持 Linux（没有 Windows 分支），不要写 `cfg(windows)` / `.exe`
- **`View` 结构体新增字段**：Rust 里构造 `View` 字面量用 `..View::default()`（`#[serde(default)]` 只对反序列化生效）
- **长文本**：`lines` 由宿主按终端宽度裁切/滚动；插件不要自己按宽度硬换行，也不要塞入超长单行（日志单行建议截到 ~400 字符）
