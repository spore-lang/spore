//! The intrinsic boundary is keyed by resolved declaration identity. No
//! user spelling can install a primitive or obtain ambient host resources.
use super::*;
use num_bigint::{BigInt, Sign};
use spore_rt::{float, machine_int as rt_mi, rational as rt_rat};
use sporec_typeck::numeric::{FloatBits as CkFloat, MachineInt as CkMi, Rational as CkRat};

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

fn rational(value: &Value) -> Result<rt_rat::Rational> {
    match &**value {
        Data::Atom(t) if let Rational(r) = &**t => {
            Ok(rt_rat::Rational::from_parts(r.num.clone(), r.den.clone()))
        }
        Data::Record(ty, _) if ty.is("builtin.Refined") => {
            rational(&value.field("value").ok_or("missing refinement input")?)
        }
        _ => Err("not a rational".into()),
    }
}

fn scalar_char(value: &Value) -> Result<char> {
    match &**value {
        Data::Atom(t) if let Scalar(c) = &**t => Ok(*c),
        _ => Err("not a Unicode scalar".into()),
    }
}

pub(super) fn machine_int(value: &Value) -> Result<CkMi> {
    match &**value {
        Data::Atom(t) if let MachineInt(m) = &**t => Ok(*m),
        Data::Record(ty, _) if ty.is("builtin.Refined") => {
            machine_int(&value.field("value").ok_or("missing refinement input")?)
        }
        _ => Err("not a machine integer".into()),
    }
}

fn float_val(value: &Value) -> Result<float::FloatBits> {
    match &**value {
        Data::Atom(t) if let Float(f) = &**t => Ok(match *f {
            CkFloat::F32(b) => float::FloatBits::F32(b),
            CkFloat::F64(b) => float::FloatBits::F64(b),
        }),
        Data::Record(ty, _) if ty.is("builtin.Refined") => {
            float_val(&value.field("value").ok_or("missing refinement input")?)
        }
        _ => Err("not a float".into()),
    }
}

fn to_rt_mi(m: CkMi) -> rt_mi::MachineInt {
    match m {
        CkMi::U8(v) => rt_mi::MachineInt::U8(v),
        CkMi::U16(v) => rt_mi::MachineInt::U16(v),
        CkMi::U32(v) => rt_mi::MachineInt::U32(v),
        CkMi::U64(v) => rt_mi::MachineInt::U64(v),
        CkMi::I8(v) => rt_mi::MachineInt::I8(v),
        CkMi::I16(v) => rt_mi::MachineInt::I16(v),
        CkMi::I32(v) => rt_mi::MachineInt::I32(v),
        CkMi::I64(v) => rt_mi::MachineInt::I64(v),
    }
}

fn to_ck_mi(m: rt_mi::MachineInt) -> CkMi {
    match m {
        rt_mi::MachineInt::U8(v) => CkMi::U8(v),
        rt_mi::MachineInt::U16(v) => CkMi::U16(v),
        rt_mi::MachineInt::U32(v) => CkMi::U32(v),
        rt_mi::MachineInt::U64(v) => CkMi::U64(v),
        rt_mi::MachineInt::I8(v) => CkMi::I8(v),
        rt_mi::MachineInt::I16(v) => CkMi::I16(v),
        rt_mi::MachineInt::I32(v) => CkMi::I32(v),
        rt_mi::MachineInt::I64(v) => CkMi::I64(v),
    }
}

fn ck_rat(r: rt_rat::Rational) -> CkRat {
    CkRat {
        num: r.num,
        den: r.den,
    }
}

fn ck_float(f: float::FloatBits) -> CkFloat {
    match f {
        float::FloatBits::F32(b) => CkFloat::F32(b),
        float::FloatBits::F64(b) => CkFloat::F64(b),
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
                let CkMi::U8(byte) = machine_int(&self.field("value").ok_or("missing byte")?)?
                else {
                    return Err("not a byte".into());
                };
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
    atom(MachineInt(CkMi::U8(b)))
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

    fn option(value: Option<Self>, ty: T) -> Self {
        match value {
            Some(v) => Self::record(
                Nominal("builtin.Option.Some".into(), vec![ty]).into(),
                vec![("value".into(), v)],
            ),
            None => Self::record(
                Nominal("builtin.Option.None".into(), vec![ty]).into(),
                vec![],
            ),
        }
    }

    fn reference(&self) -> Result<usize> {
        match &**self {
            Data::Reference(i) => Ok(*i),
            _ => Err("invalid reference".into()),
        }
    }
}

fn buffer_read(method: &str, buf: &ByteBuffer, offset: &BigInt) -> Result<Value> {
    Ok(match method {
        "read_u8" => Value::option(
            buf.read_bytes::<1>(offset).map(|[b]| byte(b)),
            T::global("builtin.Byte"),
        ),
        "read_u16_le" => Value::option(
            buf.read_bytes::<2>(offset)
                .map(|b| atom(MachineInt(CkMi::U16(u16::from_le_bytes(b))))),
            T::named("numeric.U16"),
        ),
        "read_u16_be" => Value::option(
            buf.read_bytes::<2>(offset)
                .map(|b| atom(MachineInt(CkMi::U16(u16::from_be_bytes(b))))),
            T::named("numeric.U16"),
        ),
        "read_u32_le" => Value::option(
            buf.read_bytes::<4>(offset)
                .map(|b| atom(MachineInt(CkMi::U32(u32::from_le_bytes(b))))),
            T::named("numeric.U32"),
        ),
        "read_u32_be" => Value::option(
            buf.read_bytes::<4>(offset)
                .map(|b| atom(MachineInt(CkMi::U32(u32::from_be_bytes(b))))),
            T::named("numeric.U32"),
        ),
        "read_u64_le" => Value::option(
            buf.read_bytes::<8>(offset)
                .map(|b| atom(MachineInt(CkMi::U64(u64::from_le_bytes(b))))),
            T::named("numeric.U64"),
        ),
        "read_u64_be" => Value::option(
            buf.read_bytes::<8>(offset)
                .map(|b| atom(MachineInt(CkMi::U64(u64::from_be_bytes(b))))),
            T::named("numeric.U64"),
        ),
        "read_f32_le" => Value::option(
            buf.read_bytes::<4>(offset)
                .map(|b| atom(Float(CkFloat::F32(u32::from_le_bytes(b))))),
            T::named("numeric.F32"),
        ),
        "read_f32_be" => Value::option(
            buf.read_bytes::<4>(offset)
                .map(|b| atom(Float(CkFloat::F32(u32::from_be_bytes(b))))),
            T::named("numeric.F32"),
        ),
        "read_f64_le" => Value::option(
            buf.read_bytes::<8>(offset)
                .map(|b| atom(Float(CkFloat::F64(u64::from_le_bytes(b))))),
            T::named("numeric.F64"),
        ),
        "read_f64_be" => Value::option(
            buf.read_bytes::<8>(offset)
                .map(|b| atom(Float(CkFloat::F64(u64::from_be_bytes(b))))),
            T::named("numeric.F64"),
        ),
        _ => return Err(format!("unknown ByteBuffer read '{method}'")),
    })
}

fn buffer_write(method: &str, buf: &ByteBuffer, offset: &BigInt, value: &Value) -> Result<Value> {
    let ok = match method {
        "write_u8" => {
            let CkMi::U8(v) = machine_int(value)? else {
                return Err("expected Byte".into());
            };
            buf.write_bytes(offset, &[v])
        }
        "write_u16_le" => {
            let CkMi::U16(v) = machine_int(value)? else {
                return Err("expected U16".into());
            };
            buf.write_bytes(offset, &v.to_le_bytes())
        }
        "write_u16_be" => {
            let CkMi::U16(v) = machine_int(value)? else {
                return Err("expected U16".into());
            };
            buf.write_bytes(offset, &v.to_be_bytes())
        }
        "write_u32_le" => {
            let CkMi::U32(v) = machine_int(value)? else {
                return Err("expected U32".into());
            };
            buf.write_bytes(offset, &v.to_le_bytes())
        }
        "write_u32_be" => {
            let CkMi::U32(v) = machine_int(value)? else {
                return Err("expected U32".into());
            };
            buf.write_bytes(offset, &v.to_be_bytes())
        }
        "write_u64_le" => {
            let CkMi::U64(v) = machine_int(value)? else {
                return Err("expected U64".into());
            };
            buf.write_bytes(offset, &v.to_le_bytes())
        }
        "write_u64_be" => {
            let CkMi::U64(v) = machine_int(value)? else {
                return Err("expected U64".into());
            };
            buf.write_bytes(offset, &v.to_be_bytes())
        }
        "write_f32_le" => {
            let float::FloatBits::F32(v) = float_val(value)? else {
                return Err("expected F32".into());
            };
            buf.write_bytes(offset, &v.to_le_bytes())
        }
        "write_f32_be" => {
            let float::FloatBits::F32(v) = float_val(value)? else {
                return Err("expected F32".into());
            };
            buf.write_bytes(offset, &v.to_be_bytes())
        }
        "write_f64_le" => {
            let float::FloatBits::F64(v) = float_val(value)? else {
                return Err("expected F64".into());
            };
            buf.write_bytes(offset, &v.to_le_bytes())
        }
        "write_f64_be" => {
            let float::FloatBits::F64(v) = float_val(value)? else {
                return Err("expected F64".into());
            };
            buf.write_bytes(offset, &v.to_be_bytes())
        }
        _ => return Err(format!("unknown ByteBuffer write '{method}'")),
    };
    Ok(atom(Bool(ok)))
}

fn from_scalars(xs: &Value) -> Result<Value> {
    let mut out = String::new();
    let mut cur = xs.clone();
    loop {
        match cur.tag() {
            Some("builtin.List.Empty") => return Ok(atom(Text(out))),
            Some("builtin.List.Item") => {
                out.push(scalar_char(&cur.field("value").ok_or("missing scalar")?)?);
                cur = cur.field("rest").ok_or("missing tail")?;
            }
            _ => return Err("not a scalar list".into()),
        }
    }
}

fn rat_native(method: &str, args: &[Value]) -> Result<Value> {
    let out = match (method, args) {
        ("of_int", [a]) => rt_rat::eval_op(method, &[rt_rat::RatArg::Int(&integer(a)?)])?,
        ("of_pair", [a, b]) => rt_rat::eval_op(
            method,
            &[
                rt_rat::RatArg::Int(&integer(a)?),
                rt_rat::RatArg::Int(&integer(b)?),
            ],
        )?,
        (m, [a]) => {
            let x = rational(a)?;
            rt_rat::eval_op(m, &[rt_rat::RatArg::Rat(&x)])?
        }
        (m, [a, b]) => {
            let x = rational(a)?;
            let y = rational(b)?;
            rt_rat::eval_op(m, &[rt_rat::RatArg::Rat(&x), rt_rat::RatArg::Rat(&y)])?
        }
        _ => return Err(format!("bad arguments for builtin.Rat.{method}")),
    };
    Ok(match out {
        rt_rat::RatOut::Rat(r) => atom(Rational(ck_rat(r))),
        rt_rat::RatOut::Int(n) => atom(Integer(n)),
        rt_rat::RatOut::Bool(b) => atom(Bool(b)),
    })
}

fn scalar_native(method: &str, args: &[Value]) -> Result<Value> {
    let out = match (method, args) {
        ("to_int" | "to_u32", [a]) => {
            rt_rat::eval_scalar(method, &[rt_rat::ScalarArg::Scalar(scalar_char(a)?)])?
        }
        ("try_from_int", [a]) => {
            let n = integer(a)?;
            rt_rat::eval_scalar(method, &[rt_rat::ScalarArg::Int(&n)])?
        }
        ("try_from_u32", [a]) => {
            let CkMi::U32(n) = machine_int(a)? else {
                return Err("expected U32".into());
            };
            rt_rat::eval_scalar(method, &[rt_rat::ScalarArg::U32(n)])?
        }
        ("same" | "le", [a, b]) => rt_rat::eval_scalar(
            method,
            &[
                rt_rat::ScalarArg::Scalar(scalar_char(a)?),
                rt_rat::ScalarArg::Scalar(scalar_char(b)?),
            ],
        )?,
        _ => return Err(format!("bad arguments for builtin.Scalar.{method}")),
    };
    Ok(match out {
        rt_rat::ScalarOut::Int(n) => atom(Integer(n)),
        rt_rat::ScalarOut::U32(n) => atom(MachineInt(CkMi::U32(n))),
        rt_rat::ScalarOut::Opt(c) => {
            Value::option(c.map(|ch| atom(Scalar(ch))), T::builtin("Scalar"))
        }
        rt_rat::ScalarOut::Bool(b) => atom(Bool(b)),
    })
}

fn machine_native(ty_name: &str, method: &str, args: &[Value]) -> Result<Value> {
    let out = match (method, args) {
        ("from_int_sat" | "from_int_wrap" | "try_from_int", [a]) => {
            let n = integer(a)?;
            rt_mi::eval_op(ty_name, method, &[rt_mi::MachineArg::Int(&n)])?
        }
        ("from_le_bytes" | "from_be_bytes", [a]) => {
            let bytes = raw_bytes(a)?;
            rt_mi::eval_op(ty_name, method, &[rt_mi::MachineArg::Bytes(&bytes)])?
        }
        (m, [a]) => {
            let x = to_rt_mi(machine_int(a)?);
            rt_mi::eval_op(ty_name, m, &[rt_mi::MachineArg::Val(x)])?
        }
        (m, [a, b]) => {
            let x = to_rt_mi(machine_int(a)?);
            let y = to_rt_mi(machine_int(b)?);
            rt_mi::eval_op(
                ty_name,
                m,
                &[rt_mi::MachineArg::Val(x), rt_mi::MachineArg::Val(y)],
            )?
        }
        _ => return Err(format!("bad arguments for {ty_name}.{method}")),
    };
    Ok(match out {
        rt_mi::MachineOut::Int(n) => atom(Integer(n)),
        rt_mi::MachineOut::Bool(b) => atom(Bool(b)),
        rt_mi::MachineOut::Val(m) => atom(MachineInt(to_ck_mi(m))),
        rt_mi::MachineOut::Opt(opt) => Value::option(
            opt.map(|m| atom(MachineInt(to_ck_mi(m)))),
            T::named(ty_name),
        ),
        rt_mi::MachineOut::Bytes(bytes) => {
            Value::list(T::named("numeric.U8"), bytes.into_iter().map(byte))
        }
    })
}

fn float_native(f64_mode: bool, method: &str, args: &[Value]) -> Result<Value> {
    let out = match (f64_mode, method, args) {
        (false, "from_bits", [a]) => {
            let CkMi::U32(b) = machine_int(a)? else {
                return Err("expected U32".into());
            };
            float::eval_f32(method, &[float::FloatArg::Bits32(b)])?
        }
        (true, "from_bits", [a]) => {
            let CkMi::U64(b) = machine_int(a)? else {
                return Err("expected U64".into());
            };
            float::eval_f64(method, &[float::FloatArg::Bits64(b)])?
        }
        (is_f64, "from_int", [a]) => {
            let n = integer(a)?;
            if is_f64 {
                float::eval_f64(method, &[float::FloatArg::Int(&n)])?
            } else {
                float::eval_f32(method, &[float::FloatArg::Int(&n)])?
            }
        }
        (is_f64, "from_rat" | "from_rat_down" | "from_rat_up", [a]) => {
            let r = rational(a)?;
            if is_f64 {
                float::eval_f64(method, &[float::FloatArg::Rat(&r)])?
            } else {
                float::eval_f32(method, &[float::FloatArg::Rat(&r)])?
            }
        }
        (false, m, [a]) => float::eval_f32(m, &[float::FloatArg::Float(float_val(a)?)])?,
        (true, m, [a]) => float::eval_f64(m, &[float::FloatArg::Float(float_val(a)?)])?,
        (false, m, [a, b]) => float::eval_f32(
            m,
            &[
                float::FloatArg::Float(float_val(a)?),
                float::FloatArg::Float(float_val(b)?),
            ],
        )?,
        (true, m, [a, b]) => float::eval_f64(
            m,
            &[
                float::FloatArg::Float(float_val(a)?),
                float::FloatArg::Float(float_val(b)?),
            ],
        )?,
        _ => return Err(format!("bad arguments for float primitive '{method}'")),
    };
    Ok(match out {
        float::FloatOut::Float(f) => atom(Float(ck_float(f))),
        float::FloatOut::Bits32(b) => atom(MachineInt(CkMi::U32(b))),
        float::FloatOut::Bits64(b) => atom(MachineInt(CkMi::U64(b))),
        float::FloatOut::Bool(b) => atom(Bool(b)),
        float::FloatOut::OptRat(opt) => {
            Value::option(opt.map(|r| atom(Rational(ck_rat(r)))), T::builtin("Rat"))
        }
        float::FloatOut::OptInt(opt) => {
            Value::option(opt.map(|n| atom(Integer(n))), T::builtin("Int"))
        }
    })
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
                Value::option(value, T::builtin("ByteBuffer"))
            }
            ("builtin.ByteBuffer.length", [b]) => atom(Integer(b.buffer()?.length().into())),
            ("builtin.ByteBuffer.write", [b, offset, bytes]) => {
                atom(Bool(b.buffer()?.write(&integer(offset)?, bytes)?))
            }
            ("builtin.ByteBuffer.snapshot", [b, offset, n]) => {
                let value = b
                    .buffer()?
                    .snapshot(&integer(offset)?, &integer(n)?)
                    .map(|bytes| Data::Bytes(bytes, 0).into());
                Value::option(
                    value,
                    Nominal("builtin.List".into(), vec![T::global("builtin.Byte")]).into(),
                )
            }
            (op, [b, offset]) if op.starts_with("builtin.ByteBuffer.read_") => buffer_read(
                op.strip_prefix("builtin.ByteBuffer.").unwrap(),
                b.buffer()?,
                &integer(offset)?,
            )?,
            (op, [b, offset, val]) if op.starts_with("builtin.ByteBuffer.write_") => buffer_write(
                op.strip_prefix("builtin.ByteBuffer.").unwrap(),
                b.buffer()?,
                &integer(offset)?,
                val,
            )?,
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
                T::builtin("Scalar"),
                text(s)?.chars().map(|c| atom(Scalar(c))),
            ),
            ("builtin.Str.from_scalars", [xs]) => from_scalars(xs)?,
            _ if name.starts_with("builtin.Rat.") => {
                rat_native(name.strip_prefix("builtin.Rat.").unwrap(), &args)?
            }
            _ if name.starts_with("builtin.Scalar.") => {
                scalar_native(name.strip_prefix("builtin.Scalar.").unwrap(), &args)?
            }
            _ if name.starts_with("numeric.F32.") => {
                float_native(false, name.strip_prefix("numeric.F32.").unwrap(), &args)?
            }
            _ if name.starts_with("numeric.F64.") => {
                float_native(true, name.strip_prefix("numeric.F64.").unwrap(), &args)?
            }
            _ if name.starts_with("numeric.") => {
                let (ty_name, method) = name.rsplit_once('.').ok_or("invalid numeric primitive")?;
                machine_native(ty_name, method, &args)?
            }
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
