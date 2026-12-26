//! The intrinsic boundary is keyed by resolved declaration identity. No
//! user spelling can install a primitive or obtain ambient host resources.
use super::*;
use num_bigint::{BigInt, Sign};

fn atom(t: impl Into<T>) -> Value {
    Data::Atom(t.into()).into()
}
pub(super) fn integer(value: &Value) -> Result<BigInt> {
    match &**value {
        Data::Atom(t) if let Integer(n) = &**t => Ok(n.clone()),
        Data::Record(ty, _) if ty.is("builtin.Refined") => {
            integer(&value.field("value").ok_or("missing refinement input")?)
        }
        _ => Err("not an integer".into()),
    }
}
fn nat(value: &Value) -> Result<&BigInt> {
    if let Data::Natural(n) = &**value {
        Ok(n)
    } else {
        Err("not a natural number".into())
    }
}
pub(super) fn text(value: &Value) -> Result<&str> {
    if let Data::Atom(t) = &**value
        && let Text(s) = &**t
    {
        Ok(s)
    } else {
        Err("not a string".into())
    }
}
#[cfg(unix)]
pub(super) fn raw_path(path: &Value) -> Result<Vec<u8>> {
    raw_bytes(&path.field("bytes").ok_or("not a path")?)
}

pub(super) fn raw_bytes(value: &Value) -> Result<Vec<u8>> {
    value
        .collect_bytes(usize::MAX)?
        .ok_or_else(|| "cannot allocate byte list".into())
}

impl ByteList for Value {
    fn compact(&self) -> Option<&[u8]> {
        match &**self {
            Data::Bytes(bytes, start) => Some(&bytes[*start..]),
            _ => None,
        }
    }

    fn uncons(&self) -> Result<Option<(u8, Self)>> {
        match self.tag() {
            Some("builtin.List.Empty") => Ok(None),
            Some("builtin.List.Item") => {
                let n = integer(&self.field("value").ok_or("missing byte")?)?;
                let byte = u8::try_from(n).map_err(|_| "not a byte")?;
                Ok(Some((byte, self.field("rest").ok_or("missing tail")?)))
            }
            _ => Err("not a byte list".into()),
        }
    }
}

#[cfg(unix)]
pub(super) fn path(bytes: &[u8]) -> Value {
    Value::record(
        T::named("os.Path"),
        vec![("bytes".into(), byte_list(bytes))],
    )
}
pub(super) fn byte(b: u8) -> Value {
    Value::record(
        T::builtin("Refined"),
        vec![("value".into(), atom(Integer(b.into())))],
    )
}
pub(super) fn byte_list(bytes: &[u8]) -> Value {
    Value::list(T::global("builtin.Byte"), bytes.iter().copied().map(byte))
}

impl Value {
    fn buffer(&self) -> Result<&ByteBuffer> {
        match &**self {
            Data::Buffer(b) => Ok(b),
            _ => Err("not a byte buffer".into()),
        }
    }

    fn buffer_result(value: Option<Self>, ty: T) -> Self {
        let tag = if value.is_some() {
            "builtin.Either.Right"
        } else {
            "builtin.Either.Left"
        };
        Self::record(
            Nominal(tag.into(), vec![T::builtin("Unit"), ty]).into(),
            vec![("value".into(), value.unwrap_or_else(Self::unit))],
        )
    }

    fn reference(&self) -> Result<usize> {
        match &**self {
            Data::Reference(i) => Ok(*i),
            _ => Err("invalid reference".into()),
        }
    }
}

impl Machine<'_> {
    pub(super) fn native(
        &mut self,
        name: &str,
        params: &[Value],
        args: Vec<Value>,
    ) -> Result<Control> {
        let call = |f: &Value, xs: Vec<Value>| Apply(f.clone(), xs, Convention::default());
        let recur = |xs: Vec<Value>| {
            Apply(
                Data::Native(name.into(), params.to_vec()).into(),
                xs,
                Convention::default(),
            )
        };
        #[cfg(unix)]
        if let Some(op) = name.strip_prefix("#file.") {
            return Ok(Return(file_read::request(op, &args)?));
        }
        let out = match (name, args.as_slice()) {
            ("builtin.Ref.new", [v]) => {
                let slot = self.heap.len();
                self.heap.push(v.clone());
                Data::Reference(slot).into()
            }
            ("builtin.Ref.get", [r]) => self.heap[r.reference()?].clone(),
            ("builtin.Ref.set", [r, v]) => {
                self.heap[r.reference()?] = v.clone();
                Value::unit()
            }
            ("builtin.ByteBuffer.new", [n]) => {
                let value = ByteBuffer::new(&integer(n)?).map(|b| Data::Buffer(b).into());
                Value::buffer_result(value, T::builtin("ByteBuffer"))
            }
            ("builtin.ByteBuffer.length", [b]) => atom(Integer(b.buffer()?.length().into())),
            ("builtin.ByteBuffer.write", [b, offset, bytes]) => {
                atom(Bool(b.buffer()?.write(&integer(offset)?, bytes)?))
            }
            ("builtin.ByteBuffer.write_u32_le", [b, offset, word]) => atom(Bool(
                b.buffer()?.write_u32_le(&integer(offset)?, &integer(word)?),
            )),
            ("builtin.ByteBuffer.snapshot", [b, offset, n]) => {
                let value = b
                    .buffer()?
                    .snapshot(&integer(offset)?, &integer(n)?)
                    .map(|bytes| Data::Bytes(bytes, 0).into());
                Value::buffer_result(
                    value,
                    Nominal("builtin.List".into(), vec![T::global("builtin.Byte")]).into(),
                )
            }
            ("task.run", [driver, root]) => return self.run_task(driver.clone(), root.clone()),
            ("builtin.Int.negate", [v]) => atom(Integer(-integer(v)?)),
            ("builtin.Int.is_nonzero", [v]) => atom(Bool(integer(v)?.sign() != Sign::NoSign)),
            ("builtin.Str.same", [a, b]) => atom(Bool(text(a)? == text(b)?)),
            ("builtin.Int.of_nat", [n]) => atom(Integer(nat(n)?.clone())),
            ("builtin.Int.neg_succ", [n]) => atom(Integer(-nat(n)? - 1)),
            ("builtin.Int.induct", [_, yes, no, n]) => {
                let x = integer(n)?;
                let (step, k) = if x.sign() == Sign::Minus {
                    (no, -x - 1)
                } else {
                    (yes, x)
                };
                return Ok(call(step, vec![Data::Natural(k).into()]));
            }
            (_, [a, b]) if name.starts_with("builtin.Int.") => atom(
                sporec_typeck::arithmetic(name, &integer(a)?, &integer(b)?)
                    .ok_or("primitive outside its input domain")?,
            ),
            ("builtin.Id.induct" | "builtin.Path.induct", [_, v, _]) => v.clone(),
            ("builtin.Path.transport", [_, _, v]) => v.clone(),
            ("builtin.Nat.induct", [m, z, step, v]) => {
                let n = nat(v)?;
                if n.sign() == Sign::NoSign {
                    z.clone()
                } else {
                    let child: Value = Data::Natural(n - 1).into();
                    self.stack.push(Frame::Fold {
                        step: step.clone(),
                        prefix: vec![child.clone()],
                    });
                    return Ok(recur(vec![m.clone(), z.clone(), step.clone(), child]));
                }
            }
            ("builtin.List.induct", [m, z, step, v]) => {
                if v.tag() == Some("builtin.List.Empty") {
                    z.clone()
                } else {
                    let tail = v.field("rest").ok_or("invalid list")?;
                    let head = v.field("value").ok_or("missing list element")?;
                    self.stack.push(Frame::Fold {
                        step: step.clone(),
                        prefix: vec![head, tail.clone()],
                    });
                    return Ok(recur(vec![m.clone(), z.clone(), step.clone(), tail]));
                }
            }
            ("builtin.WellFoundedTree.induct", [m, step, v]) => {
                let children = v.field("children").ok_or("invalid tree")?;
                let hypothesis = Data::Induction {
                    motive: m.clone(),
                    step: step.clone(),
                    children: children.clone(),
                }
                .into();
                return Ok(call(
                    step,
                    vec![
                        v.field("label").ok_or("missing label")?,
                        children,
                        hypothesis,
                    ],
                ));
            }
            (_, [a, b]) if name.starts_with("builtin.Nat.") => {
                let x = nat(a)?;
                let y = nat(b)?;
                let result = sporec_typeck::nat_arithmetic(name, x, y)
                    .ok_or_else(|| format!("unknown natural operation '{name}'"))?;
                if let Natural(n) = &*result {
                    Data::Natural(n.clone()).into()
                } else {
                    atom(result)
                }
            }
            ("builtin.Path.transport_refl" | "builtin.Path.induct_refl", [_, v]) => {
                Data::Line(v.clone(), v.clone()).into()
            }
            ("builtin.Id.refl", [_]) => Value::unit(),
            ("builtin.Str.scalars", [s]) => Value::list(
                T::builtin("Int"),
                text(s)?.chars().map(|c| atom(Integer(u32::from(c).into()))),
            ),
            _ => return Ok(Control::Request(name.into(), args)),
        };
        Ok(Return(out))
    }
}

#[test]
fn host_byte_lists_reflect_the_builtin_byte_type() {
    for bytes in [&[][..], &[0, 255]] {
        let list = byte_list(bytes);
        assert_eq!(raw_bytes(&list).unwrap(), bytes);
        let term = list.reflect().unwrap();
        let Record(tag, _) = &*term else {
            panic!("expected a list constructor, got {term}");
        };
        assert_eq!(tag.args(), [T::global("builtin.Byte")]);
    }
}
