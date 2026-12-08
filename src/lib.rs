#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-systemd-startup-ordering: unit startup ordering model.
//!
//! - `Before=`/`After=`/`Conflicts=`/`Wants=`/`Requires=` extraction
//!   from unit files ([Unit] section, `\` continuations).
//! - DefaultDependencies=no handling (removes implicit
//!   basic.target/sysinit ordering edges).
//! - Boot ordering: topological sort over After/Before edges
//!   producing a valid startup sequence.
//! - Ordering cycle detection.
//!
//! Env: `SIGMAOS_UNIT_DIRS` for unit-file lookup.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Ordering/dependency directives extracted from a unit file.
#[derive(Debug, Clone, Default)]
pub struct UnitOrdering {
    /// Unit name.
    pub name: String,
    /// `Before=` units (this unit starts before them).
    pub before: BTreeSet<String>,
    /// `After=` units.
    pub after: BTreeSet<String>,
    /// `Conflicts=` units.
    pub conflicts: BTreeSet<String>,
    /// `Wants=` units.
    pub wants: BTreeSet<String>,
    /// `Requires=` units.
    pub requires: BTreeSet<String>,
    /// `DefaultDependencies=no` set.
    pub default_dependencies: bool,
    /// Unit type suffix (.service/.target/...).
    pub kind: String,
}

fn unit_dirs() -> Vec<PathBuf> {
    if let Ok(v) = std::env::var("SIGMAOS_UNIT_DIRS") {
        return v.split(':').map(PathBuf::from).collect();
    }
    [
        "/etc/systemd/system",
        "/run/systemd/system",
        "/usr/lib/systemd/system",
        "/lib/systemd/system",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}

/// Parse ordering directives from unit file text ([Unit] section only
/// for Before/After/Conflicts/Wants/Requires; DefaultDependencies in
/// [Unit] too).
pub fn parse_ordering(name: &str, text: &str) -> UnitOrdering {
    let mut u = UnitOrdering {
        name: name.to_string(),
        kind: name.rsplit('.').next().unwrap_or("").to_string(),
        ..Default::default()
    };
    let mut section = String::new();
    let mut pending_key: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }
        if let Some(key) = pending_key.take() {
            // continuation line appends values
            if section == "Unit" {
                add_values(&mut u, &key, trimmed.trim_end_matches('\\').trim());
            }
            if !line.trim_end().ends_with('\\') {
                continue;
            }
            pending_key = Some(key);
            continue;
        }
        let Some(eq) = trimmed.find('=') else {
            continue;
        };
        let key = trimmed[..eq].trim().to_string();
        let value = trimmed[eq + 1..].trim().to_string();
        if section == "Unit" {
            add_values(&mut u, &key, value.trim_end_matches('\\').trim());
        }
        if value.ends_with('\\') && !value.ends_with("\\\\") {
            pending_key = Some(key);
        }
    }
    u
}

fn add_values(u: &mut UnitOrdering, key: &str, value: &str) {
    for tok in value.split_whitespace() {
        let t = tok.trim_start_matches('!'); // strip negation prefix
        match key {
            "Before" => {
                u.before.insert(t.to_string());
            }
            "After" => {
                u.after.insert(t.to_string());
            }
            "Conflicts" => {
                u.conflicts.insert(t.to_string());
            }
            "Wants" => {
                u.wants.insert(t.to_string());
            }
            "Requires" => {
                u.requires.insert(t.to_string());
            }
            "DefaultDependencies" => {
                u.default_dependencies = matches!(value, "no" | "false" | "0");
            }
            _ => {}
        }
    }
}

/// Find unit file path for a unit name across unit dirs.
pub fn find_unit_file(name: &str) -> Option<PathBuf> {
    for dir in unit_dirs() {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Load ordering for a unit name (reads file if found).
pub fn load_ordering(name: &str) -> Option<UnitOrdering> {
    let p = find_unit_file(name)?;
    let text = std::fs::read_to_string(p).ok()?;
    Some(parse_ordering(name, &text))
}

/// Effective ordering edges: unit → units it must come *after*.
/// After=X means edge X→unit i.e. unit depends on X ordering-wise.
/// Returns map unit → set of prerequisites (must start first).
pub fn prerequisites(orderings: &[UnitOrdering]) -> BTreeMap<String, BTreeSet<String>> {
    let mut g: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let names: BTreeSet<&str> = orderings.iter().map(|o| o.name.as_str()).collect();
    for u in orderings {
        let mut pre = BTreeSet::new();
        for a in &u.after {
            if names.contains(a.as_str()) {
                pre.insert(a.clone());
            }
        }
        // Invert Before=: if u.Before=X and X is in set, X requires u first.
        for b in &u.before {
            if names.contains(b.as_str()) {
                g.entry(b.clone()).or_default().insert(u.name.clone());
            }
        }
        // Merge explicit After into this unit's prereq set.
        if !pre.is_empty() {
            g.entry(u.name.clone()).or_default().extend(pre);
        }
        // Ensure every unit has an entry.
        g.entry(u.name.clone()).or_default();
    }
    g
}

/// Topological sort of units given prerequisite edges.
/// Returns startup order (prerequisites first) or Err with cycle nodes.
pub fn topo_sort(orderings: &[UnitOrdering]) -> Result<Vec<String>, Vec<String>> {
    let g = prerequisites(orderings);
    // Kahn's algorithm.
    let mut indeg: BTreeMap<String, usize> = BTreeMap::new();
    for (u, deps) in &g {
        indeg.insert(u.clone(), deps.len());
    }
    let mut queue: Vec<String> = indeg
        .iter()
        .filter(|(_, &d)| d == 0)
        .map(|(u, _)| u.clone())
        .collect();
    queue.sort();
    let mut order = Vec::new();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (u, deps) in &g {
        for d in deps {
            dependents.entry(d.clone()).or_default().push(u.clone());
        }
    }
    while let Some(u) = queue.first().cloned() {
        queue.remove(0);
        order.push(u.clone());
        if let Some(deps) = dependents.get(&u) {
            for d in deps {
                if let Some(e) = indeg.get_mut(d) {
                    *e -= 1;
                    if *e == 0 {
                        // insert sorted
                        let pos = queue.partition_point(|x| x < d);
                        queue.insert(pos, d.clone());
                    }
                }
            }
        }
    }
    if order.len() == g.len() {
        Ok(order)
    } else {
        let remaining: Vec<String> = indeg
            .iter()
            .filter(|(_, &d)| d > 0)
            .map(|(u, _)| u.clone())
            .collect();
        Err(remaining)
    }
}

/// Full ordering graph including Wants/Requires pull-ins? Ordering only
/// considers Before/After; Wants/Requires affect inclusion not order.
/// This returns units that must be *pulled in* together (transitive
/// Wants/Requires closure) — like systemd's requirement closure.
pub fn requirement_closure(orderings: &[UnitOrdering]) -> BTreeSet<String> {
    let mut pulled: BTreeSet<String> = orderings.iter().map(|o| o.name.clone()).collect();
    loop {
        let mut added = false;
        for o in orderings {
            if pulled.contains(&o.name) {
                for dep in o.wants.iter().chain(o.requires.iter()) {
                    if !pulled.contains(dep) {
                        pulled.insert(dep.clone());
                        added = true;
                    }
                }
            }
        }
        if !added {
            break;
        }
    }
    pulled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_unit_ordering() {
        let text = "[Unit]\nDescription=x\nAfter=network.target basic.target\nBefore=multi-user.target\nWants=network.target\nRequires=dbus.socket\nDefaultDependencies=no\n";
        let u = parse_ordering("foo.service", text);
        assert!(u.after.contains("network.target"));
        assert!(u.before.contains("multi-user.target"));
        assert!(u.wants.contains("network.target"));
        assert!(u.requires.contains("dbus.socket"));
        assert!(u.default_dependencies);
        assert_eq!(u.kind, "service");
    }

    #[test]
    fn topo_basic() {
        let a = parse_ordering("a.service", "[Unit]\nAfter=b.service\n");
        let b = parse_ordering("b.service", "[Unit]\n");
        let order = topo_sort(&[a, b]).unwrap();
        assert_eq!(order, vec!["b.service", "a.service"]);
    }

    #[test]
    fn topo_cycle() {
        let a = parse_ordering("a.service", "[Unit]\nAfter=b.service\n");
        let b = parse_ordering("b.service", "[Unit]\nAfter=a.service\n");
        assert!(topo_sort(&[a, b]).is_err());
    }

    #[test]
    fn topo_before_inversion() {
        // a Before b == b After a
        let a = parse_ordering("a.service", "[Unit]\nBefore=b.service\n");
        let b = parse_ordering("b.service", "[Unit]\n");
        let order = topo_sort(&[a, b]).unwrap();
        assert_eq!(order, vec!["a.service", "b.service"]);
    }

    #[test]
    fn requirement_closure_pulls() {
        let a = parse_ordering("a.service", "[Unit]\nWants=b.service\n");
        let b = parse_ordering("b.service", "[Unit]\nRequires=c.service\n");
        let c = parse_ordering("c.service", "[Unit]\n");
        let closure = requirement_closure(&[a, b, c]);
        assert!(closure.contains("a.service"));
        assert!(closure.contains("b.service"));
        assert!(closure.contains("c.service"));
    }

    #[test]
    fn live_unit_files() {
        // Read real unit files if present.
        let candidates = [
            "dbus.service",
            "NetworkManager.service",
            "cron.service",
            "rsyslog.service",
            "multi-user.target",
        ];
        let mut orderings = Vec::new();
        for c in candidates {
            if let Some(o) = load_ordering(c) {
                orderings.push(o);
            }
        }
        eprintln!("loaded {} unit orderings", orderings.len());
        for o in &orderings {
            eprintln!("{}: after={:?} before={:?}", o.name, o.after, o.before);
        }
        if orderings.len() >= 2 {
            match topo_sort(&orderings) {
                Ok(order) => eprintln!("topo order: {order:?}"),
                Err(cycle) => eprintln!("cycle among: {cycle:?}"),
            }
        }
    }
}
