# 设备树插件（device-tree）

把当前系统的设备树（Device Tree）反推出来：显示型号、兼容串、节点与属性，并导出为完整的 `.dts` 文件。不需要安装 `dtc`，插件自带 FDT/设备树解析与 DTS 输出。

## 能看到什么

- **概览**：数据来源（`/sys/firmware/fdt` 原始 FDT、`/proc/device-tree` 实时树、本地 `.dtb` 文件，或无内核设备树时的 sysfs/DMI/ACPI 探测反推）、型号 `model`、兼容串 `compatible`、节点数、属性数、默认导出路径
- **顶层节点列表**：如 `chosen`、`cpus`、`memory`、`reserved-memory`、`firmware`、`soc` 等，选中后显示该节点的属性与子节点列表
- **DTS 预览**：完整设备树的文本预览（过长时截断，导出得到全部内容）

## 反推设备树的三种办法

1. **实时设备树**（ARM / RISC-V 等有 DT 内核的板子）：直接读 `/sys/firmware/fdt`（原始 FDT blob）或 `/proc/device-tree` / `/sys/firmware/devicetree/base`
2. **本地 `.dtb` 文件**：按 `O`（或界面上的「打开 .dtb 文件」）输入任意 `.dtb` 路径，解析成树显示并可导出为 `.dts`——适合分析从板子/firmware 里扒出来、本机并不运行的那份设备树
3. **x86/ACPI 等没有内核设备树的主机**：自动从当前硬件探测反推一份近似的 DTS 骨架：DMI 型号/兼容串、`/proc/cmdline`（`/chosen`）、`/proc/iomem` 或 `/proc/meminfo`（`/memory`）、`/sys/devices/system/cpu`（`/cpus`）、`/sys/bus/pci/devices`（`/pci@0`）、`/sys/firmware/acpi/tables`（`/firmware/acpi`）。概览里会明确标注「由当前硬件探测反推，只是近似结构，不能直接用于启动」，不会冒充真设备树

## 怎么用

### 图形界面

主窗口「插件」页安装/打开 `device-tree` → 独立窗口内：

1. 在节点列表里点击切换要查看的顶层节点
2. 底部路径框默认填 `<数据目录>/exports/<主机名>-device-tree-<时间戳>.dts`，可以改成任意路径；「打开 .dtb 文件」的路径框输入 `.dtb` 路径后点「打开 .dtb 文件」
3. 点「导出 DTS」写出文件，结果会显示在按钮下方

### 命令行

```bash
rbt plugin run device-tree                                          # 查看当前设备树
rbt plugin action device-tree export --arg '{"path": "/tmp/my.dts"}'  # 导出完整 DTS
rbt plugin action device-tree load --arg '{"path": "/tmp/board.dtb"}' # 从 dtb 文件反推
```

交互界面：`rbt` 主菜单选「设备树」→ `↑↓` 选节点、`Enter` 查看属性、`E` 按默认路径导出、`O` 输入 `.dtb` 路径反推、`Esc` 返回。

## 兼容性

- Linux 设备树系统（ARM / RISC-V / 部分嵌入式 x86）有 `/sys/firmware/fdt` 或 `/proc/device-tree` 时直接读真实设备树
- x86 ACPI 主机没有内核设备树：会自动改为从 sysfs/DMI/ACPI 探测反推近似 DTS，并在概览里标注；也可以手动打开一个 `.dtb` 文件
- 原始 FDT（`/sys/firmware/fdt`）在部分内核上只有 root 可读；读不到时会退回到 `/proc/device-tree`（若该目录存在）
- 探测模式下普通用户读 `/proc/iomem` 可能全是 0（被内核抹掉），此时 `/memory` 退回使用 `/proc/meminfo` 的总内存并带 `reg-approximate` 标记

## 安装与卸载

本插件不随安装包附带。在「插件」页的索引里安装，或执行：

```bash
rbt plugin install device-tree --yes
# 离线：rbt plugin install-file device-tree-<版本>-linux-x64.rbtp --yes
```

卸载（需要输入插件 id 确认）：

```bash
rbt plugin uninstall device-tree --confirm device-tree
```
