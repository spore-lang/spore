//! A declaration warning is not a constraint. We collect typed telescopes
//! during formation and inspect them only after transparent bodies are known.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Recovery {
    Missing,
    Blocked,
    Recoverable,
}
use Recovery::*;

pub(super) struct Site {
    file: usize,
    scope: String,
    binders: Vec<(Span, Slot)>,
    sources: Vec<T>,
    family: Option<T>,
}

impl Checker {
    pub(super) fn telescope(
        &mut self,
        env: &Env,
        params: &[Param],
        slots: &[Slot],
        result: &T,
        body: Option<&T>,
    ) {
        if env.trusted || params.is_empty() {
            return;
        }
        let mut sources = vec![];
        let mut output = self.whnf(result);
        let mut implementation = body.cloned();
        // The initial arrow describes the invocation itself. Only arrows
        // nested inside its arguments and result constrain callback purity.
        if let Pi(xs, _, b) = &*output {
            sources.extend(xs.iter().map(|s| s.ty.clone()));
            implementation = implementation.map(|f| f.call(xs.iter().map(Slot::term).collect()));
            output = b.clone();
        }
        let family = if matches!(&*self.whnf(&output), Universe(_)) {
            let Some(t) = implementation else { return };
            Some(t)
        } else {
            sources.push(output);
            None
        };
        let binders = params
            .iter()
            .zip(slots)
            .map(|(p, s)| (p.name.span, s.clone()))
            .collect();
        self.sites.push(Site {
            file: env.file,
            scope: env.scope.clone(),
            binders,
            sources,
            family,
        });
    }

    fn source(&self, t: &T, key: &str, fuel: usize) -> Recovery {
        if !t.contains(key) {
            return Missing;
        }
        if fuel == 0 {
            return Blocked;
        }
        let visit = |t: &T| self.source(t, key, fuel - 1);
        let reduced = self.whnf(t);
        if &reduced != t {
            return visit(&reduced);
        }
        let best = |xs: &[Slot]| xs.iter().map(|p| visit(&p.ty)).max().unwrap_or(Missing);
        match &**t {
            Local(_) => Recoverable,
            Nominal(_, args) => args.iter().map(visit).max().unwrap_or(Missing),
            Pi(ps, e, b) => best(ps)
                .max(visit(b))
                .max(e.iter().map(visit).max().unwrap_or(Missing)),
            Forall(ps, b) => best(ps).max(visit(b)),
            Sigma(ps) => best(ps),
            Record(h, fs) => fs
                .iter()
                .map(|(_, x)| visit(x))
                .fold(visit(h), Recovery::max),
            Cube(_, b, faces) => faces
                .iter()
                .map(|(_, x)| visit(x))
                .fold(visit(b), Recovery::max),
            Select(..) => Missing,
            Call(f, args) | Instantiate(f, args) if f.head() == Some(key) => {
                let mut seen = BTreeSet::new();
                if args
                    .iter()
                    .all(|x| matches!(&**x,Local(n) if seen.insert(n)))
                {
                    Recoverable
                } else {
                    Blocked
                }
            }
            // No inversion of neutral applications and stuck eliminators.
            _ => Blocked,
        }
    }

    pub(super) fn implicit_warnings(&mut self) {
        for (q, h) in self.headers.clone() {
            let d = self.world.defs[&q].clone();
            if d.trusted {
                continue;
            }
            self.in_scope(&d.scope, |c| {
                let item = d.contract();
                let definition = c.report.image.definitions.get(&q).cloned();
                let Some(ty) = definition
                    .as_ref()
                    .map(|def| def.ty.clone())
                    .or_else(|| h.ty(world::callable(item.kind)))
                else {
                    return;
                };
                let mut body = definition.map(|def| c.open_body(&q, &def.body).clone());
                if world::instance(item.kind)
                    && let Some(r) = &h.env.receiver
                {
                    body = body.map(|b| b.call(vec![r.term.clone()]));
                }
                let mut ty = ty;
                if !item.generics.is_empty()
                    && world::callable(item.kind)
                    && let Forall(ps, r) = &*ty
                {
                    body = body.map(|b| b.instantiate(ps.iter().map(Slot::term).collect()));
                    c.telescope(&h.env, &item.generics, ps, r, body.as_ref());
                    ty = r.clone();
                }
                if world::callable(item.kind)
                    && let Pi(ps, _, r) = &*ty
                {
                    body = body.map(|b| b.call(ps.iter().map(Slot::term).collect()));
                    ty = r.clone();
                }
                if let Some(x) = &item.annotation
                    && let Term::Arrow {
                        implicit: true,
                        params,
                        ..
                    } = &x.node
                    && let Forall(ps, r) = &*ty
                    && let Some(b) = body
                {
                    let implementation = b.instantiate(ps.iter().map(Slot::term).collect());
                    c.telescope(&h.env, params, ps, r, Some(&implementation));
                }
            });
        }
        let mut warned = BTreeSet::new();
        for site in std::mem::take(&mut self.sites) {
            self.in_scope(&site.scope, |c| {
                let mut sources = site.sources;
                if let Some(t) = site.family {
                    sources.push(c.whnf(&t));
                }
                // Each binder can mention only earlier binders. One reverse
                // traversal computes the dependency closure, without seeding
                // disconnected groups or comparing source spellings.
                for (span, p) in site.binders.into_iter().rev() {
                    if p.key == "_" {
                        continue;
                    }
                    let status = sources
                        .iter()
                        .map(|t| c.source(t, &p.key, 64))
                        .max()
                        .unwrap_or(Missing);
                    if status != Missing {
                        sources.push(p.ty);
                    } else if warned.insert((site.file, span.start, span.end)) {
                        let name = core::name(&p.key);
                        let msg = format!(
                            "implicit parameter '{name}' has no inference source, supply it explicitly"
                        );
                        c.report
                            .warnings
                            .push(error(span, "W_IMPLICIT_UNINFERABLE", msg).at(site.file));
                    }
                }
            });
        }
    }
}
