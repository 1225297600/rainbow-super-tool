//! Reverse-engineer an approximate device tree on hosts that expose no kernel
//! FDT (x86/ACPI): probe DMI, cmdline, memory map, CPUs, PCI devices and ACPI
//! tables from sysfs/procfs and synthesize a `Tree` that the normal DTS
//! renderer/exporter can consume. The result is explicitly marked as an
//! approximation, never presented as the kernel's device tree.

use crate::fdt::{Node, Tree};
use std::path::Path;

const PROBE_MARKER: &str =
    "\"rainbow-super-tool sysfs probe (approximate, not a kernel device tree)\"";

pub fn probe_system() -> Tree {
    probe_at(Path::new("/sys"), Path::new("/proc"))
}

pub fn probe_at(sys_root: &Path, proc_root: &Path) -> Tree {
    let sys = |rel: &str| sys_root.join(rel);
    let proc = |rel: &str| proc_root.join(rel);

    let dmi = |name: &str| read_trim(&sys(&format!("class/dmi/id/{name}")));
    let sys_vendor = dmi("sys_vendor").unwrap_or_default();
    let product = dmi("product_name").unwrap_or_default();
    let board_vendor = dmi("board_vendor").unwrap_or_default();
    let board_name = dmi("board_name").unwrap_or_default();
    let model = if !product.is_empty() {
        product.clone()
    } else if !board_name.is_empty() {
        board_name.clone()
    } else {
        "unknown".to_string()
    };

    let mut compat = Vec::new();
    let mut push_compat = |v: &str, n: &str| {
        if !v.is_empty() && !n.is_empty() {
            let c = format!("{},{}", slug(v), slug(n));
            if !compat.contains(&c) {
                compat.push(c);
            }
        }
    };
    push_compat(&sys_vendor, &product);
    push_compat(&board_vendor, &board_name);
    for extra in ["dmi", "acpi"] {
        if !compat.iter().any(|c| c == extra) {
            compat.push(extra.to_string());
        }
    }

    let mut root = Node {
        name: String::new(),
        props: Vec::new(),
        children: Vec::new(),
    };
    root.props.push(("model".into(), quoted(&model)));
    root.props.push((
        "compatible".into(),
        compat
            .iter()
            .map(|c| quoted(c))
            .collect::<Vec<_>>()
            .join(", "),
    ));
    root.props.push(("#address-cells".into(), "<0x2>".into()));
    root.props.push(("#size-cells".into(), "<0x2>".into()));
    root.props
        .push(("generated-by".into(), PROBE_MARKER.into()));

    // /chosen: kernel command line
    let cmdline = read_trim(&proc("cmdline")).unwrap_or_default();
    {
        let mut chosen = Node {
            name: "chosen".into(),
            props: Vec::new(),
            children: Vec::new(),
        };
        chosen.props.push(("bootargs".into(), quoted(&cmdline)));
        if let Some(console) = cmdline.split_whitespace().find_map(|w| {
            w.strip_prefix("console=")
                .or_else(|| {
                    w.split_once(',')
                        .filter(|(k, _)| *k == "console")
                        .map(|(_, v)| v)
                })
                .or_else(|| w.strip_prefix("earlycon="))
        }) {
            chosen.props.push(("stdout-path".into(), quoted(console)));
        }
        root.children.push(chosen);
    }

    // /memory@0: System RAM ranges from /proc/iomem (fallback: MemTotal)
    root.children
        .push(memory_node(&proc("iomem"), &proc("meminfo")));

    // /cpus
    root.children
        .push(cpus_node(&sys("devices/system/cpu"), &proc("cpuinfo")));

    // /pci@0
    let pci = pci_node(&sys("bus/pci/devices"));
    if !pci.children.is_empty() {
        root.children.push(pci);
    }

    // /firmware/acpi: list of ACPI tables present
    let tables = list_acpi_tables(&sys("firmware/acpi/tables"));
    if !tables.is_empty() {
        let mut acpi = Node {
            name: "acpi".into(),
            props: Vec::new(),
            children: Vec::new(),
        };
        acpi.props.push((
            "tables".into(),
            tables
                .iter()
                .map(|t| quoted(t))
                .collect::<Vec<_>>()
                .join(", "),
        ));
        root.children.push(Node {
            name: "firmware".into(),
            props: Vec::new(),
            children: vec![acpi],
        });
    }

    Tree {
        root,
        // No binary FDT behind this: keep size 0 so the overview shows "—".
        size: 0,
    }
}

fn memory_node(iomem: &Path, meminfo: &Path) -> Node {
    let mut node = Node {
        name: "memory@0".into(),
        props: vec![("device_type".into(), "\"memory\"".into())],
        children: Vec::new(),
    };
    let mut cells: Vec<String> = Vec::new();
    if let Ok(text) = std::fs::read_to_string(iomem) {
        for line in text.lines() {
            let Some((range, name)) = line.split_once(':') else {
                continue;
            };
            if !name.trim().starts_with("System RAM") {
                continue;
            }
            let Some((a, b)) = range.trim().split_once('-') else {
                continue;
            };
            let (Ok(start), Ok(end)) = (
                u64::from_str_radix(a.trim(), 16),
                u64::from_str_radix(b.trim(), 16),
            ) else {
                continue;
            };
            if end <= start {
                continue;
            }
            let size = end - start + 1;
            let (sh, sl, zh, zl) = (
                start >> 32,
                start & 0xffff_ffff,
                size >> 32,
                size & 0xffff_ffff,
            );
            cells.push(format!("{sh:#x} {sl:#x} {zh:#x} {zl:#x}"));
        }
    }
    if cells.is_empty() {
        if let Some(kb) = read_trim(meminfo).and_then(|t| {
            t.lines().find_map(|l| {
                l.strip_prefix("MemTotal:")
                    .and_then(|r| r.split_whitespace().next())
                    .and_then(|n| n.parse::<u64>().ok())
            })
        }) {
            let size = kb.saturating_mul(1024);
            cells.push(format!(
                "0x0 0x0 {:#x} {:#x}",
                size >> 32,
                size & 0xffff_ffff
            ));
            node.props.push(("reg-approximate".into(), "<0x1>".into()));
        }
    }
    if !cells.is_empty() {
        node.props
            .push(("reg".into(), format!("<{}>", cells.join(" "))));
    }
    node
}

fn cpus_node(cpu_dir: &Path, cpuinfo: &Path) -> Node {
    let mut node = Node {
        name: "cpus".into(),
        props: vec![
            ("#address-cells".into(), "<0x1>".into()),
            ("#size-cells".into(), "<0x0>".into()),
        ],
        children: Vec::new(),
    };
    let cpu_model = read_trim(cpuinfo).and_then(|t| {
        t.lines().find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.trim() == "model name")
                .map(|(_, v)| v.trim().to_string())
        })
    });
    let mut ids: Vec<u32> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(cpu_dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(n) = name.strip_prefix("cpu").and_then(|s| s.parse::<u32>().ok()) {
                ids.push(n);
            }
        }
    }
    ids.sort_unstable();
    for id in ids {
        let mut cpu = Node {
            name: format!("cpu@{id}"),
            props: vec![
                ("device_type".into(), "\"cpu\"".into()),
                ("reg".into(), format!("<{id:#x}>")),
            ],
            children: Vec::new(),
        };
        if let Some(m) = &cpu_model {
            cpu.props.push(("model".into(), quoted(m)));
        }
        let online = std::fs::read_to_string(cpu_dir.join(format!("cpu{id}/online")))
            .map(|s| s.trim() == "1")
            .unwrap_or(id == 0);
        cpu.props.push((
            "status".into(),
            if online {
                "\"okay\"".into()
            } else {
                "\"disabled\"".into()
            },
        ));
        node.children.push(cpu);
    }
    node
}

fn pci_node(pci_dir: &Path) -> Node {
    let mut node = Node {
        name: "pci@0".into(),
        props: vec![
            ("device_type".into(), "\"pci\"".into()),
            ("#address-cells".into(), "<0x3>".into()),
            ("#size-cells".into(), "<0x2>".into()),
            ("compatible".into(), "\"x86,pci-host\"".into()),
        ],
        children: Vec::new(),
    };
    let mut addrs: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(pci_dir) {
        for e in rd.flatten() {
            addrs.push(e.file_name().to_string_lossy().to_string());
        }
    }
    addrs.sort();
    for addr in addrs {
        let dir = pci_dir.join(&addr);
        let (bus, dev, func) = match parse_pci_addr(&addr) {
            Some(v) => v,
            None => continue,
        };
        let vendor = read_hex(&dir.join("vendor")).unwrap_or(0xffff);
        let device = read_hex(&dir.join("device")).unwrap_or(0xffff);
        let class = read_hex(&dir.join("class")).unwrap_or(0);
        let mut props = vec![
            (
                "compatible".into(),
                format!("\"pci{:04x},{:04x}\"", vendor, device),
            ),
            ("reg".into(), format!("<{bus:#x} {dev:#x} {func:#x}>")),
            ("vendor-id".into(), format!("<{vendor:#x}>")),
            ("device-id".into(), format!("<{device:#x}>")),
            ("class-code".into(), format!("<{class:#x}>")),
        ];
        if let Some(v) = read_trim(&dir.join("enable")) {
            props.push(("enabled".into(), format!("<{v}>")));
        }
        node.children.push(Node {
            name: format!("pci@{:04x}_{:02x}.{}", bus, dev, func),
            props,
            children: Vec::new(),
        });
    }
    node
}

/// `0000:00:02.0` → (bus, dev, func)
fn parse_pci_addr(s: &str) -> Option<(u32, u32, u32)> {
    let (domain, rest) = s.split_once(':')?;
    let _domain = u32::from_str_radix(domain, 16).ok()?;
    let (bus, devfn) = rest.split_once(':')?;
    let bus = u32::from_str_radix(bus, 16).ok()?;
    let (dev, func) = devfn.split_once('.')?;
    let dev = u32::from_str_radix(dev, 16).ok()?;
    let func = u32::from_str_radix(func, 16).ok()?;
    Some((bus, dev, func))
}

fn list_acpi_tables(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.len() == 4
                && name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

fn read_trim(path: &Path) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn read_hex(path: &Path) -> Option<u32> {
    let s = read_trim(path)?;
    let s = s.strip_prefix("0x").unwrap_or(&s);
    u32::from_str_radix(s, 16).ok()
}

/// DTS string literal with quotes/backslashes escaped.
pub fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, ',' | '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pci_addresses() {
        assert_eq!(parse_pci_addr("0000:00:02.0"), Some((0x00, 0x02, 0)));
        assert_eq!(parse_pci_addr("0000:3b:00.1"), Some((0x3b, 0x00, 1)));
        assert_eq!(parse_pci_addr("bogus"), None);
    }

    #[test]
    fn probes_fixture_tree() {
        let base = std::env::temp_dir().join(format!("rbdt-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sys = base.join("sys");
        let proc = base.join("proc");
        std::fs::create_dir_all(sys.join("class/dmi/id")).unwrap();
        std::fs::create_dir_all(sys.join("devices/system/cpu/cpu0")).unwrap();
        std::fs::create_dir_all(sys.join("devices/system/cpu/cpu1")).unwrap();
        std::fs::create_dir_all(sys.join("bus/pci/devices/0000:00:02.0")).unwrap();
        std::fs::create_dir_all(sys.join("firmware/acpi/tables")).unwrap();
        std::fs::create_dir_all(&proc).unwrap();

        std::fs::write(sys.join("class/dmi/id/sys_vendor"), "Acme Corp\n").unwrap();
        std::fs::write(sys.join("class/dmi/id/product_name"), "Test Box\n").unwrap();
        std::fs::write(sys.join("devices/system/cpu/cpu0/online"), "1\n").unwrap();
        std::fs::write(sys.join("devices/system/cpu/cpu1/online"), "0\n").unwrap();
        std::fs::write(sys.join("bus/pci/devices/0000:00:02.0/vendor"), "0x8086\n").unwrap();
        std::fs::write(sys.join("bus/pci/devices/0000:00:02.0/device"), "0x1234\n").unwrap();
        std::fs::write(sys.join("bus/pci/devices/0000:00:02.0/class"), "0x030000\n").unwrap();
        std::fs::write(sys.join("firmware/acpi/tables/DSDT"), "x").unwrap();
        std::fs::write(sys.join("firmware/acpi/tables/FACP"), "x").unwrap();
        std::fs::write(
            proc.join("cmdline"),
            "BOOT_IMAGE=/vmlinuz console=ttyS0,115200\n",
        )
        .unwrap();
        std::fs::write(
            proc.join("iomem"),
            "00000000-0000-9ffff : System RAM\n000f0000-000fffff : Reserved\n",
        )
        .unwrap();
        std::fs::write(
            proc.join("cpuinfo"),
            "processor\t: 0\nmodel name\t: Test CPU\n",
        )
        .unwrap();

        let tree = probe_at(&sys, &proc);
        assert_eq!(tree.root.prop("model"), Some("\"Test Box\""));
        assert!(tree
            .root
            .prop("compatible")
            .unwrap()
            .contains("\"acme-corp,test-box\""));
        assert_eq!(tree.root.prop("generated-by"), Some(PROBE_MARKER));
        let names: Vec<&str> = tree.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["chosen", "memory@0", "cpus", "pci@0", "firmware"]
        );
        let chosen = &tree.root.children[0];
        assert_eq!(chosen.prop("stdout-path"), Some("\"ttyS0,115200\""));
        let cpus = &tree.root.children[2];
        assert_eq!(cpus.children.len(), 2);
        assert_eq!(cpus.children[0].prop("status"), Some("\"okay\""));
        assert_eq!(cpus.children[1].prop("status"), Some("\"disabled\""));
        let pci = &tree.root.children[3];
        assert_eq!(pci.children.len(), 1);
        assert_eq!(pci.children[0].prop("compatible"), Some("\"pci8086,1234\""));
        let fw = &tree.root.children[4];
        assert_eq!(fw.children[0].prop("tables"), Some("\"DSDT\", \"FACP\""));
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn missing_files_never_panic() {
        let base = std::env::temp_dir().join(format!("rbdt-probe-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let tree = probe_at(&base, &base);
        assert_eq!(tree.root.prop("model"), Some("\"unknown\""));
        assert!(!tree.root.children.is_empty());
        std::fs::remove_dir_all(&base).ok();
    }
}
