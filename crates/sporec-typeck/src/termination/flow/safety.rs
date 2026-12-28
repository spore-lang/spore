//! A safety use is a different root from a runtime read. Resolve
//! function values once, then follow actual-to-formal, result, field,
//! pattern and request links even for terms the evaluator can skip.
use super::{propagate::Resolution, *};

fn reachable(
    count: usize,
    edges: impl IntoIterator<Item = (Point, Point)>,
    seeds: impl IntoIterator<Item = Point>,
) -> BTreeSet<Point> {
    let mut next = vec![vec![]; count];
    for (x, y) in edges {
        next[x].push(y);
    }
    let mut work = seeds.into_iter().collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    while let Some(x) = work.pop() {
        if seen.insert(x) {
            work.extend(next[x].iter().copied());
        }
    }
    seen
}

impl Graph {
    pub(super) fn check_premises(&self, c: &Checker, r: &Resolution<'_>) -> Option<String> {
        let assumed = &c.report.image.assumptions;
        if assumed.is_empty() {
            return None;
        }
        let links = || r.links.iter().copied();
        let count = self.points;
        // The refined divisor and the input to empty elimination are
        // both the second explicit operand of their respective primitive.
        // The primitive can itself have been passed as a function value.
        let guarded = reachable(
            count,
            links().chain(
                self.sites
                    .iter()
                    .filter(|s| s.implicit)
                    .map(|s| (s.target, s.result)),
            ),
            [
                "builtin.Int.divide",
                "builtin.Int.remainder",
                "builtin.Empty.induct",
            ]
            .into_iter()
            .filter_map(|q| self.globals.get(q).copied()),
        );
        let mut premises = self.premises.clone();
        // A value can contain an unrelated logical assumption in a
        // different field. Distinguish that from relying on the
        // assumption for the carrier of the whole value (e.g. transport).
        // Only the latter follows *all* projections and applications.
        let carrier = |p: Point| p + count;
        let mut dependencies = Vec::new();
        dependencies.extend((0..count).map(|p| (carrier(p), p)));
        for (p, q) in links() {
            dependencies.extend([(p, q), (carrier(p), carrier(q))]);
        }
        dependencies.extend(self.contributes.iter().map(|&(p, q)| (p, carrier(q))));
        for site in &self.sites {
            let target = carrier(site.target);
            if !site.implicit
                && guarded.contains(&site.target)
                && let Some(p) = site.args.get(1)
            {
                let name = &self.calls.owners[&site.caller];
                premises.extend([(*p, name.clone()), (target, name.clone())]);
            }
            dependencies.push((target, carrier(site.result)));
            let targets = r.targets(site.target);
            for tag in targets {
                if let Object::Function { params, .. } = &self.objects[tag] {
                    dependencies.extend(params.iter().map(|p| (target, carrier(*p))));
                }
            }
            // A signed eliminator chooses a branch using its integer.
            // Opaque implementations have no precise parameter links.
            if targets.is_empty()
                || targets
                    .iter()
                    .any(|p| matches!(self.objects[p], Object::Sign))
            {
                dependencies.extend(site.args.iter().map(|x| (*x, carrier(site.result))));
            }
        }
        if premises.is_empty() {
            return None;
        }
        for &(source, _, field) in &self.projections {
            dependencies.push((carrier(source), carrier(field)));
        }
        for (&value, obj) in &self.objects {
            match obj {
                Object::Sign => {}
                Object::Record(fields) => dependencies.extend(fields.values().map(|p| (*p, value))),
                Object::Function { result, .. } => dependencies.push((*result, value)),
            }
        }
        let tainted = reachable(
            2 * count,
            dependencies,
            assumed
                .iter()
                .filter_map(|q| self.globals.get(q).copied().map(carrier)),
        );
        premises
            .into_iter()
            .find_map(|(p, name)| tainted.contains(&p).then_some(name))
    }
}
