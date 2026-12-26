//! The intrinsic boundary is keyed by resolved declaration identity. No
//! user spelling can install a primitive or obtain ambient host resources.
use super::*;
use num_bigint::{BigInt, Sign};
use spore_rt::float::{self, Float, FloatValue};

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
    let mut list = value.clone();
    let mut bytes = vec![];
    loop {
        if let Data::Bytes(buf, start) = &*list {
            bytes.extend_from_slice(&buf[*start..]);
            return Ok(bytes);
        }
        if list.tag() != Some("builtin.List.Item") {
            break;
        }
        let n = integer(&list.field("value").ok_or("missing byte")?)?;
        bytes.push(u8::try_from(n).map_err(|_| "not a byte")?);
        list = list.field("rest").ok_or("missing tail")?;
    }
    if list.tag() != Some("builtin.List.Empty") {
        return Err("invalid byte list".into());
    }
    Ok(bytes)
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
    fn reference(&self) -> Result<usize> {
        match &**self {
            Data::Reference(i) => Ok(*i),
            _ => Err("invalid reference".into()),
        }
    }
}

impl FloatValue for Value {
    fn float(&self) -> Result<Float> {
        match &**self {
            Data::Float(x) => Ok(*x),
            _ => Err("not a float".into()),
        }
    }
    fn int_input(&self) -> Result<BigInt> {
        integer(self)
    }
    fn from_float(x: Float) -> Self {
        Data::Float(x).into()
    }
    fn from_word(bits: u64) -> Self {
        atom(Integer(bits.into()))
    }
    fn from_bool(x: bool) -> Self {
        atom(Bool(x))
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
            _ => match float::primitive(name) {
                Some(op) => op(&args)?,
                None => return Ok(Control::Request(name.into(), args)),
            },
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

#[test]
fn reflected_float_indices_reconstruct_the_original_unsigned_encoding() {
    for (name, bits) in [
        ("builtin.F32.from_bits", 0x8000_0000u64),
        ("builtin.F64.from_bits", 0xfff0_0000_0000_0042),
    ] {
        let from_bits = float::primitive::<Value>(name).unwrap();
        let value = from_bits(&[atom(Integer(bits.into()))]).unwrap();
        let expected = T::global(name).call(vec![Integer(bits.into()).into()]);
        assert_eq!(value.reflect(), Some(expected));
    }
    let bits = float::primitive::<Value>("builtin.F32.bits").unwrap();
    assert!(bits(&[atom(Bool(false))]).is_err());
}
