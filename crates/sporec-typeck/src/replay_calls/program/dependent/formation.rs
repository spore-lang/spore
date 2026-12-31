//! Supply strict syntax witnesses. A bad choice here is a type error in
//! Agda: both the source pattern index and the kernel type must unify.
//! Only generic parameters of the outer function are abstract.
use super::signature::{Code, Motive, Projection};
use std::{collections::BTreeMap, fmt::Write};

fn under(op: &str, n: usize, value: &str) -> String {
    format!("{}{value}{}", format!("({op} ").repeat(n), ")".repeat(n))
}

fn prefix(n: usize) -> String {
    under("P.take", n, "(P.stop _)")
}

// A projection is available when all skipped binders are weakenings.
// The two witnesses are different even for fields with identical types.
fn available(arity: usize, k: usize, i: usize) -> String {
    let slot = if i < k {
        format!("(P.Select.again {})", prefix(k - i - 1))
    } else {
        let at = if i + 1 == arity {
            "P.Select.sole′"
        } else {
            "P.Select.first′"
        };
        under("P.Select.omit", i - k, at)
    };
    under("P.Select.keep", i.min(k), &slot)
}

impl Projection {
    pub(super) fn audit(&self, out: &mut String, live: &[Code]) -> Option<()> {
        let j = self.family;
        let positions = super::seq(self.positions.iter().map(|n| Some(n.to_string())))?;
        let written = super::seq(self.domains.iter().map(Code::pattern))?;
        let observed = super::seq(live.iter().map(Code::pattern))?;
        writeln!(
            out,
            "    formals = {written}
    application : Audit.Applied {j} {positions} formals {observed}
    application = Audit.applied refl refl refl refl refl"
        )
        .ok()
    }

    fn form(&self, out: &mut String, shape: &str, arity: usize) -> Option<String> {
        let j = self.family;
        let xs = &self.positions;
        let (args, signature) = if xs.iter().copied().eq(0..arity) {
            (
                format!("(Goals.Read.prefix {j} (P.complete {shape}))"),
                "(S.Layout.signature schema)".to_owned(),
            )
        } else {
            self.assign(out, shape, arity)?
        };
        writeln!(
            out,
            "        family′ : Goals.Read.Declared {shape} goal formals
        family′ = Goals.Read.declared {args} {signature}"
        )
        .ok()?;
        Some("(Goals.Read.Declared.instantiate family′ F)".into())
    }

    fn assign(&self, out: &mut String, shape: &str, arity: usize) -> Option<(String, String)> {
        let j = self.family;
        let xs = &self.positions;
        // Name each typed substitution once. Its context and its arguments
        // both occur in the next one, including after a repeated read.
        let k = xs
            .iter()
            .zip(0..arity)
            .take_while(|(i, n)| **i == *n)
            .count()
            .min(arity.checked_sub(1)?);
        writeln!(
            out,
            "        receive{k} = Goals.Read.from-fields {shape} {j} {}",
            prefix(k)
        )
        .ok()?;
        let mut outer = BTreeMap::new();
        let mut types = Vec::new();
        let base = &self.domains[..k];
        for (i, t) in base.iter().enumerate() {
            types.push(field(&base[..i], t, &mut outer)?);
        }
        for (n, &i) in xs.iter().enumerate().skip(k) {
            let prev = format!("{shape} receive{n}");
            let (step, proof) = match &self.domains[n] {
                &Code::TYPE => {
                    let read = if i + 1 == arity {
                        "P.newest"
                    } else {
                        "(P.earlier P.newest _)"
                    };
                    (
                        format!("Bind.result {prev} {} {read}", slot(i)),
                        "S.universe".into(),
                    )
                }
                Code::Prior(b) if *b >= k => {
                    let at = under("Goals.Read.older", steps(n, *b)?, "Goals.Read.recent");
                    let access = available(arity, xs[*b] + 1, i);
                    (
                        format!("Use.result {prev} {at} {access}"),
                        under("S.weaken", steps(n, *b)?, "S.decode"),
                    )
                }
                t => {
                    // A field inside the prefix is read under the remaining
                    // binders. The later arguments weaken that same type.
                    let ty = if i < k {
                        let extra = k - i - 1;
                        let ty = under("S.weaken", extra + 1, &types[i]);
                        under("S.compose", extra, &format!("(S.held {ty})"))
                    } else {
                        field(base, t, &mut outer)?
                    };
                    (
                        format!("Select.result {prev} {}", available(arity, k, i)),
                        under("S.advance", n - k, &format!("(S.held {ty})")),
                    )
                }
            };
            types.push(proof);
            writeln!(out, "        receive{} = Goals.Read.{step}", n + 1).ok()?;
        }
        Some((
            format!("(Goals.Read.Chosen.arguments receive{})", xs.len()),
            signature(types),
        ))
    }
}

// The checked goal determines the family and each projection. Only
// the interpretation of a generic family remains a parameter. The
// Agda index checks even the last position against the observed goal.
pub(super) fn family(
    out: &mut String,
    indent: &str,
    goal: &Code,
    shape: &str,
    arity: usize,
) -> Option<String> {
    let (Code::Named(i), args) = goal.spine() else {
        return None;
    };
    let j = i.checked_sub(Code::GENERIC)?;
    let vars = args
        .iter()
        .map(|x| match x {
            Code::Prior(i) => Some(*i),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let rule = match vars.as_slice() {
        [0] => "plain",
        [0, rest @ ..] if rest.iter().copied().eq(1..=arity) => "Full.instantiate",
        [0, rest @ ..] => {
            writeln!(out, "{indent}receive0 = Goals.Read.begin {shape} {j}").ok()?;
            for (n, &i) in rest.iter().enumerate() {
                let index = position(i.checked_sub(1)?);
                writeln!(
                    out,
                    "{indent}receive{} = Goals.Read.Append.result {shape} receive{n} {index}",
                    n + 1
                )
                .ok()?;
            }
            return Some(format!(
                "(Goals.Read.choose {shape} receive{} F)",
                rest.len()
            ));
        }
        _ => return None,
    };
    Some(format!("(Goals.Read.{rule} {shape} {j} F)"))
}

pub(super) fn product(motive: &Motive, types: &[Code], exchange: Option<usize>) -> Option<String> {
    let shape = "(S.Layout.telescope schema)";
    let mut steps = String::new();
    let (head, args) = motive.goal.spine();
    let (levels, bind, level, origin) = match (head, args.as_slice()) {
        (Code::Named(2), [Code::Prior(x), Code::Prior(y)]) => (
            "r",
            "",
            "",
            format!(
                "(Goals.Read.equal {shape} {} {})",
                slot(x.checked_sub(1)?),
                slot(y.checked_sub(1)?)
            ),
        ),
        _ => (
            "k r",
            "λ F → ",
            "{k = k} ",
            match &motive.projection {
                Some(p) => p.form(&mut steps, shape, types.len())?,
                None => family(&mut steps, "        ", &motive.goal, shape, types.len())?,
            },
        ),
    };
    let proof = match exchange {
        None => format!("Branches.Handler.Given.Observed.result step {level}{{r = r}} schema"),
        Some(parameter) => {
            let [x, y] = types else { return None };
            let mut outer = BTreeMap::new();
            let a = field(&[], x, &mut outer)?;
            let b = field(&[], y, &mut outer)?;
            format!(
                "Branches.Exchange.Checked.With.result {{search-depth}} query {{{}}} {{{}}} goal {parameter} tt accepted\n          {level}{{r = r}} {a} {b} refl refl refl refl",
                x.pattern()?,
                y.pattern()?
            )
        }
    };
    Some(format!(
        "      module Branch {{{levels} : Level}} where\n{steps}        deliver = {bind}{proof} {origin}\n"
    ))
}

fn steps(n: usize, i: usize) -> Option<usize> {
    n.checked_sub(i + 1)
}

fn field(prior: &[Code], t: &Code, outer: &mut BTreeMap<usize, usize>) -> Option<String> {
    let n = prior.len();
    // Reusing a previous classifier weakens that classifier. This is
    // particularly important for two distinct proofs of the same Id.
    if t != &Code::TYPE
        && let Some(i) = prior.iter().position(|p| p == t)
    {
        return Some(under("S.weaken", n - i, &field(&prior[..i], t, outer)?));
    }
    let var = |i| Some(under("S.older", steps(n, i)?, "S.newest"));
    let (head, args) = t.spine();
    Some(match (head, args.as_slice()) {
        (Code::Named(0), []) => "S.universe".into(),
        (Code::Named(3), []) => "S.boolean".into(),
        (Code::Unit, []) => "S.unit".into(),
        (Code::Prior(i), []) => under("S.weaken", steps(n, *i)?, "S.decode"),
        (Code::Named(1), [a, Code::Named(0)]) => format!("(S.family {})", field(prior, a, outer)?),
        (Code::Named(2), [Code::Prior(i), Code::Prior(j)]) => {
            format!("(S.identity {} {})", var(*i)?, var(*j)?)
        }
        (Code::Prior(f), [Code::Prior(i)]) => format!(
            "(S.apply {} {})",
            under("S.earlier", steps(n, *f)?, "S.recent"),
            var(*i)?
        ),
        (Code::Named(j), _)
            if *j >= Code::GENERIC
                && args.len() <= n
                && args.iter().enumerate().all(|(i, x)| **x == Code::Prior(i)) =>
        {
            let k = j - Code::GENERIC;
            let arity = args.len();
            (*outer.entry(k).or_insert(arity) == arity).then_some(())?;
            under("S.weaken", n - arity, &format!("(S.parameter {k} X{k})"))
        }
        _ => return None,
    })
}

fn signature(mut types: Vec<String>) -> String {
    let Some(last) = types.pop() else {
        return "S.empty".into();
    };
    types
        .into_iter()
        .rev()
        .fold(format!("(S.last {last})"), |rest, ty| {
            format!("(S.more {ty} {rest})")
        })
}

pub(super) fn layout(ts: &[Code]) -> Option<String> {
    let mut context = vec!["Γ".to_owned()];
    let mut outer = BTreeMap::new();
    let mut fields = Vec::with_capacity(ts.len());
    for (i, t) in ts.iter().enumerate() {
        let proof = field(&ts[..i], t, &mut outer)?;
        context.push(format!("({} K.▻ S.classifier {i} {proof})", context[i]));
        fields.push(proof);
    }
    // A family declared later may use an earlier family. Bind them by
    // prefix length before referring to their classifiers in a context.
    let mut parameters: Vec<_> = outer.into_iter().collect();
    parameters.sort_by_key(|&(_, n)| n);
    let (mut levels, mut types) = (String::new(), String::new());
    for (i, n) in parameters {
        write!(levels, " l{i}").ok()?;
        write!(types, " {{X{i} : K.Ty {} l{i}}}", context.get(n)?).ok()?;
    }
    let evidence = signature(fields);
    Some(format!(
        "    module Fields {{g{levels}}} {{Γ : K.Ctx g}}{types} where
      schema : S.Layout Γ (Constructor.types ctor)
      schema = S.layout {evidence}\n"
    ))
}

fn slot(k: usize) -> String {
    format!(
        "(P.Located.position (P.locate (S.Layout.telescope schema) {}))",
        position(k)
    )
}

pub(super) fn primitive(i: usize) -> Option<&'static str> {
    match i {
        0 => Some("S.unit"),
        1 => Some("S.boolean"),
        _ => None,
    }
}

// The classifier of the *next* field may be a type in the payload
// currently being inspected. Its position is the actual returned term.
pub(super) fn classifier(ts: &[Code], op: usize) -> Option<String> {
    let mut out = layout(ts)?;
    let (domain, proof) = if let Some(i) = op.checked_sub(ts.len()) {
        let t = [Code::Unit, Code::BOOL].get(i)?.pattern()?;
        (t, format!("Tagged.constant {i} refl {}", primitive(i)?))
    } else {
        (ts[op] == Code::TYPE).then_some(())?;
        let n = steps(ts.len(), op)?;
        let decode = if n == 0 {
            "P.newest".into()
        } else {
            format!(
                "(P.earlier P.newest {})",
                under("K._∘_ K.wk", n - 1, "K.wk")
            )
        };
        (
            Code::Prior(op).pattern()?,
            format!("Tagged.decode {} {decode}", slot(op)),
        )
    };
    writeln!(out,
        "      classifier : Tagged.Classifier schema names {op} {domain} _\n      classifier = {proof}"
    ).ok()?;
    Some(out)
}

pub(super) fn position(n: usize) -> String {
    under("P.skip", n, "P.here")
}

// A computed match has two different field positions. The value
// position comes from the checker visit and the classifier position
// from the declaration. Agda additionally verifies both source runs.
pub(super) fn computed(
    out: &mut String,
    ts: &[Code],
    op: Option<usize>,
    index_of_type: usize,
) -> Option<()> {
    let mut bind = layout(ts)?;
    let (index, operator, proof) = if let Some(i) = op {
        let Code::Prior(j) = ts.get(i)? else {
            return None;
        };
        (ts.get(*j)? == &Code::TYPE).then_some(())?;
        let mut dec = "P.newest".to_owned();
        for _ in *j..i {
            dec = format!("(P.earlier {dec} K.wk)");
        }
        let tail = steps(ts.len(), i)?;
        if tail > 0 {
            let drop = under("K._∘_ K.wk", tail - 1, "K.wk");
            dec = format!("(P.earlier {dec} {drop})");
        }
        dec = under("P.compose", steps(i, *j)? + usize::from(tail > 0), &dec);
        let proof = format!(
            "Result.project {{layout = schema}} {} {} {dec} selected fs σ",
            slot(*j),
            slot(i)
        );
        (*j, format!("(neutral {i})"), proof)
    } else {
        ts.is_empty().then_some(())?;
        (
            0,
            "one".into(),
            "Result.empty {Γ = Γ} selected σ".to_owned(),
        )
    };
    writeln!(out,
        "    selected : Result.Selection search-depth names family program ctor {index} {operator}\n    selected = Result.selected tt accepted tt TypeArm{index_of_type}.accepted refl refl refl"
    ).ok()?;
    writeln!(bind,
        "      checked = λ (fs : Bridge.Codecs (S.Layout.telescope schema)) (σ : Substitution) → {proof}"
    ).ok()?;
    out.push_str(&bind);
    Some(())
}
