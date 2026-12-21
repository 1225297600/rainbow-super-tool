//! Second-confirmation policy for destructive operations.
//!
//! `Simple`       -> user answers y/N (interactive) or passes `--yes` (CLI).
//! `Typed(token)` -> user must type the exact token; CLI scripts must pass
//!                   `--confirm <token>`. A bare "y" is never enough.
//! `None`         -> read-only op, no prompt.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Requirement {
    None,
    Simple,
    Typed(String),
}

impl Requirement {
    pub fn is_destructive(&self) -> bool {
        !matches!(self, Requirement::None)
    }
}

/// `action` uses the same ids that go into the audit log.
pub fn requirement(action: &str, target: &str) -> Requirement {
    match action {
        "plugin.install" | "plugin.update" | "update.download" | "settings.save" => {
            Requirement::Simple
        }
        // Starting a hardware stress test loads the machine: confirm first.
        "stress.start" => Requirement::Simple,
        "plugin.uninstall" => Requirement::Typed(target.to_string()),
        "config.reset" => Requirement::Typed("RESET".into()),
        "cache.purge" => Requirement::Typed("PURGE".into()),
        "update.install" => Requirement::Typed("INSTALL".into()),
        _ => Requirement::None,
    }
}

/// Non-interactive gate used by CLI subcommands: `yes` satisfies `Simple`,
/// `token` must equal the required token for `Typed`.
pub fn check(action: &str, target: &str, yes: bool, token: Option<&str>) -> Result<(), String> {
    match requirement(action, target) {
        Requirement::None => Ok(()),
        Requirement::Simple => {
            if yes {
                Ok(())
            } else {
                Err(format!(
                    "refused: '{action}' needs confirmation (re-run with --yes)"
                ))
            }
        }
        Requirement::Typed(tok) => match token {
            Some(t) if t == tok => Ok(()),
            _ => Err(format!(
                "refused: '{action}' needs the exact confirmation token '{tok}' (pass --confirm '{tok}')"
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_levels() {
        assert_eq!(requirement("plugin.install", "x"), Requirement::Simple);
        assert_eq!(
            requirement("plugin.uninstall", "system-info"),
            Requirement::Typed("system-info".into())
        );
        assert_eq!(
            requirement("cache.purge", ""),
            Requirement::Typed("PURGE".into())
        );
        assert_eq!(requirement("plugin.list", ""), Requirement::None);
        assert_eq!(requirement("stress.start", "cpu"), Requirement::Simple);
        assert_eq!(requirement("stress.stop", "cpu"), Requirement::None);
    }

    #[test]
    fn non_interactive_gate() {
        assert!(check("plugin.install", "x", false, None).is_err());
        assert!(check("plugin.install", "x", true, None).is_ok());
        // a bare --yes must NOT satisfy a typed requirement
        assert!(check("plugin.uninstall", "system-info", true, None).is_err());
        assert!(check("plugin.uninstall", "system-info", false, Some("wrong")).is_err());
        assert!(check(
            "plugin.uninstall",
            "system-info",
            false,
            Some("system-info")
        )
        .is_ok());
        assert!(check("plugin.list", "", false, None).is_ok());
    }
}
