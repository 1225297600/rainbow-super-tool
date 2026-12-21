# 系统信息插件（system-info）

`Rainbow Super Tool` 的默认插件之一：把一台机器的硬件、资源、显卡、系统和网络一次看清，并且像 `top` 一样实时刷新。

![系统信息（图形界面）](../../docs/images/gui-system-info.png)

## 显示内容

| 分区 | 内容 |
|---|---|
| **硬件参数** | 架构、CPU 型号、物理核 / 逻辑核数量、核心类型（Intel 大小核 P-core + E-core，或 ARM big.LITTLE）、当前频率 / 最高频率、缓存（L1d/L1i/L2/L3）、主板型号、BIOS 版本与日期 |
| **硬件信息（实时）** | 主机名、运行时长、平均负载、CPU 使用率、温度（CPU Package、NVMe、acpitz 等分别列出）、内存用量条、Swap 用量条、各磁盘分区用量条 |
| **显卡信息** | GPU 型号、驱动版本、显存已用 / 总量、GPU 占用率、GPU 温度 |
| **系统信息** | 操作系统版本、内核版本、工具箱版本、已安装插件数、数据目录 |
| **网络信息** | 每张网卡的 IP 地址、MAC、实时收发速率、累计收发流量 |

## 显卡信息从哪里来

- **NVIDIA**：优先使用 `nvidia-smi`，一次拿到型号、驱动、显存、占用率、温度
- **AMD / Intel（Linux）**：读取 `/sys/class/drm/card*/device`，用 `lspci` 匹配型号名；占用率、显存、温度来自驱动暴露的 sysfs 接口
- **Windows**：`Win32_VideoController` 获取型号和驱动（启动时读取一次），有 `nvidia-smi.exe` 时再补实时显存 / 占用 / 温度
- 没有任何可用信息时显示「未检测到」，不会报错

## 使用

- **图形界面**：主窗口「插件」页 → 已安装列表里点击 `system-info` 的「打开」，会在新窗口里显示
  - 标题旁可调刷新间隔（0.5 / 1 / 2 / 5 秒）、暂停、立即刷新
- **命令行交互界面**：`rbt` 主菜单选择「系统信息」，`P` 暂停/继续、`↑↓` 滚动、`Esc` 返回
- **命令行子命令**：

```bash
rbt sysinfo                 # 实时刷新（Ctrl-C 结束）
rbt sysinfo --once          # 输出一次
rbt sysinfo --once --json   # 机器可读
rbt sysinfo --interval 500  # 改刷新间隔（毫秒）
```

- **直接运行插件程序调试**：

```bash
rainbow-plugin-system-info --once
RBST_LANG=zh rainbow-plugin-system-info --once
```

## 安装与卸载

本插件随安装包附带（默认插件）。卸载后不会自动装回，需要在「插件」页的索引里点安装，或执行：

```bash
rbt plugin install system-info --yes
```

## 已知限制

- Windows 上暂不区分混合架构 CPU 的大小核类型（显示 unknown）
- 部分虚拟机 / 精简系统不提供温度传感器，对应行会缺省或显示为空
- AMD / Intel 显卡在 Windows 上只有型号与驱动，没有实时占用 / 温度
