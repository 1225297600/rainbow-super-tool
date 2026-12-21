# 压力测试插件（stress-test）

`Rainbow Super Tool` 的扩展插件：按需给 CPU、GPU、磁盘、内存加压，同时用曲线把机器的反应画出来——用量、温度、磁盘吞吐，以及压力下的系统响应延迟（OS 延迟）。

![压力测试（图形界面，控制与用量曲线）](../../docs/images/gui-stress-test.png)

![四条实时曲线（缩放后）](../../docs/images/gui-stress-charts.png)

命令行交互界面同样支持，曲线以彩色迷你图呈现：

![压力测试（命令行）](../../docs/images/tui-stress-test.png)

## 能测什么

| 目标 | 做法 | 观察指标 |
|---|---|---|
| **CPU** | 每个逻辑核一个线程，按强度做占空比运算（强度 30% ≈ 整体 CPU 占用 30%） | CPU 使用率 %、CPU 温度 °C |
| **内存** | 按强度分配一块内存并循环读写（默认 30% 强度约 1 GiB，最多不超过可用内存的 25%） | RAM 使用率 % |
| **磁盘** | 在数据目录缓存里循环写入 + fsync + 读回临时文件（默认 30% 强度 256 MiB，最大 2 GiB），停止即删除 | 磁盘吞吐 MiB/s |
| **GPU** | 监控始终有；加压优先用 `python3 + torch.cuda` 跑矩阵乘循环，其次 `gpu_burn`；两者都没有时明确提示「仅监控」 | GPU 占用率 %、GPU 温度 °C、显存用量 |
| **OS 延迟** | 始终运行的探针：`sleep 5 ms` 的实际漂移 + 写系统调用的往返耗时，取窗口内最大值 | 调度抖动 µs（压力越大、系统响应越差，曲线越高） |

四条实时曲线：**用量**（CPU / RAM / GPU %）、**温度**（CPU / GPU °C）、**磁盘吞吐**（MiB/s）、**OS 延迟**（µs）。

## 图形界面操作

1. 主窗口「插件」页 → `stress-test` 点「打开」（在新窗口里显示）
2. 在「加压目标」里勾选 CPU / GPU / 磁盘 / 内存（可多选）
3. 调整强度滑块（10–100%，默认 30%）和时长（30 / 60 / 120 / 300 秒或不限，默认 60 秒）
4. 点「开始压力测试」，确认后开始；页面每秒采样一次，状态、指标读数与曲线实时更新
5. 点「停止」随时结束；到时也会自动停止并保留本次曲线供回看

## 命令行操作

交互界面：`rbt` 主菜单选「压力测试」→ 空格勾选目标、←→ 调强度与时长、Enter 开始 / 停止。

脚本 / 子命令：

```bash
# 启动并在前台滚动打印曲线，直到时长结束（或 Ctrl-C）
rbt plugin action stress-test start --targets cpu,mem --intensity 30 --duration 60 --yes --no-color

# 只压 GPU / 磁盘（逗号分隔，可多选：cpu,gpu,disk,mem）
rbt plugin action stress-test start --targets gpu --intensity 50 --duration 120 --yes

# 停止（无需确认）
rbt plugin action stress-test stop
```

命令会保持运行并每秒打印一次状态与曲线；时长到后自动退出、资源全部释放。

## 参数与默认值

| 参数 | 说明 | 默认 |
|---|---|---|
| 目标 `targets` | `cpu` / `gpu` / `disk` / `mem` 任意组合，至少一项 | 界面默认 CPU |
| 强度 `intensity` | 10–100（%），同时决定内存 / 磁盘规模 | 30 |
| 时长 `duration_s` | 30 / 60 / 120 / 300 秒；0 表示不限时 | 60 |

## 安全说明

- 启动前必须二次确认（图形界面弹窗、命令行 `y` 或 `--yes`），并记入操作日志
- 默认强度 30%、时长 60 秒，建议一档一档往上抬
- 时长到自动停止；停止或关闭程序时，磁盘临时文件会被删除、GPU 压测子进程会被结束
- 磁盘压测只写 `<数据目录>/cache/stress-test.bin`，不碰其他文件

## 常见问题

- **为什么没有刷新 / 暂停按钮？** 压测数据每秒自动采样，保证曲线时间轴稳定。
- **GPU 显示「仅监控」？** 需要本机有带 CUDA 的 `python3` + PyTorch（`torch.cuda.is_available()` 为真），或 PATH 里有 `gpu_burn`；两者都没有时仍可看 GPU 占用与温度。
- **OS 延迟代表什么？** 压在系统上时线程被调度、系统调用响应的延迟（微秒）；负载越高通常越高。

## 安装与卸载

本插件不随安装包附带：在「插件」页的索引里安装，或者：

```bash
rbt plugin install stress-test --yes
# 离线：rbt plugin install-file stress-test-<版本>-linux-x64.rbtp --yes
```

卸载后需要重启程序让变更生效；卸载命令 `rbt plugin uninstall stress-test --confirm stress-test`。
