//! Bidirectional checking for the opt-in edition.
mod audit;
pub use audit::primitive_names;
mod bindings;
pub mod core;
mod coverage;
mod lexical;
mod library;
pub use library::{StandardModule, check_standard};
mod blocks;
mod calls;
mod coercion;
mod completion;
mod data;
mod dimensions;
mod erasure;
mod identity;
mod purity;
pub use erasure::Layout;
mod evidence;
mod indices;
mod infer;
mod inferability;
mod kan;
mod normalize;
pub mod numeric;
pub use core::T as Type;
pub use normalize::{arithmetic, divide, nat_arithmetic};
mod patterns;
pub mod platform;
mod positivity;
mod projections;
#[cfg(test)]
mod replay_calls;
mod solve;
mod task;
mod termination;
pub use termination::CheckSession;
mod types;
mod universe;
mod variance;
mod views;
mod world;

use core::{
    ArmHead, Form::*, Height, Image, Pat, Purity, Slot, Subst, T, bind, plain_arm, sub_slots,
};
use sporec_parser::{self as ast, Expr, Item, Kind, Param, Pattern, Source, Span, Statement, Term};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use world::{Decl, World};

#[derive(Debug, Clone)]
pub struct Problem {
    pub file: Option<usize>,
    pub span: Span,
    pub code: &'static str,
    pub message: String,
    pub help: Option<String>,
    pub hole: Option<Box<HoleContext>>,
}

#[derive(Debug, Clone)]
pub struct HoleContext {
    pub expected: Option<Type>,
    pub equality_candidate: Option<String>,
    pub bindings: Vec<(String, Type, bool)>,
    pub evidence: Vec<Type>,
    pub static_position: bool,
}

type Result<A> = std::result::Result<A, Problem>;

// Use segmented stacks at the recursive passes. A declaration may refer
// to arbitrarily many other declarations while its own frame is active.
fn descend<A>(visit: impl FnOnce() -> A) -> A {
    stacker::maybe_grow(512 * 1024, 4 * 1024 * 1024, visit)
}
fn sanitize_message(text: String) -> String {
    text.replace("#root.", "").replace(".#instance:", ".")
}
fn error(span: Span, code: &'static str, message: impl Into<String>) -> Problem {
    Problem {
        file: None,
        span,
        code,
        message: sanitize_message(message.into()),
        help: None,
        hole: None,
    }
}
impl Problem {
    // The innermost declaration owns the span. A caller may reside in
    // another file and must not reassign a diagnostic from its callee.
    fn at(mut self, file: usize) -> Self {
        self.file.get_or_insert(file);
        self
    }

    fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(sanitize_message(help.into()));
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceMember {
    /// Declaration key in `signatures`, without any internal `#root.` prefix.
    pub key: String,
    /// User-file declaration location `(file_index, name_span)`, or `None` for stdlib.
    pub target: Option<(usize, Span)>,
}

/// A successful instance selection in user code, including implicit `as type`
/// and `as fn` interpretations. Declaration and record labels are excluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberSelection {
    /// Index of the module containing the use site.
    pub file: usize,
    /// Byte range of the expression being selected or interpreted.
    pub span: Span,
    /// Declaration key, with the same qualification as [`InstanceMember::key`].
    pub key: String,
    /// Field, property, method, or implicit interpretation.
    pub kind: Kind,
    /// Instantiated views from the lookup start to the defining owner, inclusive.
    pub path: Vec<Type>,
    /// Receiver type substituted for `Self`, which may differ from the owner.
    pub self_type: Type,
    /// Member type after binding the receiver, before any call arguments.
    pub ty: Type,
}

// A retry replaces an earlier selection at the same site. An interpretation
// can share its span with the field or property that supplies the receiver.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct SelectionSite {
    file: usize,
    start: usize,
    end: usize,
    interpretation: bool,
}

#[derive(Default, Debug)]
pub struct Report {
    pub signatures: BTreeMap<String, T>,
    /// Instance declarations, selections, and record field labels in user files,
    /// keyed by file index and byte end.
    pub instance_members: BTreeMap<(usize, usize), InstanceMember>,
    pub warnings: Vec<Problem>,
    pub image: Image,
}

#[derive(Clone, Debug)]
struct Value {
    term: T,
    ty: T,
    flow: Purity,
}
impl Value {
    fn new(term: impl Into<T>, ty: impl Into<T>) -> Self {
        Self {
            term: term.into(),
            ty: ty.into(),
            flow: Purity::default(),
        }
    }
    fn with(mut self, flow: Purity) -> Self {
        self.flow.merge(flow);
        self
    }
}

#[derive(Clone)]
struct Choice {
    targets: Vec<Value>,
    overloaded: bool,
}

#[derive(Clone, Default)]
struct Env {
    scope: String,
    owner: Option<String>,
    // Most argument, branch and header environments only read bindings.
    locals: Rc<BTreeMap<String, Value>>,
    local_order: Rc<Vec<String>>,
    shadowed: BTreeMap<String, Value>,
    pending: BTreeSet<String>,
    local_levels: BTreeMap<String, Vec<String>>,
    kan_binders: Subst,
    levels: BTreeMap<String, Height>,
    dimensions: BTreeMap<String, String>,
    bounds: Subst,
    premises: BTreeMap<String, Premises>,
    erased: BTreeSet<String>,
    facts: Vec<(T, T)>,
    proofs: Vec<(T, T)>,
    receiver: Option<Value>,
    static_position: bool,
    task_protocol: Option<[T; 2]>,
    trusted: bool,
    file: usize,
}
impl Env {
    fn at(decl: &Decl) -> Self {
        Self {
            scope: decl.scope.clone(),
            file: decl.file,
            trusted: decl.trusted,
            ..Self::default()
        }
    }
    fn logic(&self) -> Self {
        Self {
            static_position: true,
            ..self.clone()
        }
    }
    fn check_scope(&self) -> &str {
        self.owner.as_deref().unwrap_or(&self.scope)
    }
    fn other_bounds(&self, key: &str) -> &[(String, T)] {
        self.premises.get(key).map_or(&[], |p| &p.bounds)
    }
    fn all_bounds(&self, start: &T) -> Vec<T> {
        let mut out = vec![];
        let mut seen = BTreeSet::new();
        let mut todo = vec![start.clone()];
        while let Some(ty) = todo.pop() {
            if !seen.insert(ty.clone()) {
                continue;
            }
            if let Local(key) = &*ty {
                for (_, bound) in self.other_bounds(key).iter().rev() {
                    todo.push(bound.clone());
                }
                if let Some(bound) = self.bounds.get(key) {
                    todo.push(bound.clone());
                }
            } else {
                out.push(ty);
            }
        }
        out
    }
    fn upper<'a>(&'a self, t: &'a T) -> &'a T {
        let mut ty = t;
        for _ in 0..self.bounds.len() {
            let Local(key) = &**ty else { break };
            let Some(bound) = self.bounds.get(key) else {
                break;
            };
            ty = bound;
        }
        ty
    }
    fn pattern_view<'a>(&'a self, t: &'a T) -> &'a T {
        if self.receiver.as_ref().is_some_and(|r| r.ty == *t) {
            self.upper(t)
        } else {
            t
        }
    }
    fn insert(&mut self, n: &str, p: &Slot) {
        if n == "_" {
            return;
        }
        self.pending.remove(n);
        if p.upper {
            self.bounds.insert(p.key.clone(), p.ty.clone());
        }
        if p.erased {
            self.erased.insert(p.key.clone());
        }
        let ty = if p.upper {
            self.premises
                .get(&p.key)
                .and_then(|extra| extra.universe.clone())
                .unwrap_or_else(|| T::universe(0))
        } else {
            p.ty.clone()
        };
        if ty.is("builtin.Unit") {
            self.facts.push((p.term(), Unit.into()));
        }
        if !n.contains('#') {
            let order = Rc::make_mut(&mut self.local_order);
            order.retain(|name| name != n);
            order.push(n.to_owned());
        }
        if let Some(old) = Rc::make_mut(&mut self.locals).insert(n.into(), Value::new(p.term(), ty))
            && let Local(k) = &*old.term
        {
            self.shadowed.insert(k.clone(), old);
        }
    }
}

// A bounded slot carries one conversion. Independent upper bounds need
// their own witnesses: distinct views can project different stored fields.
#[derive(Clone, Default)]
struct Premises {
    universe: Option<T>,
    bounds: Vec<(String, T)>,
}

#[derive(Clone)]
struct Header {
    env: Env,
    generics: Vec<Slot>,
    params: Vec<Slot>,
    purity: Purity,
    result: Option<T>,
}
impl Header {
    fn receiver_slot(&self) -> Slot {
        let receiver = self.env.receiver.as_ref().unwrap();
        Slot::new(receiver.term.head().unwrap(), receiver.ty.clone())
    }

    fn with_receiver(&self, ty: T) -> T {
        Pi(vec![self.receiver_slot()], Purity::default(), ty).into()
    }

    fn ty(&self, callable: bool) -> Option<T> {
        let result = self.result.clone()?;
        let ty = if callable {
            T::from(Pi(self.params.clone(), self.purity.clone(), result))
        } else {
            result
        };
        Some(ty.abstract_over(&self.generics))
    }
}

#[derive(Default)]
struct Checker {
    world: World,
    module: String,
    frames: BTreeMap<String, Env>,
    captures: BTreeMap<String, Vec<Slot>>,
    fixed_captures: BTreeSet<String>,
    let_bindings: BTreeSet<String>,
    report: Report,
    selections: Option<BTreeMap<SelectionSite, MemberSelection>>,
    fact_heads: Option<std::cell::RefCell<normalize::FactHeads>>,
    headers: BTreeMap<String, Header>,
    defaults: BTreeMap<String, Pat>,
    bases: BTreeMap<String, Vec<T>>,
    projections: BTreeMap<String, (String, T)>,
    layout_bounds: Option<Vec<(Env, T, T, Span)>>,
    rebuilding: BTreeSet<String>,
    constructing: Vec<T>,
    processing: BTreeSet<String>,
    declaring: BTreeSet<String>,
    resolving: BTreeSet<String>,
    measures: BTreeMap<String, Vec<T>>,
    #[cfg(test)]
    rejected_loops: termination::RejectedLoops,
    necessary: BTreeMap<String, Purity>,
    summaries: BTreeMap<String, Purity>,
    erased_reads: BTreeSet<T>,
    erased_indices: BTreeMap<String, (usize, Span)>,
    case_bounds: BTreeMap<String, Vec<(String, T, T)>>,
    partial_lambdas: BTreeSet<T>,
    inferred: BTreeMap<String, (Vec<Slot>, Purity)>,
    recheck: bool,
    sites: Vec<inferability::Site>,
    unused_evidence: BTreeMap<String, Problem>,
    kan: kan::Obligations,
    input_kinds: Subst,
    level_solutions: Subst,
    fresh: usize,
    // Conversion locals never become source keys or escape a comparison.
    comparison_locals: std::cell::Cell<usize>,
}
impl Checker {
    // Headers and bodies are elaborated lazily, possibly while checking a caller
    // in a different module. Restore the caller before doing any conversion.
    fn in_scope<A>(&mut self, scope: &str, check: impl FnOnce(&mut Self) -> A) -> A {
        let module = self.world.module(scope);
        if self.module == module {
            return check(self);
        }
        let previous = std::mem::replace(&mut self.module, module.to_owned());
        let result = check(self);
        self.module = previous;
        result
    }

    fn key(&mut self, n: &str) -> String {
        if n == "_" {
            return "_".into();
        }
        self.fresh += 1;
        format!("{}#{n}", self.fresh)
    }
    fn problem(&self, x: &Expr, expected: &T, actual: &T) -> Problem {
        let mut err = error(
            x.span,
            "type_mismatch",
            format!("expected {expected}, found {actual}"),
        );
        if let Some(help) = type_mismatch_help(expected, actual) {
            err = err.with_help(help);
        }
        err
    }
}

fn type_mismatch_help(expected: &T, actual: &T) -> Option<String> {
    let (want, got) = (expected.head()?, actual.head()?);
    match (want, got) {
        ("builtin.Nat", "builtin.Int") => Some(
            "convert `Int` to `Nat` with `Int.to_nat(x)` (returns `Option[Nat]`), or construct a `Nat` with `Nat.Zero {}` / `Nat.Succ { previous: ... }`".into(),
        ),
        ("builtin.Int", "builtin.Nat") => Some("convert `Nat` to `Int` with `Int.of_nat(n)`".into()),
        ("builtin.Int", "builtin.Scalar") => {
            Some("convert `Scalar` to `Int` with `Scalar.to_int(c)`".into())
        }
        ("builtin.Scalar", "builtin.Int") => {
            Some("convert `Int` to `Scalar` with `Scalar.try_from_int(n)` (returns `Option[Scalar]`)".into())
        }
        ("builtin.Rat", "builtin.Int") => {
            Some("convert `Int` to `Rat` with `Rat.of_int(n)`".into())
        }
        ("builtin.Int", "builtin.Rat") => {
            Some("convert `Rat` to `Int` with `Rat.floor`, `Rat.ceil`, or `Rat.trunc`".into())
        }
        ("builtin.List", "builtin.List") => {
            let ([a], [b]) = (expected.args(), actual.args()) else {
                return None;
            };
            match (a.head()?, b.head()?) {
                ("builtin.Int", "builtin.Scalar") => Some(
                    "`Str.scalars` returns `List[Scalar]`; convert elements with `Scalar.to_int`".into(),
                ),
                ("builtin.Scalar", "builtin.Int") => Some(
                    "convert list elements to `Scalar` with `Scalar.try_from_int` (returns `Option[Scalar]`)"
                        .into(),
                ),
                _ => None,
            }
        }
        ("builtin.Int", other) if numeric::Width::from_type_name(other).is_some() => {
            Some(format!("convert `{other}` to `Int` with `{other}.to_int(x)`"))
        }
        (other, "builtin.Int") if numeric::Width::from_type_name(other).is_some() => {
            let suffix = other
                .strip_prefix("numeric.")
                .unwrap_or(other)
                .to_ascii_lowercase();
            Some(format!(
                "use a typed literal (e.g. `0{suffix}`) or convert with `{other}.try_from_int`, `{other}.from_int_sat`, or `{other}.from_int_wrap`"
            ))
        }
        _ => None,
    }
}
pub fn check(modules: &[ast::Module]) -> Result<Report> {
    check_world(World::collect(modules)?)
}
pub fn check_package(names: &[String], modules: &[ast::Module]) -> Result<Report> {
    check_world(package(names, modules)?)
}

/// Check the same input as [`check_package`], also retaining member selections
/// in source order. Only the final, successful checking pass is exposed.
/// A selection precedes its implicit interpretation at the same span.
pub fn check_package_with_selections(
    names: &[String],
    modules: &[ast::Module],
) -> Result<(Report, Vec<MemberSelection>)> {
    let mut checker = elaborate_with(package(names, modules)?, None, true)?;
    let mut selections: Vec<_> = checker.selections.take().unwrap().into_values().collect();
    for selection in &mut selections {
        for view in &mut selection.path {
            *view = checker.resolve_levels(view);
        }
        selection.self_type = checker.resolve_levels(&selection.self_type);
        selection.ty = checker.resolve_levels(&selection.ty);
    }
    Ok((checker.report, selections))
}

impl CheckSession {
    // A failed edit or an intermediate recursive purity pass must not
    // displace the last complete check.
    fn commit<A>(&mut self, check: impl FnOnce(&mut Self) -> Result<A>) -> Result<A> {
        let mut next = self.clone();
        let out = check(&mut next)?;
        *self = next;
        Ok(out)
    }
    /// Check a new complete set of modules, reusing termination work when possible.
    pub fn check_package(&mut self, names: &[String], modules: &[ast::Module]) -> Result<Report> {
        let world = package(names, modules)?;
        self.commit(|next| Ok(elaborate_with(world, Some(next), false)?.report))
    }
}
fn package(names: &[String], modules: &[ast::Module]) -> Result<World> {
    if names.len() != modules.len() {
        return Err(error(
            Span::new(0, 0),
            "module_names",
            "each file needs a module identity",
        ));
    }
    World::package(modules, names)
}
fn check_world(world: World) -> Result<Report> {
    Ok(elaborate(world)?.report)
}
fn elaborate(world: World) -> Result<Checker> {
    elaborate_with(world, None, false)
}
fn elaborate_with(
    world: World,
    mut session: Option<&mut CheckSession>,
    record_selections: bool,
) -> Result<Checker> {
    let mut checker = Checker {
        world: world.clone(),
        ..Checker::default()
    };
    // A newly inferred recursive contract invalidates earlier uses,
    // including uses in types, callbacks, constants and implicit arguments.
    for _ in 0..=checker.world.defs.len() {
        checker.selections = record_selections.then(BTreeMap::new);
        let report = checker.finish(session.as_deref_mut())?;
        if !checker.recheck {
            let mut report = report;
            if world.files.contains("#root") {
                report.signatures = report
                    .signatures
                    .into_iter()
                    .map(|(k, v)| (core::unqualify(&k).to_owned(), v))
                    .collect();
            }
            checker.report = report;
            return Ok(checker);
        }
        checker = Checker {
            world: world.clone(),
            inferred: checker.inferred,
            ..Checker::default()
        };
    }
    Err(error(
        Span { start: 0, end: 0 },
        "recursive_purity",
        "could not stabilize inferred recursive arrows",
    ))
}
