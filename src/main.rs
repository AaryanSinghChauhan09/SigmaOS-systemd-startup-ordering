#![forbid(unsafe_code)]
//! SigmaOS-systemd-starting-ordering — startup ordering CLI.
//!
//! Commands:
//!   show <unit>          ordering directives for a unit file
//!   order <u1> <u2> ...   topological startup order for given units
//!   closure <u1> ...      Wants/Requires transitive closure
//!   analyze <unit>        ordering edges + prereqs display
//!
//! Env: SIGMAOS_UNIT_DIRS.

use std::process::ExitCode;

use systemd_startup_ordering::{load_ordering, parse_ordering, requirement_closure, topo_sort};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-systemd-startup-ordering: {msg}");
    ExitCode::from(1)
}

fn usage() -> ExitCode {
    eprintln!("usage: sigmaos-systemd-startup-ordering <show|order|closure|analyze> ...");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        return usage();
    };
    match cmd.as_str() {
        "show" => {
            let Some(u) = args.get(1) else { return usage() };
            match load_ordering(u) {
                Some(o) => {
                    println!("unit: {} ({})", o.name, o.kind);
                    println!("after: {:?}", o.after);
                    println!("before: {:?}", o.before);
                    println!("conflicts: {:?}", o.conflicts);
                    println!("wants: {:?}", o.wants);
                    println!("requires: {:?}", o.requires);
                    println!("default_dependencies_disabled: {}", o.default_dependencies);
                    ExitCode::SUCCESS
                }
                None => fail(format!("unit file not found: {u}")),
            }
        }
        "order" => {
            let units = &args[1..];
            if units.is_empty() {
                return usage();
            }
            let mut orderings = Vec::new();
            for u in units {
                match load_ordering(u) {
                    Some(o) => orderings.push(o),
                    None => eprintln!("warning: {u} not found, treating as empty"),
                }
            }
            match topo_sort(&orderings) {
                Ok(order) => {
                    for (i, u) in order.iter().enumerate() {
                        println!("{:>3}. {}", i + 1, u);
                    }
                    ExitCode::SUCCESS
                }
                Err(cycle) => {
                    eprintln!("ordering cycle detected among: {cycle:?}");
                    ExitCode::from(1)
                }
            }
        }
        "closure" => {
            let units = &args[1..];
            if units.is_empty() {
                return usage();
            }
            let mut orderings = Vec::new();
            for u in units {
                if let Some(o) = load_ordering(u) {
                    orderings.push(o);
                } else {
                    // Include as name-only ordering so it's in closure.
                    orderings.push(parse_ordering(u, ""));
                }
            }
            let closure = requirement_closure(&orderings);
            for u in closure {
                println!("{u}");
            }
            ExitCode::SUCCESS
        }
        "analyze" => {
            let Some(u) = args.get(1) else { return usage() };
            match load_ordering(u) {
                Some(o) => {
                    println!("{u}:");
                    println!(
                        "  after:    {}",
                        if o.after.is_empty() {
                            "(none)".into()
                        } else {
                            o.after.iter().cloned().collect::<Vec<_>>().join(" ")
                        }
                    );
                    println!(
                        "  before:   {}",
                        if o.before.is_empty() {
                            "(none)".into()
                        } else {
                            o.before.iter().cloned().collect::<Vec<_>>().join(" ")
                        }
                    );
                    println!(
                        "  wants:    {}",
                        if o.wants.is_empty() {
                            "(none)".into()
                        } else {
                            o.wants.iter().cloned().collect::<Vec<_>>().join(" ")
                        }
                    );
                    println!(
                        "  requires: {}",
                        if o.requires.is_empty() {
                            "(none)".into()
                        } else {
                            o.requires.iter().cloned().collect::<Vec<_>>().join(" ")
                        }
                    );
                    println!(
                        "  conflicts:{}",
                        if o.conflicts.is_empty() {
                            " (none)".into()
                        } else {
                            format!(
                                " {}",
                                o.conflicts.iter().cloned().collect::<Vec<_>>().join(" ")
                            )
                        }
                    );
                    ExitCode::SUCCESS
                }
                None => fail(format!("unit file not found: {u}")),
            }
        }
        _ => usage(),
    }
}
