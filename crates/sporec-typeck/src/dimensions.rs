//! A face denotes a union of consistent partial endpoint assignments.
//! Fresh binder identities separate structural coordinates from terms.
use super::core::Face;
use super::*;

fn meet(a: &Subst, b: &Subst) -> Option<Subst> {
    if b.iter().any(|(x, v)| a.get(x).is_some_and(|w| w != v)) {
        return None;
    }
    let mut both = a.clone();
    both.extend(b.clone());
    Some(both)
}
fn covers(a: &Subst, b: &Subst) -> bool {
    a.iter().all(|(k, x)| b.get(k) == Some(x))
}
fn insert(cover: &mut Vec<Subst>, sub: Subst) {
    if cover.iter().any(|c| covers(c, &sub)) {
        return;
    }
    cover.retain(|c| !covers(&sub, c));
    cover.push(sub);
}

impl Face {
    fn cover(&self) -> Vec<Subst> {
        match self {
            Self::One => vec![Subst::new()],
            Self::Zero => vec![],
            Self::End(i, b) => vec![Subst::from([(
                i.clone(),
                T::local(if *b { "1" } else { "0" }),
            )])],
            Self::And(x, y) => {
                let mut out = vec![];
                let right = y.cover();
                for a in x.cover() {
                    for b in &right {
                        if let Some(sub) = meet(&a, b) {
                            insert(&mut out, sub);
                        }
                    }
                }
                out
            }
            Self::Or(x, y) => {
                let mut out = x.cover();
                for b in y.cover() {
                    insert(&mut out, b);
                }
                out
            }
        }
    }
    fn clause(s: &Subst) -> Self {
        s.iter()
            .map(|(k, x)| Self::End(k.clone(), x.head() == Some("1")))
            .reduce(|left, right| Self::And(Box::new(left), Box::new(right)))
            .unwrap_or(Self::One)
    }
    pub(super) fn rename(&self, f: &impl Fn(&str, bool) -> Face) -> Face {
        let g = |s: &Face| Box::new(s.rename(f));
        match self {
            Self::End(x, b) => f(x, *b),
            Self::And(a, b) => Self::And(g(a), g(b)),
            Self::Or(a, b) => Self::Or(g(a), g(b)),
            _ => self.clone(),
        }
    }
    fn holds(&self, sub: &Subst) -> bool {
        match self {
            Self::Zero => false,
            Self::One => true,
            Self::End(x, b) => sub.get(x).and_then(T::head) == Some(if *b { "1" } else { "0" }),
            Self::And(a, b) => a.holds(sub) && b.holds(sub),
            Self::Or(a, b) => a.holds(sub) || b.holds(sub),
        }
    }
    fn from_source(f: &ast::Face, block: &BTreeMap<String, String>, span: Span) -> Result<Self> {
        let sub = |a: &ast::Face| Self::from_source(a, block, span).map(Box::new);
        Ok(match f {
            ast::Face::Constant(true) => Self::One,
            ast::Face::Constant(false) => Self::Zero,
            ast::Face::End(n, b) => Self::End(
                block.get(n).cloned().ok_or_else(|| {
                    error(
                        span,
                        "unknown_dimension",
                        "a face must use this cube's dimensions",
                    )
                })?,
                *b,
            ),
            ast::Face::And(x, y) => Self::And(sub(x)?, sub(y)?),
            ast::Face::Or(x, y) => Self::Or(sub(x)?, sub(y)?),
        })
    }
}

pub(super) fn cube_view(ty: &T) -> Option<T> {
    if matches!(&**ty, Cube(..)) {
        return Some(ty.clone());
    }
    if !ty.is("builtin.Path") {
        return None;
    }
    let [carrier, left, right] = ty.args() else {
        return None;
    };
    Some(
        Cube(
            vec!["#i".into()],
            carrier.clone(),
            vec![
                (Face::End("#i".into(), false), left.clone()),
                (Face::End("#i".into(), true), right.clone()),
            ],
        )
        .into(),
    )
}

pub(super) fn dim_sub(vars: &[String], args: &[String]) -> Subst {
    vars.iter()
        .zip(args)
        .map(|(n, v)| (n.clone(), T::local(v)))
        .collect()
}
fn abstract_dims(names: &[String], body: T) -> T {
    let vars = names
        .iter()
        .map(|n| Slot::new(n, T::named("#dimension")))
        .collect::<Vec<_>>();
    body.lambda(&vars)
}

impl Checker {
    fn bind_dimensions(
        &mut self,
        scope: &mut Env,
        params: &[String],
        span: Span,
    ) -> Result<Vec<String>> {
        let mut seen = BTreeSet::new();
        let mut names = vec![];
        for name in params {
            if name != "_" && !seen.insert(name) {
                return Err(error(span, "duplicate_dimension", "repeated dimension"));
            }
            let id = self.key(if name == "_" { "#_" } else { name });
            if name != "_" {
                scope.dimensions.insert(name.clone(), id.clone());
            }
            names.push(id);
        }
        Ok(names)
    }

    pub(super) fn cube(
        &mut self,
        env: &Env,
        params: &[String],
        body: &Expr,
        boundary: &[(ast::Face, Expr)],
        span: Span,
    ) -> Result<T> {
        let mut scope = env.clone();
        let names = self.bind_dimensions(&mut scope, params, span)?;
        let block = params
            .iter()
            .cloned()
            .zip(names.iter().cloned())
            .filter(|(n, _)| n != "_")
            .collect();
        let output = self.type_term(&scope, body)?;
        self.require_kan(&scope, &output, body.span);
        let mut walls: Vec<(Subst, T)> = vec![];
        for (f, b) in boundary {
            let clauses = Face::from_source(f, &block, span)?.cover();
            if clauses.is_empty() {
                // Even an impossible wall is a lexical scope.
                self.synth(&scope, b, Some(&output))?.flow.pure(b.span)?;
            }
            for s in clauses {
                // The fibre may become a list, record, etc. only after
                // imposing this face. Introductions need the restricted
                // expected type and the corresponding coordinate values.
                let mut on_face = scope.clone();
                for name in on_face.dimensions.values_mut() {
                    if let Some(end) = s.get(name).and_then(T::head) {
                        *name = end.to_owned();
                    }
                }
                let ty = self.reduce(&scope, &output.sub(&s));
                let v = self.infer(&on_face, b, Some(&ty))?;
                v.flow.pure(b.span)?;
                for (r, w) in &walls {
                    if let Some(both) = meet(&s, r)
                        && !self.equal_at(
                            env,
                            &output.sub(&both),
                            &v.term.sub(&both),
                            &w.sub(&both),
                        )
                    {
                        return Err(error(
                            b.span,
                            "incompatible_faces",
                            "boundary terms disagree on an inhabited overlap",
                        ));
                    }
                }
                walls.push((s, v.term));
            }
        }
        let boundaries = walls
            .into_iter()
            .map(|(s, b)| (Face::clause(&s), b))
            .collect();
        Ok(Cube(names, output, boundaries).into())
    }

    pub(super) fn dimension_lambda(
        &mut self,
        env: &Env,
        params: &[String],
        body: &Expr,
        want: Option<&T>,
    ) -> Result<Value> {
        let mut scope = env.clone();
        let mut names = self.bind_dimensions(&mut scope, params, body.span)?;
        let mut b = body;
        let expected = want.and_then(|t| cube_view(&self.reduce(env, t)));
        if let Some(Cube(vars, _, _)) = expected.as_deref() {
            while names.len() < vars.len() {
                let Term::Dimension {
                    lambda: true,
                    params,
                    body,
                    ..
                } = &b.node
                else {
                    break;
                };
                names.extend(self.bind_dimensions(&mut scope, params, body.span)?);
                b = body;
            }
        }
        let out = if let Some(Cube(vars, result, _)) = expected.as_deref() {
            if vars.len() != names.len() {
                return Err(error(
                    b.span,
                    "dimension_arity",
                    "different dimension counts",
                ));
            }
            Some(result.sub(&dim_sub(vars, &names)))
        } else {
            None
        };
        let v = self.infer(&scope, b, out.as_ref())?;
        v.flow.pure(b.span)?;
        self.require_kan(&scope, &v.ty, b.span);
        let ty = if let Some(Cube(vars, result, faces)) = expected.as_deref() {
            let candidate = v.term.sub(&dim_sub(&names, vars));
            for (f, boundary) in faces {
                for sub in f.cover() {
                    if !self.equal_at(
                        env,
                        &result.sub(&sub),
                        &candidate.sub(&sub),
                        &boundary.sub(&sub),
                    ) {
                        return Err(error(
                            b.span,
                            "wrong_boundary",
                            "dimension abstraction does not satisfy its boundary",
                        ));
                    }
                }
            }
            want.unwrap().clone()
        } else {
            Cube(names.clone(), v.ty, vec![]).into()
        };
        Ok(Value::new(abstract_dims(&names, v.term), ty))
    }

    pub(super) fn project(&mut self, env: &Env, p: &Expr, coords: &[String]) -> Result<Value> {
        let mut coords = coords
            .iter()
            .map(|c| match c.as_str() {
                "0" | "1" => Ok(c.clone()),
                _ => env.dimensions.get(c).cloned().ok_or_else(|| {
                    error(
                        p.span,
                        "unknown_dimension",
                        "a coordinate must be a dimension or an endpoint",
                    )
                }),
            })
            .collect::<Result<Vec<_>>>()?;
        let value = self.infer(env, p, None)?;
        let ty = self.reduce(env, &value.ty);
        let Some(view) = cube_view(&ty) else {
            return Err(error(p.span, "not_cube", format!("cannot project {ty}")));
        };
        let Cube(vars, body, faces) = &*view else {
            unreachable!()
        };
        if coords.is_empty() || coords.len() > vars.len() {
            return Err(error(p.span, "dimension_arity", "invalid coordinate count"));
        }
        if vars.len() == coords.len() {
            let out = body.sub(&dim_sub(vars, &coords));
            return Ok(Value::new(At(value.term, coords, view), out).with(value.flow));
        }
        // Project out the original formal prefix even when an actual
        // coordinate happens to be an endpoint. Only the term retains the
        // original faces. Full application can compute all of them later.
        let rest = &vars[coords.len()..];
        let fresh = rest
            .iter()
            .map(|n| self.key(core::name(n)))
            .collect::<Vec<_>>();
        let rename = dim_sub(rest, &fresh);
        coords.extend(fresh.iter().cloned());
        let sub = dim_sub(vars, &coords);
        let projected = faces
            .iter()
            .filter_map(|(f, b)| {
                let g = f.rename(&|name, end| {
                    rename
                        .get(name)
                        .and_then(T::head)
                        .map_or(Face::Zero, |i| Face::End(i.into(), end))
                });
                (!g.cover().is_empty()).then(|| (g, b.sub(&sub)))
            })
            .collect();
        let out = Cube(fresh.clone(), body.sub(&sub), projected);
        let term = if value.flow.is_pure() {
            abstract_dims(&fresh, At(value.term, coords, view).into())
        } else {
            // Acquiring the cube is strict even if the residual line is
            // never projected or projected more than once.
            let saved = self.key("cube");
            let body = abstract_dims(&fresh, At(T::local(&saved), coords, view).into());
            Let(saved, value.term.argument(true, false), body).into()
        };
        Ok(Value::new(term, out).with(value.flow))
    }

    // Restrict the actual coordinates, not the formal block. On a diagonal
    // the two endpoint tests may collapse to one or contradict each other.
    pub(super) fn boundary_cases(view: &T, coords: &[String]) -> impl Iterator<Item = Subst> {
        let Cube(vars, _, faces) = &**view else {
            unreachable!()
        };
        let sub = dim_sub(vars, coords);
        faces.iter().flat_map(move |(f, _)| {
            f.rename(&|x, b| match sub[x].head().unwrap() {
                "0" if !b => Face::One,
                "1" if b => Face::One,
                "0" | "1" => Face::Zero,
                name => Face::End(name.into(), b),
            })
            .cover()
        })
    }

    pub(super) fn boundary(view: &T, coords: &[String]) -> Option<T> {
        let Cube(vars, _, faces) = &**view else {
            return None;
        };
        if coords.len() != vars.len() {
            return None;
        }
        let sub = dim_sub(vars, coords);
        faces
            .iter()
            .find(|(f, _)| f.holds(&sub))
            .map(|(_, b)| b.sub(&sub))
    }

    // Finite eta checking is directed by an actual value and a target.
    // Checking the fibre under a fresh coordinate must also *apply* its
    // coercion. Acquiring an effectful cube stays outside the lambda.
    pub(super) fn adapt_cube(
        &mut self,
        env: &Env,
        v: &Value,
        a: &T,
        b: &T,
        span: Span,
    ) -> Result<Option<T>> {
        let (Some(left), Some(right)) = (cube_view(a), cube_view(b)) else {
            return Ok(None);
        };
        let (Cube(xs, t, source_faces), Cube(ys, u, faces)) = (&*left, &*right) else {
            return Ok(None);
        };
        if xs.len() != ys.len() {
            return Ok(None);
        }
        let src = t.sub(&dim_sub(xs, ys));
        if !self.compatible(env, &src, u) {
            return Ok(None);
        }
        let saved = self.key("cube");
        let unbounded = source_faces.is_empty();
        let applied = Value::new(At(T::local(&saved), ys.clone(), left), src.clone());
        let body = self.restrict_view(env, &applied, &src, u, span)?;
        let candidate = body.sub(&Subst::from([(saved.clone(), v.term.clone())]));
        for (g, expected) in faces {
            for s in g.cover() {
                if !self.equal_at(env, &u.sub(&s), &candidate.sub(&s), &expected.sub(&s)) {
                    return Ok(None);
                }
            }
        }
        // Weakening forgets faces in the type, not in the computation of a
        // later projection. Keep the source view on the eta-expanded body.
        if body == applied.term && unbounded {
            return Ok(Some(v.term.clone()));
        }
        Ok(Some(
            Let(
                saved,
                v.term.argument(!v.flow.is_pure(), false),
                abstract_dims(ys, body),
            )
            .into(),
        ))
    }

    pub(super) fn same_cube(&self, env: &Env, a: &T, b: &T) -> bool {
        let (Some(left), Some(right)) = (cube_view(a), cube_view(b)) else {
            return false;
        };
        let (Cube(xs, t, fs), Cube(ys, u, gs)) = (&*left, &*right) else {
            return false;
        };
        if xs.len() != ys.len() || !self.equal(env, t, &u.sub(&dim_sub(ys, xs))) {
            return false;
        }
        // A value in a contractible type may satisfy an extra wall, but
        // the wall still changes the shape of an extension type. Check
        // actual entailment on every generating face, in both directions.
        let entails =
            |src: &[(Face, T)], dst: &[(Face, T)], from: &[String], to: &[String], fibre: &T| {
                let rename = dim_sub(from, to);
                dst.iter().all(|(g, y)| {
                    g.cover().iter().all(|s| {
                        let sub = rename.iter().map(|(k, x)| (k.clone(), x.sub(s))).collect();
                        src.iter()
                            .find(|(f, _)| f.holds(&sub))
                            .is_some_and(|(_, x)| {
                                self.equal_at(env, &fibre.sub(s), &x.sub(&sub), &y.sub(s))
                            })
                    })
                })
            };
        entails(fs, gs, xs, ys, u) && entails(gs, fs, ys, xs, t)
    }
}
