use super::*;
use num_bigint::BigInt;
use sporec_typeck::core::is_index;
use std::ops::Deref;

pub(super) type Bindings = BTreeMap<String, Value>;

#[derive(Clone)]
pub(super) struct Value(pub(super) Rc<Data>);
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
    ArrayIndex {
        closure: Value,
        key: String,
        index: ListIndex,
    },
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
    Reference(std::cell::RefCell<Value>),
    Handle(sporec_exec::platform::Handle),
    // A compact List[Byte] spine for arbitrarily long host buffers.
    Bytes(Rc<Vec<u8>>, usize),
    Buffer(ByteBuffer),
    // Keep the original index even when the request closes over functions.
    Ticket {
        id: BigInt,
        request: Value,
    },
    RecSlot(u64, usize),
    SccNode {
        group: Rc<scc::SccGroup>,
        index: usize,
    },
}

impl Data {
    pub(super) fn detach(&mut self, pending: &mut Vec<Value>) {
        match self {
            Self::Record(_, fields) => {
                pending.extend(fields.drain(..).rev().map(|(_, v)| v));
            }
            Self::Reference(cell) => {
                pending.push(std::mem::replace(
                    cell.get_mut(),
                    Self::Atom(Unit.into()).into(),
                ));
            }
            Self::SccNode { group, .. } => {
                if let Some(grp) = Rc::get_mut(group) {
                    grp.drain_external(pending);
                }
            }
            _ => {}
        }
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        // User-defined trees can be as deep as lists. Drain only uniquely owned
        // records and mutable cells, visiting heads before tails so long lists
        // need constant space.
        let mut pending = Vec::new();
        self.detach(&mut pending);
        while let Some(mut child) = pending.pop() {
            if let Some(data) = Rc::get_mut(&mut child.0) {
                data.detach(&mut pending);
            }
        }
    }
}

// Host byte lists may have an ordinary prefix and a compact suffix.
// Only the prefix needs an index. Keep the suffix in its original storage.
pub(super) struct ListIndex {
    pub(super) items: Vec<Value>,
    pub(super) tail: Value,
}

impl ListIndex {
    fn new(mut tail: Value) -> Option<Self> {
        let mut items = Vec::new();
        while !matches!(&*tail, Data::Bytes(..)) {
            match tail.tag()? {
                "builtin.List.Empty" => break,
                "builtin.List.Item" => {
                    items.push(tail.field("value")?);
                    tail = tail.field("rest")?;
                }
                _ => return None,
            }
        }
        Some(Self { items, tail })
    }

    fn get(&self, index: BigInt) -> Option<Value> {
        let i = usize::try_from(index).ok()?;
        if let Some(item) = self.items.get(i) {
            return Some(item.clone());
        }
        let Data::Bytes(bytes, start) = &*self.tail else {
            return None;
        };
        bytes[*start..]
            .get(i - self.items.len())
            .copied()
            .map(native::byte)
    }
}

impl Value {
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

    // Keep the source closure for reflection and level specialization.
    // Uncalled closures may have no capture or an erased list spine.
    pub(super) fn indexed(self, key: String) -> Self {
        let Data::Closure(_, _, env) = &*self else {
            return self;
        };
        let Some(index) = env.get(&key).cloned().and_then(ListIndex::new) else {
            return self;
        };
        Data::ArrayIndex {
            closure: self,
            key,
            index,
        }
        .into()
    }

    pub(super) fn slot(&self, i: usize) -> Option<&Slot> {
        match &**self {
            Data::Closure(slots, ..) => slots.get(i),
            Data::ArrayIndex { closure, .. } => closure.slot(i),
            Data::SccNode { group, index } => match &group.members[*index] {
                scc::SccMember::Closure(slots, ..) => slots.get(i),
                scc::SccMember::ArrayIndex {
                    closure: scc::SccEdge::Internal(idx),
                    ..
                } => match &group.members[*idx] {
                    scc::SccMember::Closure(slots, ..) => slots.get(i),
                    _ => None,
                },
                scc::SccMember::ArrayIndex {
                    closure: scc::SccEdge::External(closure),
                    ..
                } => closure.slot(i),
                _ => None,
            },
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
            | Data::Buffer(_)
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
            Data::ArrayIndex { closure, key, .. } => return value(closure).indexed(key.clone()),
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
            Data::RecSlot(..) => return self.clone(),
            Data::SccNode { group, index } => Data::SccNode {
                group: scc::at_levels_group(group, levels, &mut BTreeMap::new()),
                index: *index,
            },
        };
        Self(Rc::new(data))
    }
    pub(super) fn reflect(&self) -> Option<T> {
        match &**self {
            Data::Atom(t) => Some(t.clone()),
            Data::ArrayIndex { closure, .. } => closure.reflect(),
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
            Data::SccNode { group, index } => match &group.members[*index] {
                scc::SccMember::Record(ty, _) => ty.head(),
                scc::SccMember::Ticket { .. } => Some("task.Ticket"),
                _ => None,
            },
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
            Data::SccNode { group, index } => match &group.members[*index] {
                scc::SccMember::Record(_, fs) => fs
                    .iter()
                    .find(|(k, _)| k == n)
                    .map(|(_, edge)| edge.to_value(group)),
                scc::SccMember::Ticket { request, .. } if n == "request" => {
                    Some(request.to_value(group))
                }
                scc::SccMember::Ticket { id, .. } if n == "id" => {
                    Some(Data::Atom(Integer(id.clone()).into()).into())
                }
                _ => None,
            },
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
            Pat::MachineInt(m) => {
                matches!(&**self, Data::Atom(t) if matches!(&**t, MachineInt(v) if v == m))
            }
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
            Data::ArrayIndex { closure, index, .. } => {
                if let [i, fallback] = args.as_slice()
                    && let Ok(i) = native::integer(i)
                {
                    Ok(Return(index.get(i).unwrap_or_else(|| fallback.clone())))
                } else {
                    Ok(Apply(closure.clone(), args, mode))
                }
            }
            Data::Closure(ps, body, closed) => {
                let mut locals = closed.clone();
                let mut args = args.into_iter();
                for p in ps {
                    if !mode.sends(self.layout, p) {
                        continue;
                    }
                    let value = args.next().ok_or("missing runtime argument")?;
                    if p.key != "_" {
                        locals.insert(p.key.clone(), value);
                    }
                }
                if args.next().is_some() {
                    return Err("unexpected runtime argument".into());
                }
                Ok(Eval(body.clone(), Context::new(locals)))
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
                Ok(Eval(body.clone(), Context::new(locals)))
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
                let inductor = Data::Native("builtin.WellFoundedTree.induct".into(), vec![]).into();
                self.stack.push(Frame::Subtree {
                    inductor,
                    motive: motive.clone(),
                    step: step.clone(),
                });
                Ok(Apply(children.clone(), args, Convention::default()))
            }
            Data::SccNode { group, index } => {
                let to_closed = |closed: &BTreeMap<String, scc::SccEdge>| -> Bindings {
                    closed
                        .iter()
                        .map(|(k, e)| (k.clone(), e.to_value(group)))
                        .collect()
                };
                match &group.members[*index] {
                    scc::SccMember::ArrayIndex {
                        closure,
                        items,
                        tail,
                        ..
                    } => {
                        let closure = closure.to_value(group);
                        if let [i, fallback] = args.as_slice()
                            && let Ok(i) = native::integer(i)
                        {
                            let list_index = ListIndex {
                                items: items.iter().map(|e| e.to_value(group)).collect(),
                                tail: tail.to_value(group),
                            };
                            Ok(Return(
                                list_index.get(i).unwrap_or_else(|| fallback.clone()),
                            ))
                        } else {
                            Ok(Apply(closure, args, mode))
                        }
                    }
                    scc::SccMember::Closure(ps, body, closed) => {
                        let mut locals = to_closed(closed);
                        let mut args = args.into_iter();
                        for p in ps {
                            if !mode.sends(self.layout, p) {
                                continue;
                            }
                            let value = args.next().ok_or("missing runtime argument")?;
                            if p.key != "_" {
                                locals.insert(p.key.clone(), value);
                            }
                        }
                        if args.next().is_some() {
                            return Err("unexpected runtime argument".into());
                        }
                        Ok(Eval(body.clone(), Context::new(locals)))
                    }
                    scc::SccMember::Mapper {
                        recur,
                        input,
                        body,
                        closed,
                    } => {
                        let [arg] = args.as_slice() else {
                            return Err("a structural map takes one value".into());
                        };
                        let mut locals = to_closed(closed);
                        locals.insert(input.clone(), arg.clone());
                        locals.insert(recur.clone(), f.clone());
                        Ok(Eval(body.clone(), Context::new(locals)))
                    }
                    scc::SccMember::Line(a, b) => {
                        let [coord] = args.as_slice() else {
                            return Err("a path takes one coordinate".into());
                        };
                        match &**coord {
                            Data::Atom(r) if r.is("0") => Ok(Return(a.to_value(group))),
                            Data::Atom(r) if r.is("1") => Ok(Return(b.to_value(group))),
                            _ => Err("invalid path coordinate".into()),
                        }
                    }
                    scc::SccMember::Induction {
                        motive,
                        step,
                        children,
                    } => {
                        let inductor =
                            Data::Native("builtin.WellFoundedTree.induct".into(), vec![]).into();
                        self.stack.push(Frame::Subtree {
                            inductor,
                            motive: motive.to_value(group),
                            step: step.to_value(group),
                        });
                        Ok(Apply(children.to_value(group), args, Convention::default()))
                    }
                    _ => Err(format!(
                        "runtime value {} cannot be called",
                        f.display(self.image, None)?
                    )),
                }
            }
            _ => Err(format!(
                "runtime value {} cannot be called",
                f.display(self.image, None)?
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_index_shares_the_compact_tail_and_reflects_the_source_closure() {
        let source = r#"
            fn getter(xs: List[Byte]) -> ((Int, Byte) -> Byte) {
                Array.from_list[Byte](xs).get_or
            }
            fn main(xs: List[Byte], i: Int, d: Byte) -> Byte { getter(xs)(i, d) }
        "#;
        let checked = sporec_typeck::check(&[sporec_parser::parse(source).unwrap()]).unwrap();
        let image = &checked.image;
        let layout = image.layout("#root.main", accelerated);
        let mut machine = Machine::new(image, &layout);
        let mut eval = |state| match machine.drive(state).unwrap() {
            Boundary::Returned(value) => value,
            Boundary::Request(..) => panic!("unexpected host request"),
        };
        let tail: Value = Data::Bytes(vec![31, 41, 255].into(), 1).into();
        let xs = Value::record(
            Nominal("builtin.List.Item".into(), vec![T::global("builtin.Byte")]).into(),
            vec![
                ("value".into(), native::byte(7)),
                ("rest".into(), tail.clone()),
            ],
        );
        let build = eval(Eval(T::global("#root.getter"), Context::default()));
        let getter = eval(Apply(build, vec![xs], Convention::default()));
        let Data::ArrayIndex { closure, index, .. } = &*getter else {
            panic!("array getter still traverses the source list")
        };
        assert!(Rc::ptr_eq(&index.tail.0, &tail.0));
        assert_eq!(index.items.len(), 1);
        assert_eq!(getter.reflect().unwrap(), closure.reflect().unwrap());
        for (i, want) in [7u8, 41, 255, 99].into_iter().enumerate() {
            let args = vec![
                Data::Atom(Integer(i.into()).into()).into(),
                native::byte(99),
            ];
            let value = eval(Apply(getter.clone(), args, Convention::default()));
            assert_eq!(
                native::machine_int(&value).unwrap(),
                sporec_typeck::numeric::MachineInt::U8(want)
            );
        }
    }
}
