//! The expanded constraint graph can be much larger than its definitions.
//! Check the latter first. A failed check can still reuse the solution if
//! expanding produces exactly the same solver input.
use super::*;
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Process-local termination work from the last successful check.
/// A session retains one snapshot, independent of the on-disk CLI cache.
#[derive(Clone, Default)]
pub struct CheckSession {
    previous: Option<Arc<Snapshot>>,
}

impl std::fmt::Debug for CheckSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckSession")
            .field("populated", &self.previous.is_some())
            .finish()
    }
}

struct Snapshot {
    shortcut: Option<Shortcut>,
    input: Box<[u8]>,
    calls: Arc<Calls>,
    history: Option<Arc<propagate::History>>,
}

#[derive(Default)]
pub(super) struct Layout {
    pub(super) roots: BTreeMap<String, Range<Point>>,
    pub(super) instances: BTreeMap<String, Vec<Range<Point>>>,
    globals: BTreeMap<String, Point>,
}

#[derive(Default)]
pub(super) struct Probe {
    pub(super) children: Vec<(Site, String, [usize; 5])>,
    pub(super) generated: bool,
}

struct Shortcut {
    layout: Layout,
    key: Box<[u8]>,
    middle: Vec<Point>,
}

struct Signature {
    key: Vec<u8>,
    ends: Vec<Point>,
}

impl Layout {
    // Replay each named definition and each instantiated body once. Use
    // today's checker for every lookup (including unfolding and measures).
    // Equal local constraints and equal ordered insertion cursors let us
    // substitute the same child expansions at the same points.
    fn signature(&self, c: &Checker, plan: &Graph) -> Option<Signature> {
        let mut key = postcard::to_allocvec(&(
            &plan.refs,
            &plan.contextual,
            &plan.eager,
            &c.report.image.assumptions,
        ))
        .ok()?;
        let mut ends = Vec::new();
        let mut sites = HashMap::new();
        let mut local = Graph {
            contextual: plan.contextual.clone(),
            eager: plan.eager.clone(),
            ..Graph::default()
        };
        for (name, d) in &c.report.image.definitions {
            let root = self.roots.get(name)?;
            let occurrences = self.instances.get(name).map_or(&[][..], Vec::as_slice);
            for (instance, ranges) in [(false, std::slice::from_ref(root)), (true, occurrences)] {
                let Some(start) = ranges.iter().map(|r| r.start).min() else {
                    continue;
                };
                local = Graph {
                    points: start,
                    contextual: local.contextual,
                    eager: local.eager,
                    probe: Some(Probe::default()),
                    ..Graph::default()
                };
                // All copies share globals allocated before the first entry.
                for q in plan.refs[name].iter().chain(std::iter::once(name)) {
                    if let Some(&p) = self.globals.get(q)
                        && p < start
                    {
                        local.globals.insert(q.clone(), p);
                    }
                }
                if instance {
                    let entry = local.point();
                    Routine {
                        checker: c,
                        owner: name,
                        name: name.clone(),
                        captures: None,
                    }
                    .expand_instance(&mut local, name, entry);
                } else {
                    definition(&mut local, c, name, &d.body);
                }
                let probe = local.probe.take()?;
                // Generated index arguments may mention a global that
                // did not occur in the source body's reference set.
                if probe.generated
                    || local
                        .globals
                        .keys()
                        .any(|q| q != name && !plan.refs[name].contains(q))
                {
                    return None;
                }
                // Compare sharing across definitions as well as within a
                // body. Addresses never leave this traversal.
                key = postcard::to_extend(&(&local, probe.children.len()), key).ok()?;
                for (site, target, cursors) in &probe.children {
                    let next = sites.len();
                    let id = *sites.entry(*site).or_insert(next);
                    key = postcard::to_extend(&(id, target, cursors), key).ok()?;
                }

                // A child can insert any number of points, or share an
                // existing instance. A global might also be shared. Outside
                // these boundaries the distance from the nearer end is fixed.
                let mut first = probe.children.first().map_or(usize::MAX, |x| x.2[0]);
                let mut past = probe.children.last().map_or(0, |x| x.2[0] + 1);
                for &point in local.globals.values().filter(|&&p| p >= start) {
                    if instance {
                        first = first.min(point);
                    }
                    past = past.max(point + 1);
                }
                let mut middle = Vec::new();
                for &p in &local.skipped {
                    if p <= first {
                        ends.extend(ranges.iter().map(|r| r.start + (p - start)));
                    } else if p >= past {
                        for r in ranges {
                            ends.push(r.end.checked_sub(local.points - p)?);
                        }
                    } else {
                        middle.push(p);
                    }
                }
                key = postcard::to_extend(&middle, key).ok()?;
            }
        }
        Some(Signature { key, ends })
    }
}

impl Shortcut {
    fn record(layout: Layout, c: &Checker, graph: &Graph) -> Option<Self> {
        let Signature { key, mut ends } = layout.signature(c, graph)?;
        // Keep only offsets that cannot be located from either end. These
        // have to match literally in the signature. Positions may repeat.
        ends.sort_unstable();
        let mut known = ends.into_iter().peekable();
        let mut middle = Vec::new();
        for &p in &graph.skipped {
            if known.next_if_eq(&p).is_none() {
                middle.push(p)
            }
        }
        if known.next().is_some() {
            return None;
        }
        Some(Self {
            layout,
            key: key.into_boxed_slice(),
            middle,
        })
    }

    fn positions(&self, c: &Checker, plan: &Graph) -> Option<Vec<Point>> {
        let Signature { key, mut ends } = self.layout.signature(c, plan)?;
        if *self.key != *key {
            return None;
        }
        ends.extend_from_slice(&self.middle);
        ends.sort_unstable();
        Some(ends)
    }
}

impl CheckSession {
    pub(super) fn analyze(&mut self, c: &Checker, mut graph: Graph) -> Calls {
        let previous = self.previous.as_deref();
        if let Some(old) = previous
            && let Some(shortcut) = &old.shortcut
            && let Some(skipped) = shortcut.positions(c, &graph)
        {
            return old.calls.at_source_points(&skipped);
        }
        graph.layout = Some(Layout::default());
        graph.expand(c);
        let mut layout = graph.layout.take().unwrap();
        layout.globals = graph.globals.clone();
        let roots = layout.roots.values().map(|r| r.start).collect::<Vec<_>>();
        let shortcut = Shortcut::record(layout, c, &graph);
        let skipped = std::mem::take(&mut graph.skipped);
        // The solver only consults the constraints and the assumption set.
        // Never allow an incomplete encoding or a digest to authorize a hit.
        let Ok(input) = postcard::to_allocvec(&(&graph, &c.report.image.assumptions)) else {
            return graph.solve(c).at_source_points(&skipped);
        };
        // Guard the streaming reader against changes to the graph schema.
        #[cfg(test)]
        assert!(
            input.starts_with(
                &postcard::to_allocvec(&(
                    graph.points,
                    &graph.objects,
                    &graph.sites,
                    &graph.links,
                    &graph.projections,
                ))
                .unwrap()
            )
        );
        let (calls, history) = if let Some(old) = previous
            && *old.input == *input
        {
            (Arc::clone(&old.calls), old.history.clone())
        } else {
            let old = previous.and_then(|s| s.history.as_deref().map(|h| (h, s.input.as_ref())));
            let (calls, history) = graph.solve_with(c, &roots, old);
            (Arc::new(calls), history.map(Arc::new))
        };
        let result = calls.at_source_points(&skipped);
        self.previous = Some(Arc::new(Snapshot {
            shortcut,
            input: input.into_boxed_slice(),
            calls,
            history,
        }));
        result
    }
}

impl Calls {
    // Anonymous names affect SCC ordering and the first reported failure.
    // Restore their original allocation numbers before grouping.
    fn at_source_points(&self, skipped: &[Point]) -> Self {
        if skipped.is_empty() {
            return self.clone();
        }
        let restore = |name: &String| {
            let Some(p) = name.strip_prefix("#lambda:") else {
                return name.clone();
            };
            let p: Point = p.parse().unwrap();
            format!("#lambda:{}", p + skipped.partition_point(|&s| s <= p))
        };
        Self {
            owners: self
                .owners
                .iter()
                .map(|(name, owner)| (restore(name), owner.clone()))
                .collect(),
            partial: self.partial.iter().map(restore).collect(),
            edges: self
                .edges
                .iter()
                .map(|e| Edge {
                    from: restore(&e.from),
                    to: restore(&e.to),
                    pairs: e.pairs.clone(),
                })
                .collect(),
            unsafe_owner: self.unsafe_owner.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(session: &mut CheckSession, source: &str) -> Result<Report> {
        let modules = [sporec_parser::parse(source).unwrap()];
        let names = ["main".to_owned()];
        let actual = session.check_package(&names, &modules);
        let fresh = check_package(&names, &modules);
        match (&actual, &fresh) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a.signatures, b.signatures);
                assert_eq!(a.instance_members, b.instance_members);
                assert_eq!(
                    a.image.definitions.keys().collect::<Vec<_>>(),
                    b.image.definitions.keys().collect::<Vec<_>>()
                );
                for (q, d) in &a.image.definitions {
                    assert_eq!(d.body, b.image.definitions[q].body);
                }
            }
            (Err(a), Err(b)) => {
                assert_eq!((a.code, a.span, &a.message), (b.code, b.span, &b.message))
            }
            _ => panic!("incremental and fresh checking disagree"),
        }
        actual
    }

    #[test]
    fn captured_calls_keep_their_targets_without_requiring_smaller_arguments() {
        let mut session = CheckSession::default();
        let down = "fn down(n: Nat, use: Bool -> Bool) -> Bool {
            match n {
                Nat.Zero {} => use(true),
                Nat.Succ { previous: let k } => down(k, x => use(x)),
            }
        }
        static main = down(Nat.Succ { previous: Nat.Zero {} }, x => x);";
        check(&mut session, down).unwrap();
        check(&mut session, &down.replace("x => use(x)", "use")).unwrap();

        let relay = "fn relay(f: Bool -> Bool, x: Bool) -> Bool { run(y => f(y), x) }
             fn run(g: Bool -> Bool, x: Bool) -> Bool { g(x) }
             fn cycle(x: Bool) -> Bool { relay(cycle, x) }";
        let family =
            "fn get[F: Int -> Type@<0>](xs: List[Int], n: Int, k: (i: Int) -> F(i)) -> F(n) {
            match xs {
                List[Int].Empty {} => k(n),
                List[Int].Item { value: let x, rest: let ys } =>
                    get[i => F(n)](ys, x, i => k(n)),
            }
        }";
        check(&mut session, family).unwrap();
        check(&mut session, family).unwrap();
        let twice = down.replace("use(x)", "use(use(x))");
        check(&mut session, &twice).unwrap();
        // A contextual entry decreases n. Both callback applications
        // re-enter the lexical lambda, but only the inner one preserves x.
        let calls = &session.previous.as_ref().unwrap().calls;
        let loops: BTreeSet<_> = calls
            .edges
            .iter()
            .filter(|e| e.from == e.to && calls.owners[&e.from].ends_with(".down"))
            .map(|e| e.pairs.clone())
            .collect();
        let saved = ((Parameter::Closure, Parameter::Closure), Change::Smaller);
        let input = (Parameter::Input(0), Parameter::Input(0));
        assert_eq!(
            loops,
            BTreeSet::from([
                Changes::from([(input, Change::Smaller)]),
                Changes::from([saved]),
                Changes::from([saved, (input, Change::Same)]),
            ])
        );
        check(&mut session, &down.replace("use(x)", "use(false)")).unwrap();

        // A captured call cannot pay for nondecreasing recursion in
        // the owner, or for a cycle through a named callback.
        for bad in [
            down.replace("down(k,", "down(n,"),
            twice.replace("down(k,", "down(n,"),
            down.replace("use: Bool -> Bool", "use: Bool ~> Bool"),
            family.replace("(ys, x, i =>", "(xs, x, i =>"),
            relay
                .replace(
                    "relay(f: Bool -> Bool, x: Bool)",
                    "relay[f: Bool -> Bool](x: Bool)",
                )
                .replace("relay(cycle, x)", "relay[cycle](x)"),
            relay.to_owned(),
            relay.replace("f(y)", "f(f(y))"),
        ] {
            assert_eq!(
                check(&mut session, &bad).err().unwrap().code,
                "purity_mismatch"
            );
            check(&mut session, down).unwrap();
        }
    }

    #[test]
    fn nested_callbacks_restore_both_ends_and_recheck_the_middle() {
        let mut session = CheckSession::default();
        let program = |body: &str| {
            format!(
                "fn apply(f: Int -> Int, x: Int) -> Int {{ f(x) }}
             fn twice(f: Int -> Int, x: Int) -> Int {{ {body} }}
             fn run(x: Int) -> Int {{ twice(n => n, x) + twice(n => n + 1, x) }}"
            )
        };
        let original = program("apply(f,x) + apply(f,x)");
        check(&mut session, &original).unwrap();
        let first = Arc::clone(session.previous.as_ref().unwrap());
        assert!(first.shortcut.is_some());
        for edit in [
            "let y = x; apply(f,y) + apply(f,y)",
            "let y = apply(f,x) + apply(f,x); y",
            "let h = f; let y = apply(h,x) + apply(h,x); y",
            "apply(f,x) + apply(f,x)",
        ] {
            check(&mut session, &program(edit)).unwrap();
            assert!(
                Arc::ptr_eq(&first, session.previous.as_ref().unwrap()),
                "{edit}"
            );
        }
        // An extra forwarding point between expansions cannot be placed
        // from either end. Only the exact solver input permits reuse.
        check(
            &mut session,
            &program("apply(f,x) + { let y = x; apply(f,y) }"),
        )
        .unwrap();
        let second = session.previous.as_ref().unwrap();
        assert!(!Arc::ptr_eq(&first, second));
        assert!(Arc::ptr_eq(&first.calls, &second.calls));
        check(&mut session, &program("apply(f,x) + 1")).unwrap();
        assert!(!Arc::ptr_eq(
            &first.calls,
            &session.previous.as_ref().unwrap().calls
        ));
    }

    #[test]
    fn invoking_an_ignored_callback_invalidates_the_previous_proof() {
        let mut session = CheckSession::default();
        let original = "fn touch(f: Nat -> Int) -> Int { 21 }
            fn left(n: Nat) -> Int decreases n {
                match n {
                    Nat.Zero {} => touch(right),
                    Nat.Succ { previous: let k } => left(k),
                }
            }
            fn right(n: Nat) -> Int decreases n {
                match n {
                    Nat.Zero {} => touch(left),
                    Nat.Succ { previous: let k } => right(k),
                }
            }";
        check(&mut session, original).unwrap();
        let before = Arc::clone(session.previous.as_ref().unwrap());
        for bad in [
            original.replace("21", "f(Nat.Zero {})"),
            original.replace("left(k)", "left(n)"),
        ] {
            assert_eq!(
                check(&mut session, &bad).unwrap_err().code,
                "invalid_decreases"
            );
            assert!(Arc::ptr_eq(&before, session.previous.as_ref().unwrap()));
        }
        check(&mut session, original).unwrap();
    }

    #[test]
    fn callbacks_cross_modules_and_lose_old_writes_on_deletion() {
        let mut session = CheckSession::default();
        let check = |session: &mut CheckSession, body: &str| {
            let helper = "pub type Box { pub field f: Nat -> Int; }
                pub fn idle(b: Box) -> Int { 7 }
                pub fn invoke(b: Box) -> Int { b.f(Nat.Zero {}) }
                pub fn send(k: Box -> Int, h: Nat -> Int) -> Int { k(Box { f: h }) }";
            let main = format!(
                "import helper;
                fn left(n: Nat) -> Int decreases n {{
                    match n {{
                        Nat.Zero {{}} => {body},
                        Nat.Succ {{ previous: let k }} => left(k),
                    }}
                }}
                fn right(n: Nat) -> Int {{ 0 }}
                fn main() -> Int {{ left(Nat.Zero {{}}) }}"
            );
            let modules = [main.as_str(), helper].map(|s| sporec_parser::parse(s).unwrap());
            session.check_package(&["main".to_owned(), "helper".to_owned()], &modules)
        };

        // Passing left is safe until a newly discovered call writes the
        // box into invoke's formal. Reaching left then closes a cycle.
        for body in [
            "helper.send(helper.idle, left)",
            "helper.send(helper.invoke, right)",
            "0",
            "helper.send(helper.idle, left)",
        ] {
            check(&mut session, body).unwrap();
            let before = Arc::clone(session.previous.as_ref().unwrap());
            assert!(before.history.is_some());
            let err = check(&mut session, "helper.send(helper.invoke, left)").unwrap_err();
            assert_eq!(err.code, "invalid_decreases");
            assert!(Arc::ptr_eq(&before, session.previous.as_ref().unwrap()));
        }
    }
}
