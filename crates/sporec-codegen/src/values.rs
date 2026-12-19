use super::*;
use num_bigint::BigInt;
use sporec_typeck::core::is_index;
use std::ops::Deref;

pub(super) type Bindings = BTreeMap<String, Value>;

#[derive(Clone)]
pub(super) struct Value(Rc<Data>);
impl Deref for Value {
    type Target = Data;
    fn deref(&self) -> &Data {
        &self.0
    }
}
impl From<Data> for Value {
    fn from(data: Data) -> Self {
        Self(Rc::new(data))
    }
}

pub(super) enum Data {
    Atom(T),
    Natural(BigInt),
    Record(T, Vec<(String, Value)>),
    Closure(Vec<Slot>, T, Bindings),
    Mapper {
        recur: String,
        input: String,
        body: T,
        closed: Bindings,
    },
    Native(String, Vec<Value>),
    Line(Value, Value),
    Induction {
        motive: Value,
        step: Value,
        children: Value,
    },
    Reference(usize),
    Handle(platform::Handle),
    // A compact List[os.Byte] spine for arbitrarily long host buffers.
    Bytes(Rc<[u8]>, usize),
    // Keep the original index even when the request closes over functions.
    Ticket {
        id: BigInt,
        request: Value,
    },
}

impl Drop for Data {
    fn drop(&mut self) {
        // The VM folds lists without native recursion. Drop the unshared
        // suffix the same way, including scalar and encoded byte streams.
        fn detach(data: &mut Data) -> Option<Value> {
            let Data::Record(tag, fields) = data else {
                return None;
            };
            if !tag.is("builtin.List.Item") {
                return None;
            }
            let tail = fields.iter().position(|(name, _)| name == "rest")?;
            Some(fields.swap_remove(tail).1)
        }
        let mut rest = detach(self);
        while let Some(mut next) = rest {
            rest = Rc::get_mut(&mut next.0).and_then(detach);
        }
    }
}

impl Value {
    pub(super) fn unit() -> Self {
        Data::Atom(Unit.into()).into()
    }
    pub(super) fn record(tag: T, fields: Vec<(String, Value)>) -> Self {
        if tag.is("builtin.Nat.Zero") {
            return Data::Natural(0.into()).into();
        }
        if tag.is("builtin.Nat.Succ")
            && let Some((_, n)) = fields.first()
            && let Data::Natural(k) = &**n
        {
            return Data::Natural(k + 1).into();
        }
        Data::Record(tag, fields).into()
    }
    pub(super) fn required(&self, name: &str) -> Result<Value> {
        self.field(name)
            .ok_or_else(|| format!("missing {name} in {:?}", self.tag()))
    }

    pub(super) fn items(&self) -> Result<Vec<Value>> {
        let mut items = vec![];
        let mut current = self.clone();
        while current.tag() == Some("builtin.List.Item") {
            items.push(current.required("value")?);
            current = current.required("rest")?;
        }
        if current.tag() != Some("builtin.List.Empty") {
            return Err("expected a list".into());
        }
        Ok(items)
    }

    pub(super) fn list(ty: T, values: impl DoubleEndedIterator<Item = Value>) -> Value {
        let tag = |n| Nominal(format!("builtin.List.{n}"), vec![ty.clone()]).into();
        values
            .rev()
            .fold(Self::record(tag("Empty"), vec![]), |rest, v| {
                Self::record(
                    tag("Item"),
                    vec![("value".into(), v), ("rest".into(), rest)],
                )
            })
    }

    pub(super) fn slot(&self, i: usize) -> Option<&Slot> {
        match &**self {
            Data::Closure(slots, ..) => slots.get(i),
            _ => None,
        }
    }
    // Level specialization rewrites delayed code, never the values already
    // stored at a reference's allocation site.
    pub(super) fn at_levels(&self, levels: &Subst) -> Self {
        let value = |x: &Value| x.at_levels(levels);
        let captured = |env: &Bindings| env.iter().map(|(k, v)| (k.clone(), value(v))).collect();
        let data = match &**self {
            Data::Atom(t) => Data::Atom(t.sub(levels)),
            Data::Natural(_)
            | Data::Reference(_)
            | Data::Handle(_)
            | Data::Bytes(..)
            | Data::Ticket { .. } => return self.clone(),
            Data::Record(tag, fields) => Data::Record(
                tag.sub(levels),
                fields.iter().map(|(k, v)| (k.clone(), value(v))).collect(),
            ),
            Data::Closure(ps, body, env) => Data::Closure(
                ps.iter()
                    .map(|p| Slot {
                        ty: p.ty.sub(levels),
                        ..p.clone()
                    })
                    .collect(),
                body.sub(levels),
                captured(env),
            ),
            Data::Mapper {
                recur,
                input,
                body,
                closed,
            } => Data::Mapper {
                recur: recur.clone(),
                input: input.clone(),
                body: body.sub(levels),
                closed: captured(closed),
            },
            Data::Native(n, args) => Data::Native(n.clone(), args.iter().map(value).collect()),
            Data::Line(a, b) => Data::Line(value(a), value(b)),
            Data::Induction {
                motive,
                step,
                children,
            } => Data::Induction {
                motive: value(motive),
                step: value(step),
                children: value(children),
            },
        };
        Self(Rc::new(data))
    }
    pub(super) fn reflect(&self) -> Option<T> {
        match &**self {
            Data::Atom(t) => Some(t.clone()),
            Data::Natural(n) => Some(Natural(n.clone()).into()),
            Data::Closure(ps, b, closed) => {
                let t = b.lambda(ps);
                Some(t.sub(&indices(&t, closed)))
            }
            Data::Native(n, args) => Some(
                T::global(n).instantiate(args.iter().map(Value::reflect).collect::<Option<_>>()?),
            ),
            Data::Record(ty, fields) => {
                let fields = fields
                    .iter()
                    .filter(|(k, _)| !is_index(k))
                    .map(|(k, v)| Some((k.clone(), v.reflect()?)))
                    .collect::<Option<_>>()?;
                Some(Record(ty.clone(), fields).into())
            }
            _ => None,
        }
    }
    pub(super) fn tag(&self) -> Option<&str> {
        match &**self {
            Data::Record(ty, _) => ty.head(),
            Data::Ticket { .. } => Some("task.Ticket"),
            Data::Bytes(bytes, i) => Some(if *i == bytes.len() {
                "builtin.List.Empty"
            } else {
                "builtin.List.Item"
            }),
            Data::Natural(k) => Some(if k == &BigInt::from(0) {
                "builtin.Nat.Zero"
            } else {
                "builtin.Nat.Succ"
            }),
            _ => None,
        }
    }
    pub(super) fn field(&self, n: &str) -> Option<Self> {
        match &**self {
            Data::Ticket { request, .. } if n == "request" => Some(request.clone()),
            Data::Bytes(bytes, i) if n == "value" => bytes.get(*i).copied().map(native::byte),
            Data::Bytes(bytes, i) if n == "rest" && *i < bytes.len() => {
                Some(Data::Bytes(bytes.clone(), i + 1).into())
            }
            Data::Ticket { id, .. } if n == "id" => {
                Some(Data::Atom(Integer(id.clone()).into()).into())
            }
            Data::Record(_, fs) => fs.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()),
            Data::Natural(k) if n == "previous" && k > &BigInt::from(0) => {
                Some(Data::Natural(k - 1).into())
            }
            _ => None,
        }
    }
    pub(super) fn matches(
        &self,
        pat: &Pat,
        locals: &mut Bindings,
        image: &Image,
        layout: &Layout,
    ) -> bool {
        match pat {
            Pat::Never => false,
            Pat::Any => true,
            Pat::Bind(n) => {
                locals.insert(n.clone(), self.clone());
                true
            }
            Pat::Integer(k) => matches!(&**self,Data::Atom(t) if matches!(&**t,Integer(v) if v==k)),
            Pat::Bool(b) => matches!(&**self,Data::Atom(t) if matches!(&**t,Bool(v) if v==b)),
            Pat::Record(name, fields) => {
                let Some(tag) = self.tag() else { return false };
                if tag != name && !image.parents.get(tag).is_some_and(|ps| ps.contains(name)) {
                    return false;
                }
                fields.iter().all(|(k, p)| match self.field(k) {
                    Some(v) => v.matches(p, locals, image, layout),
                    // This field was not retained. The checked pattern
                    // may discard it or bind it solely in the logical term.
                    None => match p {
                        Pat::Any => true,
                        Pat::Bind(n) => !layout.variables.contains(n),
                        _ => false,
                    },
                })
            }
        }
    }
}

fn indices(t: &T, locals: &Bindings) -> Subst {
    locals
        .iter()
        .filter_map(|(k, v)| {
            if !t.contains(k) {
                return None;
            }
            Some((k.clone(), v.reflect()?))
        })
        .collect()
}
impl Context {
    fn substitution(&self) -> Subst {
        self.locals
            .iter()
            .filter_map(|(k, v)| match &**v {
                Data::Atom(x) => Some((k.clone(), x.clone())),
                _ => None,
            })
            .collect()
    }
    pub(super) fn resolve(&self, t: &T) -> T {
        t.sub(&self.substitution())
    }
}
impl Machine<'_> {
    pub(super) fn invoke(
        &mut self,
        f: Value,
        args: Vec<Value>,
        mode: Convention,
    ) -> Result<Control> {
        match &*f {
            Data::Closure(ps, body, closed) => {
                let mut env = Context {
                    locals: closed.clone(),
                };
                let mut args = args.into_iter();
                for p in ps {
                    if !mode.sends(self.layout, p) {
                        continue;
                    }
                    let value = args.next().ok_or("missing runtime argument")?;
                    if p.key != "_" {
                        env.locals.insert(p.key.clone(), value);
                    }
                }
                if args.next().is_some() {
                    return Err("unexpected runtime argument".into());
                }
                Ok(Eval(body.clone(), env))
            }
            Data::Mapper {
                recur,
                input,
                body,
                closed,
            } => {
                let [arg] = args.as_slice() else {
                    return Err("a structural map takes one value".into());
                };
                let mut locals = closed.clone();
                locals.insert(input.clone(), arg.clone());
                locals.insert(recur.clone(), f.clone());
                Ok(Eval(body.clone(), Context { locals }))
            }
            Data::Line(a, b) => {
                let [coord] = args.as_slice() else {
                    return Err("a path takes one coordinate".into());
                };
                match &**coord {
                    Data::Atom(r) if r.is("0") => Ok(Return(a.clone())),
                    Data::Atom(r) if r.is("1") => Ok(Return(b.clone())),
                    _ => Err("invalid path coordinate".into()),
                }
            }
            Data::Native(q, _) if mode.implicit => Ok(Return(Data::Native(q.clone(), args).into())),
            Data::Native(q, params) => self.native(q, params, args),
            Data::Induction {
                motive,
                step,
                children,
            } => {
                let inductor = Data::Native("builtin.W.inductor".into(), vec![]).into();
                self.stack.push(Frame::Subtree {
                    inductor,
                    motive: motive.clone(),
                    step: step.clone(),
                });
                Ok(Apply(children.clone(), args, Convention::default()))
            }
            _ => Err(format!(
                "runtime value {} cannot be called",
                f.display(self.image, None)?
            )),
        }
    }
}
