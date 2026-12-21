//! Flattened device tree (DTB/FDT) parser and .dts writer, plus a reader for
//! the live `/proc/device-tree` directory tree. Self-contained: no `dtc`
//! binary required to display or export the device tree.

use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    /// Properties already formatted as DTS values (e.g. `"rk3588"` or `<0x2>`).
    pub props: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn prop(&self, name: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn count(&self) -> (usize, usize) {
        let mut nodes = 1usize;
        let mut props = self.props.len();
        for c in &self.children {
            let (n, p) = c.count();
            nodes += n;
            props += p;
        }
        (nodes, props)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub root: Node,
    pub size: usize,
}

fn be_u32(b: &[u8], off: usize) -> Result<u32, String> {
    b.get(off..off + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("truncated FDT at offset {off}"))
}

fn escape_str(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Format one raw property value the way `dtc` prints it (string list, cell
/// array or byte array).
pub fn format_prop_value(val: &[u8]) -> String {
    if val.is_empty() {
        return String::new();
    }
    if val == [0] {
        return "\"\"".to_string();
    }
    if val.last() == Some(&0) && val.iter().all(|&b| b == 0 || (0x20..0x7f).contains(&b)) {
        let parts: Vec<&[u8]> = val[..val.len() - 1].split(|&b| b == 0).collect();
        if !parts.is_empty() && parts.iter().all(|p| !p.is_empty()) {
            return parts
                .iter()
                .map(|p| format!("\"{}\"", escape_str(&String::from_utf8_lossy(p))))
                .collect::<Vec<_>>()
                .join(", ");
        }
    }
    if val.len() % 4 == 0 {
        let cells: Vec<String> = val
            .chunks(4)
            .map(|c| format!("0x{:x}", u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
            .collect();
        return format!("<{}>", cells.join(" "));
    }
    let bytes: Vec<String> = val.iter().map(|b| format!("{b:02x}")).collect();
    format!("[{}]", bytes.join(" "))
}

/// Parse a binary FDT (devicetree blob) into a tree.
pub fn parse_fdt(blob: &[u8]) -> Result<Tree, String> {
    if blob.len() < 40 {
        return Err("FDT blob is too small".into());
    }
    let magic = be_u32(blob, 0)?;
    if magic != 0xd00d_feed {
        return Err(format!("bad FDT magic 0x{magic:08x}"));
    }
    let totalsize = be_u32(blob, 4)? as usize;
    let off_struct = be_u32(blob, 8)? as usize;
    let off_strings = be_u32(blob, 12)? as usize;
    let size_strings = be_u32(blob, 32)? as usize;
    let size_struct = be_u32(blob, 36)? as usize;
    if totalsize > blob.len() || off_struct >= blob.len() || off_strings > blob.len() {
        return Err("FDT header offsets are out of range".into());
    }
    let struct_end = (off_struct + size_struct).min(blob.len());
    let strings_end = (off_strings + size_strings).min(blob.len());
    let mut cursor = off_struct;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;

    while cursor + 4 <= struct_end {
        let token = be_u32(blob, cursor)?;
        cursor += 4;
        match token {
            0x4 => {} // NOP
            0x1 => {
                // BEGIN_NODE
                let start = cursor;
                while cursor < struct_end && blob[cursor] != 0 {
                    cursor += 1;
                }
                if cursor >= struct_end {
                    return Err("unterminated node name in FDT".into());
                }
                let name = String::from_utf8_lossy(&blob[start..cursor]).to_string();
                cursor += 1;
                // Node names (including the terminating NUL) are padded to a
                // 4-byte boundary relative to the start of the struct block.
                cursor = off_struct + ((cursor - off_struct + 3) & !3);
                if stack.is_empty() {
                    root = Some(Node {
                        name,
                        props: Vec::new(),
                        children: Vec::new(),
                    });
                } else {
                    stack.push(Node {
                        name,
                        props: Vec::new(),
                        children: Vec::new(),
                    });
                }
                // The first BEGIN_NODE creates the root and never pushes; it
                // must be tracked on the stack too so its END_NODE closes it.
                if root.is_some() && stack.is_empty() {
                    stack.push(root.take().unwrap());
                }
            }
            0x2 => {
                // END_NODE
                let Some(node) = stack.pop() else {
                    return Err("unbalanced END_NODE in FDT".into());
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            0x3 => {
                // PROP
                if cursor + 8 > struct_end {
                    return Err("truncated property header in FDT".into());
                }
                let len = be_u32(blob, cursor)? as usize;
                let nameoff = be_u32(blob, cursor + 4)? as usize;
                cursor += 8;
                let data_end = cursor
                    .checked_add(len)
                    .filter(|&e| e <= struct_end)
                    .ok_or("property value out of range in FDT")?;
                let name_start = off_strings + nameoff;
                if name_start >= strings_end {
                    return Err("property name offset out of range in FDT".into());
                }
                let mut name_end = name_start;
                while name_end < strings_end && blob[name_end] != 0 {
                    name_end += 1;
                }
                let pname = String::from_utf8_lossy(&blob[name_start..name_end]).to_string();
                let value = format_prop_value(&blob[cursor..data_end]);
                // Property values are padded to a 4-byte boundary as well.
                cursor = off_struct + ((data_end - off_struct + 3) & !3);
                let Some(node) = stack.last_mut() else {
                    return Err("property outside any node in FDT".into());
                };
                node.props.push((pname, value));
            }
            0x9 => break, // END
            other => return Err(format!("unknown FDT token 0x{other:x}")),
        }
    }
    let root = root.ok_or("FDT contains no root node")?;
    Ok(Tree {
        root,
        size: totalsize.min(blob.len()),
    })
}

/// Read the live device tree exposed by the kernel as a directory tree
/// (`/proc/device-tree` or `/sys/firmware/devicetree/base`).
pub fn parse_live_tree(base: &Path) -> Result<Tree, String> {
    let root = read_node_dir(base, "/", 0)?;
    Ok(Tree { root, size: 0 })
}

fn read_node_dir(dir: &Path, name: &str, depth: usize) -> Result<Node, String> {
    if depth > 32 {
        return Err("device tree is nested too deeply".into());
    }
    let mut node = Node {
        name: name.to_string(),
        props: Vec::new(),
        children: Vec::new(),
    };
    let rd = std::fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let ename = e.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            node.children.push(read_node_dir(&path, &ename, depth + 1)?);
        } else {
            let bytes =
                std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            node.props.push((ename, format_prop_value(&bytes)));
        }
    }
    Ok(node)
}

/// Render the tree as a complete `.dts` source file.
pub fn render_dts(tree: &Tree) -> String {
    let mut out = String::from("/dts-v1/;\n\n");
    write_node(&mut out, &tree.root, 0);
    out
}

fn valid_dts_name(name: &str) -> String {
    // Node/property names are emitted directly; replace whitespace that would
    // break the syntax (live tree names never contain it, but be safe).
    name.chars()
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect()
}

fn write_node(out: &mut String, node: &Node, depth: usize) {
    let indent = "    ".repeat(depth);
    let name = if depth == 0 && (node.name.is_empty() || node.name == "/") {
        "/".to_string()
    } else {
        valid_dts_name(&node.name)
    };
    out.push_str(&format!("{indent}{name} {{\n"));
    for (k, v) in &node.props {
        let key = valid_dts_name(k);
        if v.is_empty() {
            out.push_str(&format!("{indent}    {key};\n"));
        } else {
            out.push_str(&format!("{indent}    {key} = {v};\n"));
        }
    }
    for c in &node.children {
        write_node(out, c, depth + 1);
    }
    out.push_str(&format!("{indent}}};\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid FDT blob: / { model = "test,board"; #address-cells = <2>; node@0 { status = "okay"; }; }
    pub fn sample_blob() -> Vec<u8> {
        fn prop(st: &mut Vec<u8>, nameoff: u32, val: &[u8]) {
            st.extend_from_slice(&3u32.to_be_bytes());
            st.extend_from_slice(&(val.len() as u32).to_be_bytes());
            st.extend_from_slice(&nameoff.to_be_bytes());
            st.extend_from_slice(val);
            while st.len() % 4 != 0 {
                st.push(0);
            }
        }
        fn tok(st: &mut Vec<u8>, t: u32) {
            st.extend_from_slice(&t.to_be_bytes());
        }
        let strings = b"model\0#address-cells\0status\0";
        let mut st: Vec<u8> = Vec::new();
        tok(&mut st, 1);
        st.extend_from_slice(b"\0\0\0\0");
        prop(&mut st, 0, b"test,board\0");
        prop(&mut st, 6, &[0, 0, 0, 2]);
        tok(&mut st, 1);
        st.extend_from_slice(b"node@0\0");
        while st.len() % 4 != 0 {
            st.push(0);
        }
        prop(&mut st, 21, b"okay\0");
        tok(&mut st, 2);
        tok(&mut st, 2);
        tok(&mut st, 9);
        let off_strings = 40usize;
        let off_struct = (off_strings + strings.len() + 3) & !3;
        let totalsize = off_struct + st.len();
        let mut blob = Vec::with_capacity(totalsize);
        blob.extend_from_slice(&0xd00dfeedu32.to_be_bytes());
        blob.extend_from_slice(&(totalsize as u32).to_be_bytes());
        blob.extend_from_slice(&(off_struct as u32).to_be_bytes());
        blob.extend_from_slice(&(off_strings as u32).to_be_bytes());
        blob.extend_from_slice(&40u32.to_be_bytes());
        blob.extend_from_slice(&17u32.to_be_bytes());
        blob.extend_from_slice(&16u32.to_be_bytes());
        blob.extend_from_slice(&0u32.to_be_bytes());
        blob.extend_from_slice(&(strings.len() as u32).to_be_bytes());
        blob.extend_from_slice(&(st.len() as u32).to_be_bytes());
        blob.extend_from_slice(strings);
        blob.resize(off_struct, 0);
        blob.extend_from_slice(&st);
        blob
    }

    #[test]
    fn formats_values_like_dtc() {
        assert_eq!(
            format_prop_value(b"rockchip,rk3588\0"),
            "\"rockchip,rk3588\""
        );
        assert_eq!(format_prop_value(b"a\0b\0"), "\"a\", \"b\"");
        assert_eq!(format_prop_value(&[0, 0, 0, 2]), "<0x2>");
        assert_eq!(format_prop_value(&[0, 0, 0, 1, 0, 0, 0, 2]), "<0x1 0x2>");
        assert_eq!(format_prop_value(&[1, 2, 3]), "[01 02 03]");
        assert_eq!(format_prop_value(&[0]), "\"\"");
        assert_eq!(format_prop_value(&[]), "");
    }

    #[test]
    fn parses_fdt_blob_and_renders_dts() {
        let blob = sample_blob();
        let tree = parse_fdt(&blob).unwrap();
        assert_eq!(tree.root.name, "");
        let (nodes, props) = tree.root.count();
        assert_eq!((nodes, props), (2, 3));
        assert_eq!(tree.root.prop("model"), Some("\"test,board\""));
        assert_eq!(tree.root.prop("#address-cells"), Some("<0x2>"));
        assert_eq!(tree.root.children[0].name, "node@0");
        assert_eq!(tree.root.children[0].prop("status"), Some("\"okay\""));
        let dts = render_dts(&tree);
        assert!(dts.starts_with("/dts-v1/;"));
        assert!(dts.contains("model = \"test,board\";"));
        assert!(dts.contains("#address-cells = <0x2>;"));
        assert!(dts.contains("node@0 {"));
        assert!(dts.contains("status = \"okay\";"));
        assert!(dts.matches('{').count() == dts.matches('}').count());
    }

    #[test]
    fn rejects_garbage_blob() {
        assert!(parse_fdt(b"not a dtb").is_err());
        assert!(parse_fdt(&[0; 64]).is_err());
    }
}
