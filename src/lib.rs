#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-efi-boot-services: EFI boot entry management.
//!
//! Parses `efibootmgr` output (BootOrder, BootCurrent, Timeout,
//! BootXXXX entries with description + device path) and lists
//! efivars under /sys/firmware/efi/efivars.
//!
//! Env: SIGMAOS_EFIBOOTMGR (default "efibootmgr"),
//!      SIGMAOS_EFIVARS (default "/sys/firmware/efi/efivars").

use std::fs;
use std::path::Path;
use std::process::Command;

fn efibootmgr() -> String {
    std::env::var("SIGMAOS_EFIBOOTMGR").unwrap_or_else(|_| "efibootmgr".into())
}

fn run(args: &[&str]) -> Option<String> {
    let out = Command::new(efibootmgr()).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// A parsed BootXXXX entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootEntry {
    /// 4-hex-digit id (e.g. "0000", "2001").
    pub id: String,
    /// Active flag ('*' = active, ' ' = inactive).
    pub active: bool,
    /// Description text.
    pub description: String,
    /// Device path + file path portion (raw, may contain \EFI\...).
    pub device_path: String,
}

/// Parsed efibootmgr summary.
#[derive(Debug, Clone, Default)]
pub struct EfiBoot {
    /// BootCurrent hex id.
    pub current: Option<String>,
    /// Timeout seconds.
    pub timeout_secs: Option<u32>,
    /// Ordered boot ids.
    pub order: Vec<String>,
    /// All entries.
    pub entries: Vec<BootEntry>,
}

/// Parse `efibootmgr` (non-verbose) output.
pub fn parse_efibootmgr(text: &str) -> EfiBoot {
    let mut b = EfiBoot::default();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("BootCurrent:") {
            b.current = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("Timeout:") {
            b.timeout_secs = rest.trim().trim_end_matches("seconds").trim().parse().ok();
        } else if let Some(rest) = line.strip_prefix("BootOrder:") {
            b.order = rest
                .trim()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        } else if line.starts_with("Boot") && line.len() > 8 {
            // Boot0000* ubuntu	HD(...) /File(\EFI\ubuntu\shimx64.efi)
            let id = line[4..8].to_string();
            if !id.chars().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let after_id = &line[8..];
            let (active, rest) = match after_id.strip_prefix('*') {
                Some(r) => (true, r),
                None => (false, after_id.strip_prefix(' ').unwrap_or(after_id)),
            };
            // Split description from device path at first tab.
            let (desc, devpath) = match rest.split_once('\t') {
                Some((d, p)) => (d.trim().to_string(), p.trim().to_string()),
                None => {
                    // No tab: description is first word(s) up to first
                    // '(' or '\\' or '/' device path start.
                    let cut = rest.find(['(', '\\', '/']).unwrap_or(rest.len());
                    (
                        rest[..cut].trim().to_string(),
                        rest[cut..].trim().to_string(),
                    )
                }
            };
            b.entries.push(BootEntry {
                id,
                active,
                description: desc,
                device_path: devpath,
            });
        }
    }
    b
}

/// Live efibootmgr parse.
pub fn current_boot() -> Option<EfiBoot> {
    run(&[]).map(|t| parse_efibootmgr(&t))
}

/// Whether id is in BootOrder.
pub fn in_order(b: &EfiBoot, id: &str) -> bool {
    b.order.iter().any(|o| o.eq_ignore_ascii_case(id))
}

/// Entry by id.
pub fn entry<'a>(b: &'a EfiBoot, id: &str) -> Option<&'a BootEntry> {
    b.entries.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}

/// Position of id in BootOrder (0-based).
pub fn order_position(b: &EfiBoot, id: &str) -> Option<usize> {
    b.order.iter().position(|o| o.eq_ignore_ascii_case(id))
}

/// Validate a proposed BootOrder list: all ids must exist as entries.
pub fn validate_order(b: &EfiBoot, order: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for id in order {
        if !id.chars().all(|c| c.is_ascii_hexdigit()) || id.len() != 4 {
            problems.push(format!("invalid boot id format: {id}"));
        } else if entry(b, id).is_none() {
            problems.push(format!("unknown boot entry: {id}"));
        }
    }
    problems
}

/// An efivar file record.
#[derive(Debug, Clone)]
pub struct Efivar {
    /// File name (e.g. "Boot0000-8be4df61-93ca-11d2-aa0d-00e098032b8c").
    pub name: String,
    /// Variable name part before UUID.
    pub var_name: String,
    /// Size in bytes (attributes included in efivarfs? file size).
    pub size: u64,
}

/// List efivars directory.
pub fn list_efivars(dir: &Path) -> std::io::Result<Vec<Efivar>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = e.metadata()?;
        // efivarfs files: 4-byte attributes + data.
        let var_name = name.split('-').next().unwrap_or(&name).to_string();
        out.push(Efivar {
            name,
            var_name,
            size: meta.len(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Boot-related efivars (Boot*, Timeout*, OsIndications, PlatformLang).
pub fn boot_efivars(vars: &[Efivar]) -> Vec<&Efivar> {
    vars.iter()
        .filter(|v| {
            v.var_name.starts_with("Boot")
                || v.var_name == "Timeout"
                || v.var_name.contains("Indications")
                || v.var_name.starts_with("OsIndications")
                || v.var_name.starts_with("PlatformLang")
        })
        .collect()
}

/// Build efibootmgr argv for a BootOrder change (dry-run helper).
pub fn boot_order_argv(order: &[String]) -> Vec<String> {
    let mut a = vec![efibootmgr(), "-o".into()];
    a.extend(order.iter().cloned());
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SAMPLE: &str = "BootCurrent: 0000\nTimeout: 0 seconds\nBootOrder: 0000,2001,2002,2003\n\
        Boot0000* ubuntu\tHD(1,GPT,5b99dcf5-7cde-43a0-845c-1a1be7c43b72,0x800,0x100000)/File(\\EFI\\ubuntu\\shimx64.efi)\n\
        Boot2001* EFI USB Device\tRC\n\
        Boot2002  EFI DVD/CDROM\tRC\n";

    #[test]
    fn parse_entries() {
        let b = parse_efibootmgr(SAMPLE);
        assert_eq!(b.current.as_deref(), Some("0000"));
        assert_eq!(b.timeout_secs, Some(0));
        assert_eq!(b.order, ["0000", "2001", "2002", "2003"]);
        assert_eq!(b.entries.len(), 3);
        assert_eq!(b.entries[0].id, "0000");
        assert!(b.entries[0].active);
        assert_eq!(b.entries[0].description, "ubuntu");
        assert!(b.entries[0].device_path.contains("EFI\\ubuntu"));
        // Boot2002 has no '*' → inactive.
        assert!(!b.entries[2].active);
    }

    #[test]
    fn order_helpers() {
        let b = parse_efibootmgr(SAMPLE);
        assert!(in_order(&b, "2001"));
        assert!(!in_order(&b, "9999"));
        assert_eq!(order_position(&b, "2002"), Some(2));
        assert_eq!(entry(&b, "2001").unwrap().description, "EFI USB Device");
    }

    #[test]
    fn validate_order_catches_unknown() {
        let b = parse_efibootmgr(SAMPLE);
        let problems = validate_order(&b, &["0000".into(), "9999".into(), "zz".into()]);
        assert_eq!(problems.len(), 2);
        assert!(problems[0].contains("9999") || problems[1].contains("9999"));
    }

    #[test]
    fn efivars_listing_real() {
        // Host has efivars; test env override for portability.
        let dir = std::env::var("SIGMAOS_EFIVARS")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/sys/firmware/efi/efivars"));
        if dir.exists() {
            let vars = list_efivars(&dir).unwrap();
            assert!(!vars.is_empty());
            // Every efivar name has a UUID suffix.
            assert!(vars.iter().all(|v| v.name.contains('-')));
        }
    }
}
