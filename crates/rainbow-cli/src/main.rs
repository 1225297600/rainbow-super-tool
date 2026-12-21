mod tui;

use rainbow_core::audit;
use rainbow_core::branding;
use rainbow_core::confirm;
use rainbow_core::i18n::{self, t};
use rainbow_core::plugin::{index as pindex, manager};
use rainbow_core::settings;
use rainbow_core::update;
use rainbow_core::version as ver;
use rainbow_core::view::View;
use serde_json::json;
use std::io::{IsTerminal, Write};

fn print_help() {
    println!(
        "{name} {version} — {desc}",
        name = ver::BIN_CLI,
        version = ver::VERSION,
        desc = t(
            "Rainbow Super Tool command line",
            "Rainbow Super Tool 命令行"
        )
    );
    println!();
    println!("USAGE:");
    println!(
        "  rbt                      {} ({})",
        t(
            "start the menuconfig-style TUI",
            "启动 menuconfig 风格交互界面"
        ),
        t("no args", "无参数")
    );
    println!(
        "  rbt version              {}",
        t("version + author (with logo)", "版本与作者信息（带 logo）")
    );
    println!("  rbt sysinfo [--once] [--watch] [--interval MS] [--json]");
    println!(
        "                           {}",
        t(
            "system information from the default plugin",
            "系统信息（默认插件）"
        )
    );
    println!("  rbt plugin list [--json]");
    println!("  rbt plugin install <id> [--yes]");
    println!("  rbt plugin install-file <path.rbtp> [--yes]");
    println!("  rbt plugin uninstall <id> --confirm <id>");
    println!("  rbt plugin run <id> [--json]");
    println!("  rbt plugin action <id> <action> [--arg '<json>'] [--yes]");
    println!(
        "                           {}",
        t(
            "e.g. stress-test start: --targets cpu,mem --intensity 30 --duration 60",
            "如 stress-test start: --targets cpu,mem --intensity 30 --duration 60"
        )
    );
    println!("  rbt log [--tail N] [--json]");
    println!("  rbt update check [--json]");
    println!("  rbt update download [--yes]");
    println!(
        "  rbt update apply --confirm INSTALL   {}",
        t("(reserved)", "（预留）")
    );
    println!(
        "  rbt lang                 {}",
        t(
            "which language is active (RBST_LANG=zh|en, not persisted)",
            "当前语言（RBST_LANG=zh|en，不落盘）"
        )
    );
}

fn main() {
    i18n::apply_env();
    {
        let st = settings::load();
        st.apply_proxy_env();
        st.apply_lang();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run(&args);
    std::process::exit(code);
}

fn run(args: &[String]) -> i32 {
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    match cmd {
        "" => tui::run(),
        "-h" | "--help" | "help" => {
            print_help();
            0
        }
        "-V" | "--version" | "version" => {
            branding::print_about(branding::stdout_color() && !has_flag(args, "--no-color"));
            0
        }
        "about" => {
            branding::print_about(branding::stdout_color() && !has_flag(args, "--no-color"));
            println!(
                "{}: {}",
                t("Data directory", "数据目录"),
                rainbow_core::paths::data_dir().display()
            );
            0
        }
        "sysinfo" => cmd_sysinfo(args),
        "plugin" => cmd_plugin(args),
        "log" => cmd_log(args),
        "update" => cmd_update(args),
        "lang" => {
            println!(
                "RBST_LANG={} (zh = Chinese, anything else = English)",
                if i18n::is_zh() { "zh" } else { "en" }
            );
            0
        }
        other => {
            eprintln!("unknown command '{other}'. Try: rbt --help");
            2
        }
    }
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

fn actor() -> &'static str {
    "cli"
}

fn bootstrap() {
    manager::ensure_bundled(actor());
}

fn poll_params() -> serde_json::Value {
    json!({
        "lang": if i18n::is_zh() { "zh" } else { "en" },
        "toolbox_version": ver::VERSION,
        "data_dir": rainbow_core::paths::data_dir().display().to_string(),
        "installed_plugins": manager::installed().len(),
    })
}

fn spawn_sysinfo() -> Result<rainbow_core::PluginProc, String> {
    let Some(plugin) = manager::find("system-info") else {
        return Err(t(
            "system-info plugin is not installed (rbt plugin install system-info)",
            "system-info 插件未安装（rbt plugin install system-info）",
        )
        .to_string());
    };
    let manifest = rainbow_core::PluginManifest::load(&plugin.dir)?;
    rainbow_core::PluginProc::spawn(&plugin.dir, &manifest)
}

fn cmd_sysinfo(args: &[String]) -> i32 {
    bootstrap();
    let json_out = has_flag(args, "--json");
    let watch = has_flag(args, "--watch");
    let stdout_tty = std::io::stdout().is_terminal();
    let interval = flag_value(args, "--interval")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_else(|| settings::load().refresh())
        .max(200);
    let mut proc = match spawn_sysinfo() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if json_out {
        match proc.poll_view(poll_params()) {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        }
        return 0;
    }
    let color = stdout_tty && !has_flag(args, "--no-color");
    if !watch || !stdout_tty {
        match proc.poll_view(poll_params()) {
            Ok(v) => print_view_plain(&v, color),
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        }
        return 0;
    }
    // --watch on a TTY: top-style loop, q / Ctrl-C exits
    use crossterm::cursor::{Hide, MoveTo, Show};
    use crossterm::event::{self, Event, KeyCode, KeyModifiers};
    use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
    use crossterm::{execute, queue};
    let mut out = std::io::stdout();
    if let Err(e) = terminal::enable_raw_mode() {
        eprintln!("{e}");
        return 1;
    }
    let _ = execute!(out, EnterAlternateScreen, Hide);
    loop {
        let frame = match proc.poll_view(poll_params()) {
            Ok(v) => print_view_plain_str(&v, true),
            Err(e) => e,
        };
        let _ = queue!(out, MoveTo(0, 0), Clear(ClearType::All));
        let _ = write!(out, "{frame}");
        let _ = out.flush();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(interval);
        let mut quit = false;
        while std::time::Instant::now() < deadline {
            let left = deadline - std::time::Instant::now();
            if event::poll(left).unwrap_or(false) {
                if let Event::Key(k) = event::read().unwrap_or(Event::FocusLost) {
                    let ctrl_c = k.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('C'));
                    if matches!(k.code, KeyCode::Char('q') | KeyCode::Esc) || ctrl_c {
                        quit = true;
                        break;
                    }
                }
            }
        }
        if quit {
            break;
        }
    }
    let _ = execute!(out, Show, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
    0
}

fn print_view_plain(v: &View, color: bool) {
    print!("{}", print_view_plain_str(v, color));
}

fn print_view_plain_str(v: &View, color: bool) -> String {
    let mut out = String::new();
    if color {
        out.push_str(&format!("\x1b[1;36m{}\x1b[0m\n", v.title));
    } else {
        out.push_str(&format!("{}\n", v.title));
    }
    for sec in &v.sections {
        if color {
            out.push_str(&format!("\n\x1b[1;33m[{}]\x1b[0m\n", sec.title));
        } else {
            out.push_str(&format!("\n[{}]\n", sec.title));
        }
        let w = sec
            .rows
            .iter()
            .map(|r| r.label.chars().count())
            .chain(sec.meters.iter().map(|m| m.label.chars().count()))
            .max()
            .unwrap_or(0);
        for row in &sec.rows {
            let note = if row.note.is_empty() {
                String::new()
            } else if color {
                format!("  \x1b[2m({})\x1b[0m", row.note)
            } else {
                format!("  ({})", row.note)
            };
            if color {
                out.push_str(&format!(
                    "\x1b[32m{:w$}\x1b[0m  {}{}\n",
                    row.label,
                    row.value,
                    note,
                    w = w
                ));
            } else {
                out.push_str(&format!("{:w$}  {}{}\n", row.label, row.value, note, w = w));
            }
        }
        for m in &sec.meters {
            let frac = m.fraction();
            let width = 24usize;
            let filled = (frac * width as f32).round() as usize;
            let bar: String = "█".repeat(filled) + &"░".repeat(width - filled);
            if color {
                let col = if frac > 0.9 {
                    "31"
                } else if frac > 0.75 {
                    "33"
                } else {
                    "32"
                };
                out.push_str(&format!(
                    "\x1b[32m{:w$}\x1b[0m  \x1b[{col}m{bar}\x1b[0m {}\n",
                    m.label,
                    m.default_text(),
                    w = w
                ));
            } else {
                out.push_str(&format!(
                    "{:w$}  {} {}\n",
                    m.label,
                    bar,
                    m.default_text(),
                    w = w
                ));
            }
        }
    }
    // charts: sparklines
    for c in &v.charts {
        let unit = if c.unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", c.unit)
        };
        if color {
            out.push_str(&format!("\n\x1b[1;36m{{{}}}{unit}\x1b[0m\n", c.title));
        } else {
            out.push_str(&format!("\n{{{}}}{unit}\n", c.title));
        }
        for s in &c.series {
            let (lo, hi) = s.min_max().unwrap_or((0.0, 0.0));
            out.push_str(&format!(
                "  {:<10} {}  last {:.1}  min {lo:.1} max {hi:.1}\n",
                s.name,
                s.sparkline(40),
                s.last().unwrap_or(0.0)
            ));
        }
    }
    out
}

fn cmd_plugin(args: &[String]) -> i32 {
    bootstrap();
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("list");
    let rest = if args.len() > 2 { &args[2..] } else { &[][..] };
    match sub {
        "list" | "ls" => {
            let list = manager::installed();
            if has_flag(rest, "--json") {
                let items: Vec<_> = list
                    .iter()
                    .map(|p| {
                        json!({
                            "id": p.manifest.id, "name": p.manifest.name, "version": p.manifest.version,
                            "description": p.manifest.description, "default": p.manifest.default,
                            "dir": p.dir.display().to_string(),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&items).unwrap());
            } else {
                println!("{} ({}):", t("Installed plugins", "已安装插件"), list.len());
                for p in &list {
                    println!(
                        "  {:<16} {:<10} {}{}",
                        p.manifest.id,
                        p.manifest.version,
                        p.manifest.description,
                        if p.manifest.default { " [default]" } else { "" }
                    );
                }
            }
            0
        }
        "install" => {
            let Some(id) = rest.first().map(|s| s.as_str()) else {
                eprintln!("usage: rbt plugin install <id> [--yes]");
                return 2;
            };
            if let Err(e) = confirm::check(
                "plugin.install",
                id,
                has_flag(rest, "--yes"),
                flag_value(rest, "--confirm"),
            ) {
                eprintln!("{e}");
                audit::log(actor(), "plugin.install", id, "refused", &e);
                return 1;
            }
            let s = settings::load();
            match pindex::install_from_index(&s, id, actor()) {
                Ok(m) => {
                    println!("{} {} v{}", t("installed", "已安装"), m.id, m.version);
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "install-file" | "install_file" => {
            let Some(path) = rest.first().map(|s| s.as_str()) else {
                eprintln!("usage: rbt plugin install-file <path.rbtp> [--yes]");
                return 2;
            };
            if let Err(e) = confirm::check(
                "plugin.install",
                path,
                has_flag(rest, "--yes"),
                flag_value(rest, "--confirm"),
            ) {
                eprintln!("{e}");
                audit::log(actor(), "plugin.install", path, "refused", &e);
                return 1;
            }
            match manager::install_from_file(std::path::Path::new(path), actor()) {
                Ok(m) => {
                    println!("{} {} v{}", t("installed", "已安装"), m.id, m.version);
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "uninstall" | "remove" | "rm" => {
            let Some(id) = rest.first().map(|s| s.as_str()) else {
                eprintln!("usage: rbt plugin uninstall <id> --confirm <id>");
                return 2;
            };
            if let Err(e) =
                confirm::check("plugin.uninstall", id, false, flag_value(rest, "--confirm"))
            {
                eprintln!("{e}");
                audit::log(actor(), "plugin.uninstall", id, "refused", &e);
                return 1;
            }
            match manager::uninstall(id, actor()) {
                Ok(()) => {
                    println!(
                        "{} {} — {}",
                        t("uninstalled", "已卸载"),
                        id,
                        t(
                            "please restart the program for the change to take effect",
                            "请重启程序使卸载生效"
                        )
                    );
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "action" => {
            let (Some(id), Some(name)) = (
                rest.first().map(|s| s.as_str()),
                rest.get(1).map(|s| s.as_str()),
            ) else {
                eprintln!(
                    "usage: rbt plugin action <id> <action> [--arg '<json>'] [--targets cpu,mem] [--intensity N] [--duration S] [--yes]"
                );
                return 2;
            };
            let audit_action = match name {
                "start" => "stress.start",
                "stop" => "stress.stop",
                _ => "plugin.action",
            };
            if let Err(e) = confirm::check(
                audit_action,
                id,
                has_flag(rest, "--yes"),
                flag_value(rest, "--confirm"),
            ) {
                eprintln!("{e}");
                audit::log(actor(), audit_action, id, "refused", &e);
                return 1;
            }
            let arg: serde_json::Value = if let Some(raw) = flag_value(rest, "--arg") {
                match serde_json::from_str(raw) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("bad --arg JSON: {e}");
                        return 2;
                    }
                }
            } else if name == "start" {
                let targets: Vec<String> = flag_value(rest, "--targets")
                    .map(|s| {
                        s.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .unwrap_or_else(|| vec!["cpu".to_string()]);
                let mut v = json!({"targets": targets});
                if let Some(n) = flag_value(rest, "--intensity").and_then(|s| s.parse::<u32>().ok())
                {
                    v["intensity"] = json!(n);
                }
                if let Some(n) = flag_value(rest, "--duration").and_then(|s| s.parse::<u64>().ok())
                {
                    v["duration_s"] = json!(n);
                }
                v
            } else {
                json!({})
            };
            let Some(p) = manager::find(id) else {
                eprintln!("plugin '{id}' is not installed");
                return 1;
            };
            let Ok(m) = rainbow_core::PluginManifest::load(&p.dir) else {
                eprintln!("bad manifest");
                return 1;
            };
            let mut proc = match rainbow_core::PluginProc::spawn(&p.dir, &m) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("{e}");
                    return 1;
                }
            };
            match proc.action(name, arg) {
                Ok(v) => {
                    let detail = serde_json::to_string(&v).unwrap_or_default();
                    audit::log(actor(), audit_action, id, "ok", &detail);
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or(detail));
                    // For `start` actions (stress test), stay attached and print live
                    // views until the plugin reports it stopped (duration elapsed).
                    // The plugin process only lives as long as this one does.
                    if v.get("started").and_then(|x| x.as_bool()) == Some(true) {
                        let color =
                            std::io::stdout().is_terminal() && !has_flag(rest, "--no-color");
                        let tty = std::io::stdout().is_terminal();
                        let interval = settings::load().refresh();
                        loop {
                            std::thread::sleep(std::time::Duration::from_millis(interval));
                            let Ok(view) = proc.poll_view(poll_params()) else {
                                break;
                            };
                            if tty {
                                print!("\x1b[2J\x1b[H");
                            }
                            print_view_plain(&view, color);
                            let st = proc.action("status", json!({})).unwrap_or(json!({}));
                            if st.get("running").and_then(|x| x.as_bool()) != Some(true) {
                                break;
                            }
                            let _ = std::io::Write::flush(&mut std::io::stdout());
                        }
                    }
                    0
                }
                Err(e) => {
                    audit::log(actor(), audit_action, id, "error", &e);
                    eprintln!("{e}");
                    1
                }
            }
        }
        "run" => {
            let Some(id) = rest.first().map(|s| s.as_str()) else {
                eprintln!("usage: rbt plugin run <id> [--json]");
                return 2;
            };
            let Some(p) = manager::find(id) else {
                eprintln!("plugin '{id}' is not installed");
                return 1;
            };
            let Ok(m) = rainbow_core::PluginManifest::load(&p.dir) else {
                eprintln!("bad manifest");
                return 1;
            };
            let mut proc = match rainbow_core::PluginProc::spawn(&p.dir, &m) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("{e}");
                    return 1;
                }
            };
            match proc.poll_view(poll_params()) {
                Ok(v) => {
                    if has_flag(rest, "--json") {
                        println!("{}", serde_json::to_string_pretty(&v).unwrap());
                    } else {
                        print_view_plain(&v, branding::stdout_color());
                    }
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "bundled" => {
            for p in manager::bundled_packages() {
                println!("{}", p.display());
            }
            0
        }
        _ => {
            eprintln!("unknown plugin subcommand '{sub}'");
            2
        }
    }
}

fn cmd_log(args: &[String]) -> i32 {
    let n = flag_value(args, "--tail")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(20);
    let entries = audit::tail(n);
    if has_flag(args, "--json") {
        println!("{}", serde_json::to_string_pretty(&entries).unwrap());
    } else {
        for e in &entries {
            println!("{}", audit::format_line(e));
        }
        if entries.is_empty() {
            println!("{}", t("(no log entries yet)", "（暂无日志）"));
        }
    }
    0
}

fn cmd_update(args: &[String]) -> i32 {
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("check");
    let rest = if args.len() > 2 { &args[2..] } else { &[][..] };
    let s = settings::load();
    match sub {
        "check" => match update::check(&s) {
            Ok(update::Check::UpToDate { current, latest }) => {
                if has_flag(rest, "--json") {
                    println!(
                        "{}",
                        json!({"status":"up_to_date","current":current,"latest":latest})
                    );
                } else {
                    println!(
                        "{} ({current}, latest {latest})",
                        t("already up to date", "已是最新版本")
                    );
                }
                0
            }
            Ok(update::Check::Available(info)) => {
                if has_flag(rest, "--json") {
                    println!("{}", serde_json::to_string_pretty(&info).unwrap());
                } else {
                    println!(
                        "{}: {} -> {}",
                        t("update available", "有可用更新"),
                        ver::VERSION,
                        info.version
                    );
                    if !info.notes.is_empty() {
                        println!("{}\n{}", t("Notes:", "更新说明："), info.notes);
                    }
                    for a in &info.assets {
                        if a.platform == rainbow_core::util::platform_tag() {
                            println!("{}: {} ({})", t("this platform", "本平台"), a.name, a.url);
                        }
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "download" => {
            if let Err(e) = confirm::check(
                "update.download",
                "",
                has_flag(rest, "--yes"),
                flag_value(rest, "--confirm"),
            ) {
                eprintln!("{e}");
                return 1;
            }
            let tty = std::io::stdout().is_terminal();
            if tty {
                print!("{} …", t("Fetching update info", "正在获取更新信息"));
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            let mut last_bucket = u64::MAX;
            let res = update::fetch(&s).and_then(|info| {
                let mut cb = |done: u64, total: Option<u64>| {
                    let pct = update::progress_percent(done, total).unwrap_or(0.0) as u64;
                    let bucket = pct / 10;
                    if tty {
                        print!(
                            "\r{} {:>3}% ({:.1} MiB)   ",
                            t("Downloading", "下载中"),
                            pct,
                            done as f64 / 1_048_576.0
                        );
                        let _ = std::io::Write::flush(&mut std::io::stdout());
                    } else if bucket != last_bucket {
                        last_bucket = bucket;
                        println!("{}%", pct);
                    }
                };
                update::download_with_progress(&info, actor(), &mut cb)
            });
            if tty {
                println!();
            }
            match res {
                Ok(p) => {
                    println!("{}: {}", t("downloaded", "已下载"), p.display());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "apply" => {
            if let Err(e) =
                confirm::check("update.install", "", false, flag_value(rest, "--confirm"))
            {
                eprintln!("{e}");
                audit::log(actor(), "update.install", "", "refused", &e);
                return 1;
            }
            // reserved: find the newest downloaded installer and report
            let dir = rainbow_core::paths::downloads_dir();
            let newest = std::fs::read_dir(&dir).ok().and_then(|rd| {
                rd.flatten()
                    .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
                    .map(|e| e.path())
            });
            match newest {
                Some(p) => match update::install(&p, actor()) {
                    Ok(msg) => {
                        println!("{msg}");
                        0
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                },
                None => {
                    eprintln!(
                        "{}",
                        t(
                            "nothing downloaded yet (run: rbt update download)",
                            "还没有下载过安装包（先 rbt update download）"
                        )
                    );
                    1
                }
            }
        }
        _ => {
            eprintln!("unknown update subcommand '{sub}'");
            2
        }
    }
}
