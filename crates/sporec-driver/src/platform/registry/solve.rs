use super::{Index, Release, Releases, Requirements, Tools, index, requirement};
use std::collections::BTreeSet;

pub(in super::super) fn locked(
    needs: &Requirements,
    fixed: &BTreeSet<&str>,
    pins: &Releases,
    lock: &str,
) -> Result<Releases, String> {
    for (name, release) in pins {
        release.validate(name, false)?;
    }
    check_pins(needs, fixed, pins, lock)
}

pub(in super::super) fn check_pins(
    needs: &Requirements,
    fixed: &BTreeSet<&str>,
    pins: &Releases,
    lock: &str,
) -> Result<Releases, String> {
    let mut available = Index::new();
    for (name, release) in pins {
        available.insert(name.clone(), vec![release.clone()]);
    }
    let resolved = solve(needs, fixed, &available).map_err(|e| format!("invalid {lock}: {e}"))?;
    if &resolved != pins {
        return Err(format!("unused packages in {lock}"));
    }
    Ok(resolved)
}

pub(in super::super) fn resolve(
    needs: &Requirements,
    fixed: &BTreeSet<&str>,
    locked: Option<&Releases>,
    prefer_locked: bool,
    platform: Option<&str>,
) -> Result<Releases, String> {
    let mut available = index(Tools::Skip)?.packages;
    for (name, versions) in &mut available {
        let role = if platform == Some(name.as_str()) {
            "platform"
        } else {
            "library"
        };
        versions.retain(|r| r.supports(role));
    }
    for (name, pin) in locked.into_iter().flatten() {
        let versions = available
            .get_mut(name)
            .ok_or_else(|| format!("registry removed '{name}'"))?;
        let found = versions
            .iter()
            .position(|r| r.version == pin.version)
            .ok_or_else(|| format!("registry removed '{name}@{}'", pin.version))?;
        let mut original = versions[found].clone();
        original.yanked = false;
        if &original != pin {
            return Err(format!(
                "registry changed immutable release '{name}@{}'",
                pin.version
            ));
        }
        if prefer_locked {
            versions[found] = original;
            versions[..=found].rotate_right(1);
        }
    }
    solve(needs, fixed, &available)
}

type Decision<'a> = (String, std::vec::IntoIter<&'a Release>);

// Check every new constraint on previously chosen versions before branching.
// Otherwise an unrelated subtree can exhaust the search budget on a known conflict.
fn next<'a>(
    needs: &Requirements,
    fixed: &BTreeSet<&str>,
    available: &'a Index,
    chosen: &Releases,
) -> Result<Option<Decision<'a>>, String> {
    let mut all = needs.clone();
    for release in chosen.values() {
        for (name, req) in &release.dependencies {
            all.entry(name.clone())
                .or_default()
                .push(requirement(name, req)?);
        }
    }
    let mut decision = None;
    for (name, constraints) in all {
        if fixed.contains(name.as_str()) {
            return Err(format!("conflicting sources for '{name}'"));
        }
        let counterpart = name
            .strip_prefix("#platform-")
            .and_then(|bare| chosen.get(bare))
            .or_else(|| chosen.get(&format!("#platform-{name}")));
        let matches = |r: &Release| {
            !r.yanked
                && counterpart.is_none_or(|other| other.version == r.version)
                && constraints.iter().all(|req| req.matches(&r.version))
        };
        if let Some(prior) = chosen.get(&name) {
            if matches(prior) {
                continue;
            }
        } else if decision.is_some() {
            continue;
        } else {
            let candidates: Vec<_> = available
                .get(&name)
                .into_iter()
                .flatten()
                .filter(|r| matches(r))
                .collect();
            if !candidates.is_empty() {
                decision = Some((name, candidates.into_iter()));
                continue;
            }
        }
        let reqs = constraints
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" and ");
        return Err(format!(
            "no compatible registry version of '{name}' for {reqs}"
        ));
    }
    if decision.is_none()
        && let Some(name) = cycle(chosen)
    {
        return Err(format!("cyclic registry dependency involving '{name}'"));
    }
    Ok(decision)
}

// A module is qualified by package name, not by version. Backtrack without
// growing the native stack with the depth of an untrusted dependency graph.
pub(in super::super) fn solve(
    needs: &Requirements,
    fixed: &BTreeSet<&str>,
    available: &Index,
) -> Result<Releases, String> {
    let mut chosen = Releases::new();
    let mut decisions = Vec::new();
    for _ in 0..10000 {
        let conflict = match next(needs, fixed, available, &chosen) {
            Ok(None) => return Ok(chosen),
            Ok(Some((name, mut candidates))) => {
                chosen.insert(name.clone(), candidates.next().unwrap().clone());
                decisions.push((name, candidates));
                continue;
            }
            Err(e) => e,
        };
        loop {
            let Some((name, candidates)) = decisions.last_mut() else {
                return Err(conflict);
            };
            if let Some(release) = candidates.next() {
                chosen.insert(name.clone(), release.clone());
                break;
            }
            chosen.remove(name);
            decisions.pop();
        }
    }
    Err("registry resolution exceeded 10000 decisions".into())
}

fn cycle(chosen: &Releases) -> Option<&str> {
    let mut complete = BTreeSet::new();
    loop {
        let before = complete.len();
        for (name, release) in chosen {
            if release.dependencies.keys().all(|d| complete.contains(d)) {
                complete.insert(name);
            }
        }
        if before == complete.len() {
            return chosen
                .keys()
                .find(|name| !complete.contains(name))
                .map(String::as_str);
        }
    }
}
