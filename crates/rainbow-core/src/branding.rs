//! Brand mark: the character-art "R" built from z/z/l/+/w/h/y with 45-degree
//! rainbow stripes. The art itself lives in `assets/branding/logo.txt`, which
//! `scripts/gen-logo.py` generates together with the Windows icon.

use crate::i18n::t;

/// Plain art (9 lines, 8 columns).
pub const LOGO: &str = include_str!("../../../assets/branding/logo.txt");

/// 7 stripe colours, red -> violet; stripe index = (row + col) % 7.
pub const PALETTE: [(u8, u8, u8); 7] = [
    (0xff, 0x2d, 0x55),
    (0xff, 0x95, 0x00),
    (0xff, 0xe6, 0x20),
    (0x34, 0xc7, 0x59),
    (0x32, 0xad, 0xe6),
    (0x5e, 0x5c, 0xe6),
    (0xbf, 0x5a, 0xf2),
];

/// ANSI 24-bit coloured art (trailing newline included).
pub fn logo_ansi() -> String {
    let mut out = String::new();
    for (r, line) in LOGO.lines().enumerate() {
        for (c, ch) in line.chars().enumerate() {
            if ch == ' ' {
                out.push(' ');
            } else {
                let (rr, gg, bb) = PALETTE[(r + c) % 7];
                out.push_str(&format!("\x1b[38;2;{rr};{gg};{bb}m{ch}"));
            }
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

/// Whether colour output is appropriate for stdout.
pub fn stdout_color() -> bool {
    use std::io::IsTerminal;
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    std::io::stdout().is_terminal()
}

/// Print the company block used on "special" surfaces only: install success,
/// version / about, author info.
pub fn print_about(color: bool) {
    if color {
        print!("{}", logo_ansi());
    } else {
        print!("{LOGO}");
    }
    println!();
    println!(
        "{} {} — {}",
        crate::version::APP_NAME,
        crate::version::VERSION,
        t("system toolbox", "系统工具箱")
    );
    println!("{}: {}", t("Author", "作者"), crate::version::AUTHOR);
    println!("{}: {}", t("Repository", "仓库"), crate::version::REPO_URL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_uses_only_the_handle_characters() {
        for ch in LOGO.chars() {
            assert!("zzl+why \n".contains(ch), "unexpected char {ch:?}");
        }
        assert_eq!(LOGO.lines().count(), 9);
    }

    #[test]
    fn ansi_version_strips_back_to_the_plain_art() {
        let ansi = logo_ansi();
        let stripped: String = {
            let mut s = String::new();
            let mut in_esc = false;
            for ch in ansi.chars() {
                if ch == '\x1b' {
                    in_esc = true;
                } else if in_esc {
                    if ch == 'm' {
                        in_esc = false;
                    }
                } else {
                    s.push(ch);
                }
            }
            s
        };
        assert_eq!(stripped, LOGO);
    }
}
