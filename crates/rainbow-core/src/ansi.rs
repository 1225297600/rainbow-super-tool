//! Minimal ANSI SGR helper shared by plugins and the UIs: plugins may put
//! truecolor escape sequences into `View::lines`; the TUI passes them straight
//! to the terminal, the GUI parses them into coloured egui text, and plain
//! text renderers strip them.

pub const RESET: &str = "\x1b[0m";

pub type Rgb = (u8, u8, u8);

/// Remove every ANSI escape sequence, leaving plain text.
pub fn strip_ansi(s: &str) -> String {
    parse_ansi(s).into_iter().map(|(t, _)| t).collect()
}

/// Split a line into `(text, optional foreground colour)` segments.
/// Adjacent segments with the same colour are merged; empty segments dropped.
pub fn parse_ansi(s: &str) -> Vec<(String, Option<Rgb>)> {
    let mut out: Vec<(String, Option<Rgb>)> = Vec::new();
    let mut color: Option<Rgb> = None;
    let mut buf = String::new();

    fn flush(out: &mut Vec<(String, Option<Rgb>)>, buf: &mut String, color: Option<Rgb>) {
        if buf.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.1 == color {
                last.0.push_str(buf);
                buf.clear();
                return;
            }
        }
        out.push((std::mem::take(buf), color));
    }

    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut fin = None;
                    for x in chars.by_ref() {
                        if ('@'..='~').contains(&x) {
                            fin = Some(x);
                            break;
                        }
                        params.push(x);
                    }
                    if fin == Some('m') {
                        flush(&mut out, &mut buf, color);
                        color = apply_sgr(&params, color);
                    }
                }
                Some(_) => {}
                None => break,
            }
            continue;
        }
        buf.push(c);
    }
    flush(&mut out, &mut buf, color);
    out
}

fn apply_sgr(params: &str, mut color: Option<Rgb>) -> Option<Rgb> {
    let nums: Vec<i64> = params
        .split(';')
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<i64>().unwrap_or(0))
        .collect();
    if nums.is_empty() {
        return None;
    }
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => color = None,
            1 | 2 | 3 | 4 | 22 | 23 | 24 => {}
            30..=37 => color = Some(basic((nums[i] - 30) as u8, false)),
            39 => color = None,
            40..=47 | 49 => {}
            90..=97 => color = Some(basic((nums[i] - 90) as u8, true)),
            38 => {
                if i + 1 < nums.len() && nums[i + 1] == 2 && i + 4 < nums.len() {
                    color = Some((
                        nums[i + 2].clamp(0, 255) as u8,
                        nums[i + 3].clamp(0, 255) as u8,
                        nums[i + 4].clamp(0, 255) as u8,
                    ));
                    i += 4;
                } else if i + 1 < nums.len() && nums[i + 1] == 5 && i + 2 < nums.len() {
                    color = Some(indexed(nums[i + 2].clamp(0, 255) as u8));
                    i += 2;
                }
            }
            _ => {}
        }
        i += 1;
    }
    color
}

fn basic(idx: u8, bright: bool) -> Rgb {
    let table: [(u8, u8, u8); 8] = [
        (0x00, 0x00, 0x00),
        (0xcd, 0x31, 0x31),
        (0x0d, 0xbc, 0x79),
        (0xe5, 0xe5, 0x10),
        (0x24, 0x72, 0xc8),
        (0xbc, 0x3f, 0xbc),
        (0x11, 0xa8, 0xcd),
        (0xe5, 0xe5, 0xe5),
    ];
    let (r, g, b) = table[(idx as usize).min(7)];
    if bright {
        (
            r.saturating_add(0x40),
            g.saturating_add(0x40),
            b.saturating_add(0x40),
        )
    } else {
        (r, g, b)
    }
}

fn indexed(n: u8) -> Rgb {
    match n {
        0..=7 => basic(n, false),
        8..=15 => basic(n - 8, true),
        16..=231 => {
            let n = n - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let f = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (f(r), f(g), f(b))
        }
        _ => {
            let v = 8 + (n - 232) * 10;
            (v, v, v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_parses_truecolor() {
        let line = "\x1b[38;2;255;45;85mERR\x1b[0m plain \x1b[38;2;52;199;89mOK\x1b[0m";
        assert_eq!(strip_ansi(line), "ERR plain OK");
        let segs = parse_ansi(line);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0], ("ERR".to_string(), Some((255, 45, 85))));
        assert_eq!(segs[1], (" plain ".to_string(), None));
        assert_eq!(segs[2], ("OK".to_string(), Some((52, 199, 89))));
    }

    #[test]
    fn handles_plain_and_unknown_escapes() {
        assert_eq!(parse_ansi("no escapes"), vec![("no escapes".into(), None)]);
        assert_eq!(strip_ansi("a\x1b[2Kb\x1b[?25lc"), "abc");
        assert_eq!(strip_ansi("x\x1b[39my"), "xy");
        assert_eq!(
            parse_ansi("\x1b[31mred\x1b[39m"),
            vec![("red".to_string(), Some(basic(1, false)))]
        );
        assert_eq!(parse_ansi(""), vec![]);
    }

    #[test]
    fn merges_same_color_segments() {
        let segs = parse_ansi("a\x1b[1mb");
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].0, "ab");
    }
}
