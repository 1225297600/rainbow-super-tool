# 启动记录插件（boot-log）

梳理设备前几次启动 / 重启时间，并进入任意一次启动查看该次启动的完整 `journalctl` 日志。

## 能看到什么

- **启动列表**（最近 12 次）：每次启动的序号（`0` 为本次，`-1`、`-2` … 为之前各次）、启动时间与结束（重启）时间；本次启动带 `[current]` / `[本次]` 标记
- **单次启动日志**：选中一次启动后显示启动时间、结束/重启时间、启动 ID，以及该次启动最近的 800 行 journal 日志，**最新日志排在最上面**（倒序显示）
- **按级别着色**：按 journal 优先级给整行上色——红色 `err` 及以上（0–3）、橙色 `warning`（4）、默认色普通信息（5）、灰色 `debug`（6–7）；终端直接显示颜色，GUI 也按颜色渲染
- **过滤**：可切换「只看错误」（优先级 `err` 及以上）与「全部日志」；可随时刷新日志或返回启动列表

## 怎么用

### 图形界面

主窗口「插件」页安装/打开 `boot-log` → 独立窗口内：

1. 启动列表里点击某一次启动
2. 日志页顶部有「返回启动列表」「只看错误 / 显示全部日志」「刷新日志」按钮，下方逐行显示日志

### 命令行

```bash
rbt plugin run boot-log                       # 查看最近启动列表
rbt plugin action boot-log select --arg '{"item": "-1"}'   # 载入上一次启动的日志
rbt plugin action boot-log select --arg '{"item": "0"}'    # 载入本次启动的日志
```

交互界面：`rbt` 主菜单选「启动记录」→ `↑↓` 选一次启动、`Enter` 查看日志；日志页 `B` 返回列表、`E` 切换只看错误、`G` 刷新日志、`Esc` 返回主菜单。

## 兼容性

- 需要 systemd 的 `journalctl`；普通用户读取系统日志需要属于 `systemd-journal` / `adm` 组（大多数桌面发行版默认满足）
- 优先用 `journalctl -o json` 读取精确优先级；老版本不支持 JSON 输出时自动回退 `short-iso`，颜色改为按关键字判断（error/fail… 红，warn/timeout… 橙，started/reached target… 绿）
- 没有 `journalctl` 或读取被拒绝时，页面会直接显示原因

## 安装与卸载

本插件不随安装包附带。在「插件」页的索引里安装，或执行：

```bash
rbt plugin install boot-log --yes
# 离线：rbt plugin install-file boot-log-<版本>-linux-x64.rbtp --yes
```

卸载（需要输入插件 id 确认）：

```bash
rbt plugin uninstall boot-log --confirm boot-log
```
