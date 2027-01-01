//! Elaboration removes notation, overload sets and implicit arguments. The
//! evaluator consumes this checked tree, never a reparse of the caller's file.
use num_bigint::{BigInt, BigUint};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Deref,
    rc::{Rc, Weak},
};

pub use super::purity::Purity;
pub type Arm = (ArmHead, T);
pub type Alternatives = Vec<Arm>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ArmHead {
    pub pattern: Pat,
    pub guards: Vec<(Pat, T)>,
}

pub(super) fn plain_arm(pattern: Pat, body: T) -> Arm {
    (
        ArmHead {
            pattern,
            guards: vec![],
        },
        body,
    )
}

pub type Subst = BTreeMap<String, T>;

// Local facts stay fixed during one conversion. Only remember inputs
// that this substitution left in place. A weak key prevents address
// reuse without keeping the term or any of its children alive.
type Fixed = BTreeMap<*const Form, Weak<Form>>;

pub(super) struct LocalSubst {
    terms: Subst,
    fixed: std::cell::RefCell<Fixed>,
}

impl LocalSubst {
    pub fn new(terms: Subst) -> Self {
        Self {
            terms,
            fixed: std::cell::RefCell::default(),
        }
    }

    pub fn terms(&self) -> &Subst {
        &self.terms
    }

    pub fn apply(&self, term: &T) -> T {
        term.sub_in::<true>(&self.terms, &mut self.fixed.borrow_mut())
    }
}

/// A fixed type constructor with two invariant indices. The reserved token
/// cannot name a user declaration or provide a record constructor.
pub(super) const SUBTYPE: &str = "<:";

/// A universe level is the maximum of a constant and successor offsets on
/// variables. Keep level variables separate from object-language locals.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Height(pub BigUint, pub BTreeMap<String, BigUint>);
impl Height {
    pub fn variable(n: &str) -> Self {
        Self(
            BigUint::ZERO,
            BTreeMap::from([(n.to_owned(), BigUint::ZERO)]),
        )
    }
    pub fn join(mut self, other: Self) -> Self {
        self.0 = self.0.max(other.0);
        for (key, x) in other.1 {
            let n = self.1.entry(key).or_default();
            if *n < x {
                *n = x;
            }
        }
        self
    }
    pub fn shift(mut self, n: &BigUint) -> Self {
        self.0 += n;
        for x in self.1.values_mut() {
            *x += n;
        }
        self
    }
    pub fn small(&self) -> bool {
        self.0 == BigUint::ZERO && self.1.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slot {
    pub key: String,
    pub ty: T,
    pub erased: bool,
    pub upper: bool,
}
impl Slot {
    pub fn new(key: impl Into<String>, ty: T) -> Self {
        Self {
            key: key.into(),
            ty,
            erased: false,
            upper: false,
        }
    }
    pub fn unnamed(ty: T) -> Self {
        Self::new("_", ty)
    }
    pub fn term(&self) -> T {
        T::local(&self.key)
    }
    pub(super) fn same_mode(&self, other: &Slot) -> bool {
        self.erased == other.erased && self.upper == other.upper
    }
    /// A dependent domain sees only earlier binders, not the one it introduces.
    pub(super) fn align_to(&self, other: &Slot, names: &mut Subst) -> T {
        let ty = self.ty.sub(names);
        if self.key != "_" {
            names.insert(self.key.clone(), other.term());
        }
        ty
    }
    pub(super) fn coercion_key(&self) -> String {
        format!("{}#coerce", self.key)
    }
    pub(super) fn coercion_slot(&self) -> Self {
        let ty = Pi(
            vec![Slot::unnamed(self.term())],
            Purity::default(),
            self.ty.clone(),
        );
        Self::new(self.coercion_key(), ty.into())
    }
}

pub(super) fn dimension_slots(ps: &[Slot]) -> bool {
    !ps.is_empty() && ps.iter().all(|p| p.ty.is("#dimension"))
}

/// A read of a nominal field retains its declaring type through substitution.
/// Runtime dispatch needs the declaration, but it does not change the identity
/// of a projection in the logical term (including synthesized projections).
#[derive(Clone, Debug)]
pub struct Projection {
    pub name: String,
    pub owner: Option<Rc<str>>,
}

impl From<&str> for Projection {
    fn from(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            owner: None,
        }
    }
}

impl PartialEq for Projection {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for Projection {}
impl PartialOrd for Projection {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Projection {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name.cmp(&other.name)
    }
}

/// Only a lexical binder introduces a local. Names are freshened before
/// substitution so that reusing a source spelling cannot capture an index.
#[derive(Clone, Debug, Eq)]
pub struct T(pub Rc<Form>);

// A constructor spine can be much deeper than the syntax that produced
// it. Keep the structural semantics of Form and grow the stack on descent.
// In particular, removing a cloned key from a set needs no traversal.
impl PartialEq for T {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || super::descend(|| **self == **other)
    }
}
impl PartialOrd for T {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for T {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if Rc::ptr_eq(&self.0, &other.0) {
            std::cmp::Ordering::Equal
        } else {
            super::descend(|| self.0.cmp(&other.0))
        }
    }
}

impl Deref for T {
    type Target = Form;
    fn deref(&self) -> &Form {
        &self.0
    }
}
impl From<Form> for T {
    fn from(x: Form) -> T {
        T(Rc::new(x))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    Universe(Height),
    Nominal(String, Vec<T>),
    Local(String),
    /// Instantiation of the named declaration's universe parameters.
    /// Term arguments and lexical captures use Instantiate separately.
    Global(String, Vec<T>),
    Integer(BigInt),
    Rational(super::numeric::Rational),
    Scalar(char),
    MachineInt(super::numeric::MachineInt),
    Float(super::numeric::FloatBits),
    Text(String),
    Bool(bool),
    Unit,
    /// A closed Nat spine. Never expand a binary integer to a unary tree.
    Natural(BigInt),
    Pi(Vec<Slot>, Purity, T),
    Forall(Vec<Slot>, T),
    Sigma(Vec<Slot>),
    Predicate(Vec<(Pat, T)>),
    /// A successful condition has no data beyond Unit, but proving it
    /// may have used multiple assumptions. Keep those premises in core.
    Witness(Vec<T>),
    /// Residual pattern regions each carry a checked empty elimination.
    Impossible(Vec<T>),
    Lambda(Vec<Slot>, T),
    /// Pure erased inputs need no evaluation. Effectful ones still run once.
    Argument {
        value: T,
        execute: bool,
        erased: bool,
    },
    Instantiate(T, Vec<T>),
    Call(T, Vec<T>),
    Record(T, Vec<(String, T)>),
    Select(T, Projection),
    Match(T, Alternatives),
    /// Structural map generated for a sum. Only children obtained by
    /// matching the supplied node may invoke the recursive variable.
    Rebuild {
        recur: String,
        input: String,
        body: T,
        value: T,
    },
    Let(String, T, T),
    Rec(Vec<(String, T)>, T),
    Block(T),
    /// A local level-polymorphic binding was evaluated at its let site.
    /// Only its type indices and delayed code are specialized at each use.
    AtLevels(T, Subst),
    Cube(Vec<String>, T, Vec<(Face, T)>),
    /// Full structural application retains its original type for boundary
    /// computation, including after ordinary and dimension substitutions.
    At(T, Vec<String>, T),
    /// Unification variables cannot appear in executable entries.
    Meta(String),
    /// Conversion and signature readback use the owner view followed by
    /// member levels or the complete receiver type, never fresh solver keys.
    /// Execution uses the substituted body.
    Specialized(String, Vec<T>, T),
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Face {
    Zero,
    One,
    End(String, bool),
    And(Box<Face>, Box<Face>),
    Or(Box<Face>, Box<Face>),
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pat {
    Never,
    Any,
    Bind(String),
    Integer(BigInt),
    MachineInt(super::numeric::MachineInt),
    Bool(bool),
    Record(String, Vec<(String, Pat)>),
}
#[derive(Clone, Debug)]
pub struct Definition {
    pub body: T,
    pub ty: T,
    pub levels: Vec<String>,
}
impl Definition {
    pub fn at_levels(&self, values: &[T]) -> T {
        if values.is_empty() {
            return self.body.clone();
        }
        let sub = self
            .levels
            .iter()
            .cloned()
            .zip(values.iter().cloned())
            .collect();
        self.body.sub(&sub)
    }
}
/// The declaration site is kept even if no executable code uses the name.
/// For the private host, Ordinary denotes a legacy, implicit external.
#[derive(Clone, Debug)]
pub struct TrustSite {
    pub file: usize,
    pub span: sporec_parser::Span,
    pub source: sporec_parser::Source,
    pub ty: T,
}

#[derive(Clone, Debug, Default)]
pub struct Image {
    pub trust: BTreeMap<String, TrustSite>,
    pub definitions: BTreeMap<String, Definition>,
    pub parents: BTreeMap<String, Vec<String>>,
    pub methods: BTreeMap<(String, String), String>,
    pub types: BTreeMap<String, Vec<Slot>>,
    /// Static output information. An interpreter may recover the types of
    /// nested values from the entry signature, even after erasing parameters.
    pub field_types: BTreeMap<String, BTreeMap<String, T>>,
    /// Proof-only fields may mention assumptions absent from the runtime layout.
    pub erased_field_types: BTreeMap<String, Vec<T>>,
    pub case_families: BTreeMap<String, String>,
    /// Existential payloads of each concrete constructor, expressed in
    /// its own telescope. They are never source-visible record fields.
    pub case_indices: BTreeMap<String, Vec<(String, T)>>,
    pub assumptions: BTreeSet<String>,
    pub functions: BTreeSet<String>,
}

pub(super) fn index_name(owner: &str, i: usize) -> String {
    format!("#index:{owner}:{i}")
}
pub fn is_index(name: &str) -> bool {
    name.starts_with("#index:")
}

impl Image {
    pub fn case_arguments(&self, tag: &T) -> Vec<(String, T)> {
        let Some(q) = tag.head() else { return vec![] };
        let Some(entries) = self.case_indices.get(q) else {
            return vec![];
        };
        let sub = bind(&self.types[q], tag.args());
        entries
            .iter()
            .map(|(k, x)| (k.clone(), x.sub(&sub)))
            .collect()
    }

    pub fn specialize_body(&self, q: &str, args: &[T], body: &T) -> Option<T> {
        let Global(n, _) = &**body else {
            return Some(body.clone());
        };
        if n != q {
            return Some(body.clone());
        }
        let d = self.definitions.get(q)?;
        let (view, rest) = args.split_first()?;
        let owner = view.head()?;
        let slots = self.types.get(owner)?;
        // Bounded type parameters carry coercion witnesses and explicit
        // owner levels require the declaring header's level names.
        if slots.iter().any(|p| p.upper) || view.args().last().is_some_and(|t| t.is("#levels")) {
            return None;
        }
        let mut sub = bind(slots, view.args());
        let is_method = self.methods.values().any(|m| m == q);
        let term = if is_method {
            if let [complete] = rest {
                sub.insert(format!("{owner}#Self"), complete.clone());
            }
            d.body.clone()
        } else {
            d.at_levels(rest)
        };
        Some(term.sub(&sub))
    }
}

use Form::*;

impl Form {
    // References at this node only. Binder names are not occurrences.
    pub(super) fn local_names(&self) -> &[String] {
        match self {
            Local(n) | Meta(n) => std::slice::from_ref(n),
            At(_, coords, _) => coords,
            _ => &[],
        }
    }
}
impl Pat {
    fn for_each_binder(&self, f: &mut impl FnMut(&str)) {
        match self {
            Pat::Bind(n) => f(n),
            Pat::Record(_, fields) => {
                for (_, p) in fields {
                    p.for_each_binder(f);
                }
            }
            _ => {}
        }
    }
    pub(super) fn binders(&self, keys: &mut Vec<String>) {
        self.for_each_binder(&mut |n| keys.push(n.to_owned()));
    }
    fn shadow(&self, scope: &mut Cow<'_, Subst>) {
        self.for_each_binder(&mut |n| shadow_name(scope, n));
    }
}
impl T {
    pub fn named(name: &str) -> Self {
        Nominal(name.to_owned(), vec![]).into()
    }
    pub fn builtin(name: &str) -> Self {
        Self::named(&format!("builtin.{name}"))
    }
    pub fn local(name: &str) -> Self {
        Local(name.to_owned()).into()
    }
    pub fn global(name: &str) -> Self {
        Global(name.to_owned(), vec![]).into()
    }
    pub fn universe(n: u64) -> Self {
        Universe(Height(n.into(), BTreeMap::new())).into()
    }
    pub fn unknown(key: &str) -> Self {
        Meta(key.to_owned()).into()
    }
    pub(super) fn tuple_tests(&self, pattern: &Pat) -> Option<Vec<(Pat, T)>> {
        let (Pat::Record(tag, ps), Record(ty, fields)) = (pattern, &**self) else {
            return None;
        };
        if tag != "#tuple" || !ty.is("#tuple") {
            return None;
        }
        Some(
            ps.iter()
                .zip(fields)
                .map(|((_, p), (_, v))| (p.clone(), v.clone()))
                .collect(),
        )
    }
    pub(super) fn unblock(&self) -> &Self {
        let mut t = self;
        while let Block(inner) = &**t {
            t = inner;
        }
        t
    }
    pub fn is(&self, s: &str) -> bool {
        matches!(&**self,Nominal(n,_) if n==s)
    }
    pub fn head(&self) -> Option<&str> {
        match &**self {
            Nominal(n, _) | Local(n) | Global(n, _) => Some(n),
            _ => None,
        }
    }
    pub fn args(&self) -> &[T] {
        match &**self {
            Nominal(_, xs) => xs,
            _ => &[],
        }
    }
    pub fn function(&self) -> Option<(&[Slot], &Purity, &T)> {
        match &**self {
            Pi(xs, r, b) => Some((xs, r, b)),
            Forall(_, f) => f.function(),
            _ => None,
        }
    }
    pub(super) fn tuple_field_type(&self, fields: &[Slot], i: usize) -> Option<T> {
        let field = fields.get(i)?;
        let values = (0..i)
            .map(|j| self.select(&j.to_string()))
            .collect::<Vec<_>>();
        Some(field.ty.sub(&bind(fields, &values)))
    }
    pub(super) fn field(&self, owner: &str, name: &str) -> Self {
        Select(
            self.clone(),
            Projection {
                name: name.into(),
                owner: Some(owner.into()),
            },
        )
        .into()
    }
    pub fn select(&self, field: &str) -> Self {
        Select(self.clone(), field.into()).into()
    }
    pub fn call(&self, args: Vec<T>) -> Self {
        Call(self.clone(), args).into()
    }
    pub fn abstract_over(&self, vars: &[Slot]) -> Self {
        if vars.is_empty() {
            self.clone()
        } else {
            Forall(vars.to_vec(), self.clone()).into()
        }
    }
    pub fn lambda(&self, vars: &[Slot]) -> Self {
        Lambda(vars.to_vec(), self.clone()).into()
    }
    pub(super) fn implicit_lambda(&self, vars: &[Slot]) -> Self {
        let mut inputs = vars.to_vec();
        inputs.extend(vars.iter().filter(|p| p.upper).map(Slot::coercion_slot));
        self.lambda(&inputs)
    }
    pub fn argument(&self, execute: bool, erased: bool) -> Self {
        if !execute && !erased {
            return self.clone();
        }
        Argument {
            value: self.clone(),
            execute,
            erased,
        }
        .into()
    }
    pub fn instantiate(&self, args: Vec<T>) -> Self {
        if args.is_empty() {
            self.clone()
        } else {
            Instantiate(self.clone(), args).into()
        }
    }
    pub(super) fn at_levels(&self, levels: Subst) -> T {
        if levels.is_empty() {
            return self.clone();
        }
        if matches!(&**self, Local(..) | Meta(..)) {
            AtLevels(self.clone(), levels).into()
        } else {
            self.sub(&levels)
        }
    }

    // Both walks can follow the entire spine of a literal. Check for a
    // fresh stack segment in small batches within descend's 512 KiB
    // reserve, without a stack probe on every field of a shallow term.
    const STACK_CHECK_INTERVAL: u8 = 16;

    // Substitution inserts an argument at every occurrence of a binder.
    // Keep that DAG shared through subsequent substitutions. The original
    // term owns every key for the lifetime of this one traversal.
    pub fn sub(&self, subst: &Subst) -> Self {
        self.sub_in::<false>(subst, &mut Fixed::new())
    }

    fn sub_in<const KEEP: bool>(&self, subst: &Subst, fixed: &mut Fixed) -> Self {
        fn visit<const KEEP: bool>(
            t: &T,
            sub: &Subst,
            seen: &mut BTreeMap<*const Form, T>,
            fixed: &mut Fixed,
            left: u8,
        ) -> T {
            if left == 0 {
                return super::descend(|| {
                    visit::<KEEP>(t, sub, seen, fixed, T::STACK_CHECK_INTERVAL)
                });
            }
            let shared = Rc::strong_count(&t.0) > 1;
            let key = Rc::as_ptr(&t.0);
            if KEEP && fixed.contains_key(&key) {
                return t.clone();
            }
            if shared && let Some(result) = seen.get(&key) {
                return result.clone();
            }
            let result = t.sub_step(sub, &mut |child, inner| {
                // Under binders substitution can only lose entries. A
                // shadowed name starts a separate substitution environment.
                if inner.len() == sub.len() {
                    visit::<KEEP>(child, inner, seen, fixed, left - 1)
                } else {
                    super::descend(|| child.sub(inner))
                }
            });
            if KEEP && Rc::ptr_eq(&t.0, &result.0) {
                fixed.insert(key, Rc::downgrade(&t.0));
            } else if shared {
                seen.insert(key, result.clone());
            }
            result
        }
        if subst.is_empty() {
            return self.clone();
        }
        visit::<KEEP>(
            self,
            subst,
            &mut BTreeMap::new(),
            fixed,
            Self::STACK_CHECK_INTERVAL,
        )
    }

    fn sub_step(&self, subst: &Subst, go: &mut impl FnMut(&T, &Subst) -> T) -> Self {
        match &**self {
            Local(n) | Meta(n) => subst.get(n).cloned().unwrap_or_else(|| self.clone()),
            Nominal(n, xs) if n == "#purity" => {
                xs.iter().map(|v| go(v, subst)).collect::<Purity>().term()
            }
            Universe(h) if !h.1.is_empty() => {
                let mut result = Height(h.0.clone(), BTreeMap::new());
                for (n, offset) in &h.1 {
                    let atom = match subst.get(n).map(|t| &**t) {
                        Some(Universe(v)) => v.clone(),
                        _ => Height::variable(n),
                    };
                    result = result.join(atom.shift(offset));
                }
                Universe(result).into()
            }
            AtLevels(x, levels) => go(x, subst).at_levels(
                levels
                    .iter()
                    .map(|(k, v)| (k.clone(), go(v, subst)))
                    .collect(),
            ),
            Predicate(cs) => Predicate(sub_tests(cs, &mut Cow::Borrowed(subst), go)).into(),
            // β-reduction of an eliminator reinserts its step inside
            // itself. The inner copy binds the same keys again.
            Lambda(ps, body) | Forall(ps, body) => {
                let mut inner = Cow::Borrowed(subst);
                let ps = telescope(ps, &mut inner, go);
                let body = go(body, &inner);
                if matches!(&**self, Lambda(..)) {
                    Lambda(ps, body)
                } else {
                    Forall(ps, body)
                }
                .into()
            }
            Sigma(ps) => Sigma(telescope(ps, &mut Cow::Borrowed(subst), go)).into(),
            Let(key, x, r) => {
                let mut inner = Cow::Borrowed(subst);
                shadow_name(&mut inner, key);
                Let(key.clone(), go(x, subst), go(r, &inner)).into()
            }
            Rec(bindings, r) => {
                let mut inner = Cow::Borrowed(subst);
                for (key, _) in bindings {
                    shadow_name(&mut inner, key);
                }
                let bindings = bindings
                    .iter()
                    .map(|(k, x)| (k.clone(), go(x, &inner)))
                    .collect();
                Rec(bindings, go(r, &inner)).into()
            }
            Rebuild {
                input,
                recur,
                value,
                body,
            } => {
                let mut inner = Cow::Borrowed(subst);
                shadow_name(&mut inner, input);
                shadow_name(&mut inner, recur);
                Rebuild {
                    input: input.clone(),
                    recur: recur.clone(),
                    value: go(value, subst),
                    body: go(body, &inner),
                }
                .into()
            }
            Match(x, arms) => Match(go(x, subst), sub_branches(arms, subst, go)).into(),
            Cube(names, b, faces) => {
                let mut inner = Cow::Borrowed(subst);
                for k in names {
                    shadow_name(&mut inner, k);
                }
                Cube(
                    names.clone(),
                    go(b, &inner),
                    faces
                        .iter()
                        .map(|(p, x)| (p.clone(), go(x, &inner)))
                        .collect(),
                )
                .into()
            }
            At(t, is, extent) => At(
                go(t, subst),
                is.iter()
                    .map(|i| subst.get(i).and_then(T::head).unwrap_or(i).to_owned())
                    .collect(),
                go(extent, subst),
            )
            .into(),
            Pi(xs, e, r) => {
                let mut inner = Cow::Borrowed(subst);
                let xs = telescope(xs, &mut inner, go);
                Pi(xs, e.sub(&inner), go(r, &inner)).into()
            }
            _ => {
                // For these forms substitution only maps the children.
                // Pointer identity also preserves non-logical metadata,
                // such as the declaring type of a projection.
                let mut changed = false;
                let result = self.map(&mut |t| {
                    let child = go(t, subst);
                    changed |= !Rc::ptr_eq(&t.0, &child.0);
                    child
                });
                if changed { result } else { self.clone() }
            }
        }
    }
    pub fn map(&self, f: &mut impl FnMut(&T) -> T) -> T {
        let mut slots = |ps: &[Slot]| map_slots(ps, |p| f(&p.ty));
        match &**self {
            Nominal(n, ts) => Nominal(n.clone(), ts.iter().map(f).collect()),
            Global(n, levels) => Global(n.clone(), levels.iter().map(f).collect()),
            Pi(ps, e, b) => Pi(slots(ps), e.iter().map(&mut *f).collect(), f(b)),
            Forall(ps, b) => Forall(slots(ps), f(b)),
            Sigma(ps) => Sigma(slots(ps)),
            Lambda(ps, b) => Lambda(slots(ps), f(b)),
            Argument {
                value,
                execute,
                erased,
            } => Argument {
                value: f(value),
                execute: *execute,
                erased: *erased,
            },
            Instantiate(t, xs) => Instantiate(f(t), xs.iter().map(f).collect()),
            Call(t, xs) => Call(f(t), xs.iter().map(f).collect()),
            Record(t, fs) => Record(f(t), fs.iter().map(|(n, x)| (n.clone(), f(x))).collect()),
            Select(t, n) => Select(f(t), n.clone()),
            Rebuild {
                recur,
                input,
                body,
                value,
            } => Rebuild {
                recur: recur.clone(),
                input: input.clone(),
                body: f(body),
                value: f(value),
            },
            Match(t, arms) => Match(
                f(t),
                arms.iter()
                    .map(|(head, body)| {
                        (
                            ArmHead {
                                pattern: head.pattern.clone(),
                                guards: head
                                    .guards
                                    .iter()
                                    .map(|(p, x)| (p.clone(), f(x)))
                                    .collect(),
                            },
                            f(body),
                        )
                    })
                    .collect(),
            ),
            Let(n, x, y) => Let(n.clone(), f(x), f(y)),
            Rec(bs, y) => Rec(bs.iter().map(|(n, x)| (n.clone(), f(x))).collect(), f(y)),
            Block(t) => Block(f(t)),
            Specialized(q, args, body) => {
                Specialized(q.clone(), args.iter().map(&mut *f).collect(), f(body))
            }
            AtLevels(t, levels) => AtLevels(
                f(t),
                levels.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
            ),
            Predicate(cs) => Predicate(cs.iter().map(|(p, x)| (p.clone(), f(x))).collect()),
            Witness(ps) => Witness(ps.iter().map(f).collect()),
            Impossible(ps) => Impossible(ps.iter().map(f).collect()),
            Cube(ns, b, bs) => Cube(
                ns.clone(),
                f(b),
                bs.iter().map(|(p, x)| (p.clone(), f(x))).collect(),
            ),
            At(t, is, extent) => At(f(t), is.clone(), f(extent)),
            _ => return self.clone(),
        }
        .into()
    }
    /// Search in the same order as `map` without rebuilding the visited terms.
    pub fn any(&self, pred: &impl Fn(&Form) -> bool) -> bool {
        self.search(Self::STACK_CHECK_INTERVAL, &mut |node| pred(node))
    }
    pub(super) fn for_each(&self, mut f: impl FnMut(&Form)) {
        self.search(Self::STACK_CHECK_INTERVAL, &mut |node| {
            f(node);
            false
        });
    }
    fn search(&self, left: u8, pred: &mut impl FnMut(&Form) -> bool) -> bool {
        if left == 0 {
            return super::descend(|| self.search(Self::STACK_CHECK_INTERVAL, pred));
        }
        pred(self) || self.any_child(|t| t.search(left - 1, pred))
    }
    /// Visit only the immediate children, in the same order as `map`.
    pub(super) fn for_each_child(&self, mut f: impl FnMut(&T)) {
        self.any_child(|child| {
            f(child);
            false
        });
    }
    pub(super) fn any_child(&self, mut visit: impl FnMut(&T) -> bool) -> bool {
        let mut slots = |ps: &[Slot]| ps.iter().any(|p| visit(&p.ty));
        match &**self {
            Nominal(_, ts) | Global(_, ts) | Witness(ts) | Impossible(ts) => ts.iter().any(visit),
            Pi(ps, effects, body) => slots(ps) || effects.iter().any(&mut visit) || visit(body),
            Forall(ps, body) | Lambda(ps, body) => slots(ps) || visit(body),
            Sigma(ps) => slots(ps),
            Argument { value: t, .. } | Select(t, _) | Block(t) => visit(t),
            Instantiate(t, args) | Call(t, args) => visit(t) || args.iter().any(visit),
            Record(t, fields) => visit(t) || fields.iter().any(|(_, x)| visit(x)),
            Rebuild {
                body: x, value: y, ..
            }
            | Let(_, x, y)
            | At(x, _, y) => visit(x) || visit(y),
            Rec(bs, y) => bs.iter().any(|(_, x)| visit(x)) || visit(y),
            Match(t, arms) => {
                visit(t)
                    || arms.iter().any(|(head, body)| {
                        head.guards.iter().any(|(_, x)| visit(x)) || visit(body)
                    })
            }
            Specialized(_, args, body) => args.iter().any(&mut visit) || visit(body),
            AtLevels(t, levels) => visit(t) || levels.values().any(visit),
            Predicate(tests) => tests.iter().any(|(_, x)| visit(x)),
            Cube(_, ty, faces) => visit(ty) || faces.iter().any(|(_, x)| visit(x)),
            Universe(_) | Local(_) | Integer(_) | Rational(_) | Scalar(_) | MachineInt(_)
            | Float(_) | Text(_) | Bool(_) | Unit | Natural(_) | Meta(_) => false,
        }
    }
    pub(super) fn free(&self, key: &str) -> bool {
        // Use the same binding scopes as substitution, in particular
        // those introduced inside a multi-condition evidence type.
        self.contains(key)
            && self
                .sub(&Subst::from([(key.into(), T::local("#free"))]))
                .contains("#free")
    }
    pub fn contains(&self, key: &str) -> bool {
        self.any(&|v| v.local_names().iter().any(|n| n == key))
    }
}
// Most binders do not occur in the substitution, especially when applying
// universe solutions. Copy the map only on the first actual shadowing.
fn shadow_name(scope: &mut Cow<'_, Subst>, key: &str) {
    if scope.contains_key(key) {
        scope.to_mut().remove(key);
    }
}
pub(super) fn map_slots(xs: &[Slot], mut ty: impl FnMut(&Slot) -> T) -> Vec<Slot> {
    xs.iter()
        .map(|x| Slot {
            ty: ty(x),
            ..x.clone()
        })
        .collect()
}

fn telescope(
    xs: &[Slot],
    scope: &mut Cow<'_, Subst>,
    go: &mut impl FnMut(&T, &Subst) -> T,
) -> Vec<Slot> {
    map_slots(xs, |x| {
        let ty = go(&x.ty, scope);
        shadow_name(scope, &x.key);
        ty
    })
}

fn sub_tests(
    tests: &[(Pat, T)],
    subst: &mut Cow<'_, Subst>,
    go: &mut impl FnMut(&T, &Subst) -> T,
) -> Vec<(Pat, T)> {
    tests
        .iter()
        .map(|(pat, x)| {
            let value = go(x, subst);
            pat.shadow(subst);
            (pat.clone(), value)
        })
        .collect()
}

fn sub_branches(arms: &[Arm], subst: &Subst, go: &mut impl FnMut(&T, &Subst) -> T) -> Alternatives {
    arms.iter()
        .map(|(head, body)| {
            let mut inner = Cow::Borrowed(subst);
            head.pattern.shadow(&mut inner);
            let guards = sub_tests(&head.guards, &mut inner, go);
            (
                ArmHead {
                    pattern: head.pattern.clone(),
                    guards,
                },
                go(body, &inner),
            )
        })
        .collect()
}
pub fn sub_slots(xs: &[Slot], subst: &Subst) -> Vec<Slot> {
    map_slots(xs, |x| x.ty.sub(subst))
}
fn bind_with<V>(xs: &[Slot], values: &[V], term: impl Fn(&V) -> T) -> Subst {
    xs.iter()
        .zip(values)
        .filter(|(p, _)| p.key != "_")
        .map(|(p, v)| (p.key.clone(), term(v)))
        .collect()
}
pub fn bind(xs: &[Slot], values: &[T]) -> Subst {
    bind_with(xs, values, T::clone)
}
pub(super) fn renaming(xs: &[Slot], ys: &[Slot]) -> Subst {
    bind_with(xs, ys, Slot::term)
}
pub fn name(key: &str) -> &str {
    key.rsplit_once('#').map_or(key, |(_, n)| n)
}
pub(super) fn unqualify(n: &str) -> &str {
    n.strip_prefix("#root.").unwrap_or(n)
}
pub fn show(n: &str) -> Cow<'_, str> {
    let base = n.strip_prefix("builtin.").unwrap_or_else(|| unqualify(n));
    if base.contains(".#instance:") {
        Cow::Owned(base.replace(".#instance:", "."))
    } else {
        Cow::Borrowed(base)
    }
}

fn display_list<T: fmt::Display>(
    f: &mut fmt::Formatter<'_>,
    items: impl IntoIterator<Item = T>,
) -> fmt::Result {
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?
        }
        write!(f, "{item}")?;
    }
    Ok(())
}
impl fmt::Display for Pat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pat::Never => f.write_str("<never>"),
            Pat::Any => f.write_str("_"),
            Pat::Bind(key) => write!(f, "let {}", name(key)),
            Pat::Integer(n) => n.fmt(f),
            Pat::MachineInt(n) => n.fmt(f),
            Pat::Bool(true) => f.write_str("Bool.True {}"),
            Pat::Bool(false) => f.write_str("Bool.False {}"),
            Pat::Record(tag, fields) if tag == "#tuple" => {
                f.write_str("(")?;
                display_list(f, fields.iter().map(|(_, p)| p))?;
                f.write_str(")")
            }
            Pat::Record(tag, fields) => {
                write!(f, "{} {{ ", show(tag))?;
                for (key, p) in fields {
                    write!(f, "{key}: {p}, ")?;
                }
                f.write_str("... }")
            }
        }
    }
}

impl fmt::Display for Face {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Face::Zero => f.write_str("0"),
            Face::One => f.write_str("1"),
            Face::End(n, b) => write!(f, "{} = {}", name(n), u8::from(*b)),
            Face::And(p, q) => write!(f, "({p} & {q})"),
            Face::Or(p, q) => write!(f, "({p} | {q})"),
        }
    }
}
impl fmt::Display for T {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &**self {
            Universe(h) => {
                f.write_str("Type@<")?;
                if h.1.is_empty() || h.1.values().all(|n| *n < h.0) {
                    write!(f, "{}", h.0)?;
                    if !h.1.is_empty() {
                        f.write_str(" \\/ ")?
                    }
                }
                for (i, (x, n)) in h.1.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" \\/ ")?
                    }
                    f.write_str(name(x))?;
                    if *n != BigUint::ZERO {
                        write!(f, " + {n}")?
                    }
                }
                f.write_str(">")
            }
            Nominal(n, ts) if n == SUBTYPE && ts.len() == 2 => {
                let operand = |t: &T| match &**t {
                    Pi(..) | Forall(..) => format!("({t})"),
                    _ => t.to_string(),
                };
                write!(f, "({} <: {})", operand(&ts[0]), operand(&ts[1]))
            }
            Nominal(n, ts) if n == "#purity" => {
                for (i, t) in ts.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" \\/ ")?;
                    }
                    t.fmt(f)?;
                }
                Ok(())
            }
            Nominal(n, ts)
                if matches!(n.as_str(), "builtin.Id" | "builtin.Path") && ts.len() == 3 =>
            {
                write!(
                    f,
                    "({} {} {})",
                    ts[1],
                    if n.ends_with(".Id") { "~=" } else { "~~" },
                    ts[2]
                )
            }
            Nominal(n, ts) => {
                f.write_str(&show(n))?;
                let ts = if let Some((h, rest)) = ts.split_last()
                    && h.is("#levels")
                {
                    if rest.is_empty() {
                        f.write_str("@<")?;
                        for (i, t) in h.args().iter().enumerate() {
                            if i != 0 {
                                f.write_str(", ")?;
                            }
                            let repr = t.to_string();
                            f.write_str(
                                repr.strip_prefix("Type@<")
                                    .and_then(|s| s.strip_suffix('>'))
                                    .unwrap_or(&repr),
                            )?;
                        }
                        f.write_str(">")?;
                    }
                    rest
                } else {
                    ts.as_slice()
                };
                if !ts.is_empty() {
                    f.write_str("[")?;
                    display_list(f, ts)?;
                    f.write_str("]")?;
                }
                Ok(())
            }
            Local(n) => f.write_str(name(n)),
            Global(n, _) | Specialized(n, ..) => f.write_str(&show(n)),
            Meta(n) => write!(f, "?{}", name(n)),
            Integer(n) => write!(f, "{n}"),
            Rational(r) => r.fmt(f),
            Scalar(c) => write!(f, "Scalar({})", u32::from(*c)),
            MachineInt(m) => m.fmt(f),
            Float(x) => x.fmt(f),
            Natural(n) => write!(f, "Nat({n})"),
            Text(s) => write!(f, "{s:?}"),
            Bool(b) => write!(f, "{b}"),
            Unit => f.write_str("()"),
            Pi(xs, e, r) => {
                let parens = xs.len() != 1
                    || matches!(&*xs[0].ty, Pi(..) | Forall(..) | Sigma(..))
                    || xs[0].ty.is(SUBTYPE)
                    || xs[0].erased;
                if parens {
                    f.write_str("(")?
                }
                for (i, p) in xs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?
                    }
                    if p.erased {
                        f.write_str("erased ")?
                    }
                    // A bare (A <: B) before an arrow binds A with an upper bound.
                    if p.ty.is(SUBTYPE) {
                        f.write_str("_: ")?;
                    }
                    write!(f, "{}", p.ty)?
                }
                if parens {
                    f.write_str(")")?
                }
                if e.is_pure() {
                    f.write_str(" -> ")?
                } else if e.is_runtime() {
                    f.write_str(" ~> ")?
                } else {
                    write!(f, " -[{}]-> ", e.term())?
                }
                if matches!(&**r, Pi(..) | Forall(..)) {
                    write!(f, "({r})")
                } else {
                    write!(f, "{r}")
                }
            }
            Forall(ps, b) => {
                f.write_str("[")?;
                display_list(
                    f,
                    ps.iter().map(|p| {
                        if p.upper {
                            format!("{} <: {}", name(&p.key), p.ty)
                        } else {
                            format!("{}: {}", name(&p.key), p.ty)
                        }
                    }),
                )?;
                write!(f, "] -> {b}")
            }
            Sigma(ps) => {
                f.write_str("(")?;
                display_list(f, ps.iter().map(|p| format!(": {}", p.ty)))?;
                f.write_str(")")
            }
            Call(t, xs) => {
                write!(f, "{t}(")?;
                display_list(f, xs)?;
                f.write_str(")")
            }
            Argument { value, .. } => write!(f, "{value}"),
            Instantiate(t, xs) => {
                write!(f, "{t}[")?;
                display_list(f, xs)?;
                f.write_str("]")
            }
            Record(t, _) => write!(f, "{t} {{ … }}"),
            Select(t, n) => write!(f, "{t}.{}", n.name),
            Witness(_) => f.write_str("()"),
            Impossible(_) => f.write_str("match … {}"),
            Predicate(cs) => {
                f.write_str("when (")?;
                for (i, (pattern, subject)) in cs.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    if !matches!(pattern, Pat::Bool(true)) {
                        write!(f, "{pattern} = ")?;
                    }
                    subject.fmt(f)?;
                }
                f.write_str(")")
            }
            Lambda(ps, b) => {
                if dimension_slots(ps) {
                    f.write_str("@")?
                }
                f.write_str("(")?;
                display_list(f, ps.iter().map(|p| name(&p.key)))?;
                write!(f, ") => {b}")
            }
            At(t, is, _) => write!(
                f,
                "{t}@({})",
                is.iter().map(|n| name(n)).collect::<Vec<_>>().join(", ")
            ),
            Cube(is, t, faces) => {
                write!(
                    f,
                    "@({}) -> {t}",
                    is.iter().map(|n| name(n)).collect::<Vec<_>>().join(", ")
                )?;
                if !faces.is_empty() {
                    f.write_str(" @[")?;
                    display_list(f, faces.iter().map(|(face, b)| format!("{face} => {b}")))?;
                    f.write_str("]")?;
                }
                Ok(())
            }
            Rebuild { value, .. } => write!(f, "map({value})"),
            Match(x, _) => write!(f, "match {x} {{ … }}"),
            AtLevels(x, _) => write!(f, "{x}"),
            Block(t) => write!(f, "{{ {t} }}"),
            Let(k, x, y) => write!(f, "let {} = {x}; {y}", name(k)),
            Rec(bs, y) => {
                f.write_str("rec { ")?;
                for (k, x) in bs {
                    write!(f, "let {} = {x}; ", name(k))?;
                }
                write!(f, "{y} }}")
            }
        }
    }
}

impl Image {
    // A case inherits the family telescope and may introduce further
    // existential indices. Only replace the prefix visible through the view.
    pub fn constructor_arguments(&self, tag: &T, hint: Option<&T>) -> Vec<T> {
        let mut args = tag.args().to_vec();
        if let Some(q) = tag.head()
            && let Some(expected) = hint
            && (expected.is(q) || self.case_families.get(q).is_some_and(|p| expected.is(p)))
        {
            for (arg, actual) in args.iter_mut().zip(expected.args()) {
                if !actual.is("#levels") && !arg.is("#levels") {
                    *arg = actual.clone();
                }
            }
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_visits_effects_and_guards_in_order_and_stops_at_a_match() {
        let head = ArmHead {
            pattern: Pat::Any,
            guards: vec![(Pat::Bool(true), T::local("guard"))],
        };
        let body = Match(T::local("subject"), vec![(head, T::local("result"))]);
        let term: T = Pi(
            vec![Slot::unnamed(T::local("input"))],
            [T::local("effect")].into_iter().collect(),
            body.into(),
        )
        .into();
        let visited = std::cell::RefCell::new(Vec::new());
        assert!(term.any(&|node| {
            let Local(name) = node else { return false };
            visited.borrow_mut().push(name.clone());
            name == "guard"
        }));
        assert_eq!(
            visited.into_inner(),
            ["input", "effect", "subject", "guard"]
        );
        assert!(term.contains("result"));
        assert!(!term.contains("absent"));
    }

    #[test]
    fn guard_bindings_shadow_only_the_following_tests() {
        let x = T::local("x");
        let value = T::builtin("Int");
        let subst = Subst::from([("x".into(), value.clone())]);
        let mut scope = Cow::Borrowed(&subst);
        Pat::Bind("other".into()).shadow(&mut scope);
        assert!(matches!(scope, Cow::Borrowed(_)));

        let tests = [(Pat::Bind("x".into()), x.clone()), (Pat::Any, x.clone())];
        let result = sub_tests(&tests, &mut scope, &mut T::sub);
        assert_eq!(result[0].1, value);
        assert_eq!(result[1].1, x);
        assert_eq!(x.sub(&subst), value);
    }

    #[test]
    fn substituted_match_keeps_the_fallback_separate() {
        let proof = |expected| {
            let source = format!(
                "fn pick(x: Bool, y: Int) -> Int {{ match x {{ _ when x => y, _ => 42 }} }}
                 static yes: pick(true, 7) ~= 7 = refl(7);
                 static no: pick(false, 7) ~= {expected} = refl({expected});"
            );
            crate::check(&[sporec_parser::parse(&source).unwrap()])
        };
        proof(42).unwrap();
        assert_eq!(proof(7).unwrap_err().code, "type_mismatch");
    }

    #[test]
    fn fixed_subtrees_are_local_to_one_substitution() {
        let x = T::local("x");
        let y = T::local("y");
        let integer = T::builtin("Int");
        let wrap = |t: T| T::from(Nominal("Box".into(), vec![t]));
        let locals = LocalSubst::new(Subst::from([
            ("x".into(), y.clone()),
            ("y".into(), integer.clone()),
        ]));

        // A single substitution is simultaneous, even on a cache hit.
        let before = wrap(x.clone());
        let once = locals.apply(&before);
        assert_eq!(once, wrap(y.clone()));
        assert_eq!(locals.apply(&before), once);
        let twice = locals.apply(&once);
        assert_eq!(twice, wrap(integer));
        assert!(Rc::ptr_eq(&twice.0, &locals.apply(&twice).0));

        // Visiting the same node under a binder cannot classify it for
        // the outer environment. Separate conversions can bind it afresh.
        let bound = T::from(Let("x".into(), y, before.clone()));
        let Let(_, _, body) = &*locals.apply(&bound) else {
            panic!()
        };
        assert_eq!(body, &before);
        assert_eq!(locals.apply(&before), once);
        let other = LocalSubst::new(Subst::from([("x".into(), T::builtin("Bool"))]));
        assert_eq!(other.apply(&before), wrap(T::builtin("Bool")));

        assert!(Rc::weak_count(&twice.0) > 0);
        let retained = Rc::downgrade(&twice.0);
        drop(twice);
        assert!(retained.upgrade().is_none());
    }

    #[test]
    fn shared_substitution_respects_rebound_names() {
        let item: T = Nominal("Box".into(), vec![T::local("x"), T::local("y")]).into();
        // One path crosses a stack check, the other goes straight to
        // the same node. Only shadowing a key should split the memo.
        let mut nested = item.clone();
        for _ in 0..T::STACK_CHECK_INTERVAL {
            nested = Block(nested).into();
        }
        let pair: T = Nominal("Pair".into(), vec![item, nested]).into();
        let term: T = Let("x".into(), pair.clone(), pair).into();
        let sub = Subst::from([
            ("x".into(), T::builtin("Int")),
            ("y".into(), T::builtin("Bool")),
        ]);
        let result = term.sub(&sub);
        let Let(_, outer, inner) = &*result else {
            panic!()
        };
        for side in [outer, inner] {
            assert!(Rc::ptr_eq(&side.args()[0].0, &side.args()[1].unblock().0));
        }
        assert_eq!(
            outer.args()[0].args(),
            [T::builtin("Int"), T::builtin("Bool")]
        );
        assert_eq!(inner.args()[0].args(), [T::local("x"), T::builtin("Bool")]);
    }
}
