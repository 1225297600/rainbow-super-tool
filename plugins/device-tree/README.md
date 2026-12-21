# 设备树插件（device-tree）

把当前系统的设备树（Device Tree）反推出来：显示型号、兼容串、节点与属性，并导出为完整的 `.dts` 文件。不需要安装 `dtc`，插件自带 FDT/设备树解析与 DTS 输出。

## 能看到什么

- **概览**：数据来源（`/sys/firmware/fdt` 原始 FDT 或 `/proc/device-tree` 实时树）、型号 `model`、兼容串 `compatible`、节点数、属性数、默认导出路径
- **顶层节点列表**：如 `chosen`、`cpus`、`memory`、`reserved-memory`、`firmware`、`soc` 等，选中后显示该节点的属性与子节点列表
- **DTS 预览**：完整设备树的文本预览（过长时截断，导出得到全部内容）

## 怎么用

### 图形界面

主窗口「插件」页安装/打开 `device-tree` → 独立窗口内：

1. 在节点列表里点击切换要查看的顶层节点
2. 底部路径框默认填 `<数据目录>/exports/<主机名>-device-tree-<时间戳>.dts`，可以改成任意路径
3. 点「导出 DTS」写出文件，结果会显示在按钮下方

### 命令行

```bash
rbt plugin run device-tree                                          # 查看当前设备树
rbt plugin action device-tree export --arg '{"path": "/tmp/my.dts"}'  # 导出完整 DTS
```

交互界面：`rbt` 主菜单选「设备树」→ `↑↓` 选节点、`Enter` 查看属性、`E` 按默认路径导出、`Esc` 返回。

## 兼容性

- Linux 设备树系统（ARM / RISC-V / 部分嵌入式 x86）有 `/sys/firmware/fdt` 或 `/proc/device-tree` 时可用；x86 ACPI 主机没有设备树，会直接说明「当前系统没有设备树」而不是报错
- 原始 FDT（`/sys/firmware/fdt`）在部分内核上只有 root 可读；读不到时会退回到 `/proc/device-tree`（若该目录存在）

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
