#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-efi-boot — EFI boot entry inspection tool.

use efi_boot_services as lib;
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: sigmaos-efi-boot <cmd> [args]");
    eprintln!("  list                 show BootOrder + entries");
    eprintln!("  current              BootCurrent id");
    eprintln!("  entry <id>           show one entry");
    eprintln!("  vars                 list efivars (boot-related marked)");
    eprintln!("  plan-order <ids...>  validate proposed BootOrder");
    eprintln!("  argv-order <ids...>  print efibootmgr -o argv (dry-run)");
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        usage();
    }
    match args[1].as_str() {
        "list" => match lib::current_boot() {
            Some(b) => {
                println!("BootCurrent: {}", b.current.as_deref().unwrap_or("?"));
                println!(
                    "Timeout: {}s",
                    b.timeout_secs
                        .map(|t| t.to_string())
                        .unwrap_or_else(|| "?".into())
                );
                println!("BootOrder: {}", b.order.join(","));
                for e in &b.entries {
                    let star = if e.active { "*" } else { " " };
                    println!("Boot{}{} {}\t{}", e.id, star, e.description, e.device_path);
                }
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("error: efibootmgr failed (EFI vars unavailable?)");
                ExitCode::FAILURE
            }
        },
        "current" => match lib::current_boot().and_then(|b| b.current) {
            Some(id) => {
                println!("{id}");
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        },
        "entry" if args.len() == 3 => match lib::current_boot() {
            Some(b) => match lib::entry(&b, &args[2]) {
                Some(e) => {
                    println!("id: {}", e.id);
                    println!("active: {}", e.active);
                    println!("description: {}", e.description);
                    println!("device_path: {}", e.device_path);
                    println!("in_boot_order: {}", lib::in_order(&b, &e.id));
                    println!(
                        "order_position: {}",
                        lib::order_position(&b, &e.id)
                            .map(|p| p.to_string())
                            .unwrap_or_else(|| "not in order".into())
                    );
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("error: no entry {}", args[2]);
                    ExitCode::FAILURE
                }
            },
            None => ExitCode::FAILURE,
        },
        "vars" => {
            let dir = std::env::var("SIGMAOS_EFIVARS")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/sys/firmware/efi/efivars"));
            match lib::list_efivars(&dir) {
                Ok(vars) => {
                    let boot = lib::boot_efivars(&vars);
                    println!("{} efivars total, {} boot-related", vars.len(), boot.len());
                    for v in boot {
                        println!("  {:<60} {} bytes", v.name, v.size);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "plan-order" if args.len() >= 3 => match lib::current_boot() {
            Some(b) => {
                // Accept comma-separated or space-separated ids.
                let order: Vec<String> = args[2..]
                    .join(",")
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                let problems = lib::validate_order(&b, &order);
                if problems.is_empty() {
                    println!("valid BootOrder: {}", order.join(","));
                    println!("argv: {}", lib::boot_order_argv(&order).join(" "));
                    ExitCode::SUCCESS
                } else {
                    for p in problems {
                        eprintln!("{p}");
                    }
                    ExitCode::FAILURE
                }
            }
            None => ExitCode::FAILURE,
        },
        "argv-order" if args.len() >= 3 => {
            let order: Vec<String> = args[2..]
                .join(",")
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            println!("{}", lib::boot_order_argv(&order).join(" "));
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}
