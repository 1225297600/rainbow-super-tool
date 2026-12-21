# 插件开发指南

Rainbow Super Tool 的功能全部以插件形式提供。本指南面向想写新插件（或改现有插件）的开发者，介绍插件结构、协议、视图 schema、打包与发布步骤。

想直接用现成功能请看根 [README](../README.md)；现有插件示例见 [system-info](../plugins/system-info/README.md) 与 [stress-test](../plugins/stress-test/README.md)。

## 1. 插件长什么样

插件是**独立可执行文件** + 一个 `plugin.toml` 清单，与宿主通过 **stdin/stdout 逐行 JSON-RPC** 通信，不依赖 Rust ABI，可以用任何语言写。

安装后的目录（`<数据目录>/plugins/<id>/`）：

```
<id>/plugin.toml
<id>/bin/<可执行文件>
```

`plugin.toml`（打包时 `version` 会用根 `Cargo.toml` 的版本覆盖）：

```toml
id = "stress-test"
name = "Stress Test"
version = "0.3.2"
description = "CPU / GPU / disk / memory stress with live usage, temperature and OS latency curves"
protocol = 1                      # 必须等于宿主的 protocol（目前为 1）
exec = "bin/rainbow-plugin-stress-test"   # Windows 自动补 .exe
kind = "view"
default = true                    # 随安装包附带的默认插件
```

插件包 `.rbtp` 是 zip：根目录 `plugin.toml` + `bin/<exe>`；宿主安装时校验索引里的 sha256，并拒绝路径穿越。

## 2. 协议

每行一个 JSON 对象。`id` 由宿主生成，原样回传。

```
-> {"id":1,"method":"describe","params":{}}
-> {"id":2,"method":"poll","params":{"lang":"en","toolbox_version":"0.3.2","data_dir":"...","installed_plugins":2}}
-> {"id":3,"method":"action","params":{"name":"start","arg":{...}}}
-> {"id":4,"method":"shutdown","params":{}}

<- {"id":2,"ok":true,"result":{ ... View ... }}
<- {"id":2,"ok":false,"error":"message"}
```

| method | 作用 |
|---|---|
| `describe` | 返回 `protocol`、`id`、`name`、`version`、`views`（字符串数组） |
| `poll` | 返回当前视图 `View`（周期调用；`params.lang` 是 `"en"` / `"zh"`） |
| `action` | 插件自定义动作（如压力测试的 `start` / `stop` / `status`），不实现就返回错误即可 |
| `shutdown` | 释放资源并退出（宿主关闭窗口或退出时发送） |

要点：

- 插件进程**常驻**：宿主每个订阅的插件只启一个进程，反复 `poll`；进程退出即视为插件断开。
- 宿主每轮 `poll` 带 `lang`、`toolbox_version`、`data_dir`、`installed_plugins`。
- 单次 `poll` 应尽快返回（建议 < 1 秒）；采集/等待不要阻塞协议循环。
- 插件崩溃不影响宿主和其他插件（每个插件独立进程）。

## 3. 视图 schema（View）

宿主用同一套 `View` 渲染 GUI 与 CLI。Rust 定义在 `crates/rainbow-core/src/view.rs`：

```json
{
  "title": "Stress Test",
  "sections": [
    {
      "title": "Status",
      "rows": [{ "label": "State", "value": "running (00m 07s)", "note": "" }],
      "meters": [{ "label": "RAM", "value": 5.2, "total": 16.0, "unit": "GiB", "text": "" }]
    }
  ],
  "charts": [
    {
      "title": "Usage",
      "unit": "%",
      "series": [
        { "name": "CPU %", "points": [12.5, 34.0, 36.1], "color": "#32ade6" }
      ]
    }
  ]
}
```

- `sections` → `rows`（键值对，可带 `note` 小字）与 `meters`（进度条，`value/total`，`text` 非空时优先显示）
- `charts` 可选：`series[].points` 是最近 120 个采样，`color` 用 `#RRGGBB`。GUI 画折线图，CLI 画彩色迷你图
- 没有数据时 `charts` 返回 `[]`；`sections` 至少给一个，方便看清状态
- 语言：用 `lang` 参数决定返回中文还是英文文本（可参考 `rainbow_core::i18n::{set_zh, t}`）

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
```

把 crate 加入根 `Cargo.toml` 的 `workspace.members`（如 `plugins/hello`）。

`plugins/hello/plugin.toml`：

```toml
id = "hello"
name = "Hello"
version = "0.3.2"
description = "Minimal example plugin"
protocol = 1
exec = "bin/rainbow-plugin-hello"
kind = "view"
default = true
```

`plugins/hello/src/main.rs`：

```rust
use rainbow_core::i18n::{set_zh, t};
use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Row, Section, View};
use serde_json::{json, Value};

struct Hello {
    exit: bool,
}

impl Handler for Hello {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "hello",
                "name": t("Hello", "你好"),
                "version": env!("CARGO_PKG_VERSION"),
                "views": ["hello"],
            })),
            "poll" => {
                let zh = params.get("lang").and_then(|v| v.as_str()) == Some("zh");
                set_zh(zh);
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
                    charts: vec![],
                };
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "shutdown" => {
                self.exit = true;
                Ok(json!({"bye": true}))
            }
            other => Err(format!("unsupported method '{other}'")),
        }
    }

    fn should_exit(&self) -> bool {
        self.exit
    }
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
    let mut p = Hello { exit: false };
    serve(&mut p);
}
```

`rainbow_core::plugin::sdk::serve` 负责读 stdin、分发四个方法、写 stdout（唯一实现，插件侧不要自己写协议循环）。

### action 与二次确认

- 插件动作由宿主转发：GUI 走 `Cmd::PluginAction`，CLI 走 `rbt plugin action <id> <name> [--arg json]`；TUI 里直接调 `PluginProc::action`
- 破坏性动作要在宿主侧登记确认级别：`crates/rainbow-core/src/confirm.rs` 的 `requirement()` 策略表是唯一来源（例如 `stress.start` → 简单确认，`plugin.uninstall` → 输入确认词）。插件本身不需要弹确认
- 容易出错的地方（如「运行中」状态判断）不要依赖本地化文案：本项目的 GUI 用 `running` / `运行中` 双匹配，或用稳定的英文状态词

## 5. 打包、索引与发布

1. **本地打包**：

```bash
bash scripts/package-plugin.sh <id> <crate-dir> <bin-name> host <out-dir>
# 例：bash scripts/package-plugin.sh hello plugins/hello rainbow-plugin-hello host target/bundled
```

2. **加入随包发布**（三处都要加）：

   - `scripts/build-all.sh` 的 `PLUGIN_SPECS=("id|dir|bin" ...)`
   - `scripts/package-linux.sh`、`scripts/package-win.sh` 的 `PLUGIN_IDS=(system-info stress-test ...)`
   - `scripts/gen-release-meta.py` 的 `plugin_meta = { "id": ("名称", "描述"), ... }`（少了会 warning 并跳过该包，索引就缺条目）

3. **发布**：`bash scripts/build-all.sh <ver>` 重新出全部产物并生成 `plugins/index.json` 与 `plugins-index.json`（Release 资产），然后 `TAG_PUSH=1 bash scripts/publish-release.sh <ver>` 上传。

4. **安装/卸载（用户侧）**：

```bash
rbt plugin list
rbt plugin install hello --yes
rbt plugin uninstall hello --confirm hello
rbt plugin run hello
```

随包的默认插件首次启动自动解包到数据目录；卸载后记在 `state.json.removed`，不会自动装回，需用户从索引重装。

## 6. 测试清单

- `cargo build -p rainbow-plugin-hello` 后运行 `./target/debug/rainbow-plugin-hello --once` 看视图文本
- 打包后用测试数据目录跑：`RBST_DATA_DIR=/tmp/t RBST_BUNDLED_DIR=$PWD/target/bundled ./target/debug/rbt plugin list` / `rbt plugin run hello`
- 有 action 的插件：`rbt plugin action hello <name> --arg '{}' --yes`
- GUI：启动后插件页点「打开」，应看到**新窗口**里出现标题、分区与图表；GUI 需要 `RBST_DATA_DIR`/`RBST_BUNDLED_DIR` 指向测试数据
- 网络相关功能（安装、更新）在没有直连 GitHub 的网络下记得配代理（`RBST_PROXY` 或 `settings.toml` 的 `proxy`），否则要等超时
- Windows 交叉编译产物用 `file` 确认 PE32+；本机无 Windows 时不要声称已在 Windows 实跑

## 7. 常见坑

- **语言切换**：`poll` 的 `lang` 每次都会变，插件要 `set_zh(zh)` 后再用 `t()`；状态文案若参与逻辑判断，别只按英文匹配
- **表头/标签**：`Row.label` 也走 `t()`，跨语言的展示与判断（如 GUI 判断状态）要同时兼容中英文
- **图表点数**：用 `Series::push_capped(v, 120)` 保持环形缓冲，别无限增长
- **进程生命周期**：GUI 窗口关闭会发 `Unsubscribe` → 宿主发 `shutdown`；在 `Drop` 里也清理临时文件 / 子进程（参考 stress-test）
- **跨平台**：路径用 `rainbow_core::paths::data_dir()`；Windows 用 `.exe` 后缀（清单里的 `exec` 不用写 `.exe`）；不要依赖 `/proc`（用 sysinfo 或平台分支）
- **`View` 结构体新增字段**：Rust 里构造 `View` 的字面量要写全字段（`#[serde(default)]` 只对反序列化生效）
