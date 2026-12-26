//! First-order runtime IR. Registers name parameters followed by instruction
//! results. Each match arm extends the enclosing register file independently.
use super::{Result, Scalar};
use sporec_exec::{Convention, accelerated};
use sporec_typeck::{
    Layout,
    core::{Alternatives, Form::*, Image, Pat, Slot, T},
};
use std::collections::BTreeMap;

pub(super) struct Function {
    pub params: usize,
    pub result: Scalar,
    pub body: Block,
}

pub(super) type Reg = usize;

pub(super) struct Block {
    pub ops: Vec<Op>,
    pub result: Reg,
}

pub(super) struct Arm {
    pub tests: Vec<(Block, i64)>,
    pub body: Block,
}

pub(super) enum Op {
    Constant(i64),
    Binary(Binary, Reg, Reg),
    Call(usize, Vec<Reg>),
    Match(Vec<Arm>),
}

#[derive(Clone, Copy)]
pub(super) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

// Products stay inside a function; the scalar ABI still passes one register per input.
#[derive(Clone)]
enum Operand {
    Scalar(Reg),
    Tuple(Vec<Operand>),
}

struct Lower<'a> {
    image: &'a Image,
    layout: Layout,
    names: Vec<&'a str>,
    ids: BTreeMap<&'a str, usize>,
    locals: BTreeMap<&'a str, Operand>,
}

pub(super) fn lower(image: &Image, entry: &str) -> Result<Vec<Function>> {
    let layout = image.layout(entry, accelerated);
    if !layout.assumptions.is_empty() {
        return Err(format!(
            "'{}' depends on a runtime axiom",
            sporec_typeck::core::show(entry)
        ));
    }
    let mut lower = Lower {
        image,
        layout,
        names: vec![],
        ids: BTreeMap::new(),
        locals: BTreeMap::new(),
    };
    lower.id(entry);
    let mut functions = vec![];
    while let Some(&name) = lower.names.get(functions.len()) {
        let f = lower.function(name).map_err(|e| {
            let label = sporec_typeck::core::show(name);
            format!("in '{label}': {e}")
        })?;
        functions.push(f);
    }
    Ok(functions)
}

fn scalar(ty: &T) -> Result<Scalar> {
    match ty.head() {
        Some("builtin.Int") => Ok(Scalar::Int),
        Some("builtin.Bool" | "builtin.Bool.True" | "builtin.Bool.False") => Ok(Scalar::Bool),
        Some("builtin.Unit") => Ok(Scalar::Unit),
        _ => Err(format!("unsupported native type '{ty}'")),
    }
}

fn literal(n: &num_bigint::BigInt) -> Result<i64> {
    i64::try_from(n).map_err(|_| format!("integer {n} outside the native signed 64-bit range"))
}

impl<'a> Lower<'a> {
    fn id(&mut self, name: &'a str) -> usize {
        *self.ids.entry(name).or_insert_with(|| {
            self.names.push(name);
            self.names.len() - 1
        })
    }

    fn retained(&self, name: &str, p: &Slot) -> bool {
        // Only direct calls within this image can omit undemanded arguments.
        let mode = Convention {
            direct: true,
            implicit: false,
        };
        name == self.names[0] || mode.sends(&self.layout, p)
    }

    fn function(&mut self, name: &str) -> Result<Function> {
        let def = self.image.definitions.get(name).ok_or_else(|| {
            format!(
                "missing definition or unsupported primitive '{}'",
                sporec_typeck::core::show(name)
            )
        })?;
        if !def.levels.is_empty() {
            return Err("level-polymorphic definitions are not supported".into());
        }
        self.locals.clear();
        let mut params = 0;
        let (body, result) = if self.image.functions.contains(name) {
            let (Pi(_, purity, result), Lambda(slots, body)) = (&*def.ty, &*def.body) else {
                return Err("expected a first-order function without implicit parameters".into());
            };
            if !purity.is_pure() {
                return Err("native functions must be pure".into());
            }
            for p in slots {
                if !self.retained(name, p) {
                    continue;
                }
                if name == self.names[0] && (p.erased || !p.ty.is("builtin.Int")) {
                    return Err("native entry parameters must be explicit Int values".into());
                }
                scalar(&p.ty)?;
                self.locals.insert(&p.key, Operand::Scalar(params));
                params += 1;
            }
            (body, result)
        } else {
            (&def.body, &def.ty)
        };
        Ok(Function {
            params,
            result: scalar(result)?,
            body: self.block(body, params)?,
        })
    }

    fn block(&mut self, body: &'a T, base: usize) -> Result<Block> {
        let mut ops = vec![];
        let result = self.term(body, base, &mut ops)?;
        Ok(Block { ops, result })
    }

    fn pattern(
        &mut self,
        pat: &'a Pat,
        value: &Operand,
        ops: &mut Vec<Op>,
        tests: &mut Vec<(Block, i64)>,
    ) -> Result<()> {
        let (result, key) = match (pat, value) {
            (Pat::Integer(n), Operand::Scalar(r)) => (*r, literal(n)?),
            (Pat::Bool(b), Operand::Scalar(r)) => (*r, i64::from(*b)),
            (Pat::Any, _) => return Ok(()),
            (Pat::Bind(k), _) => {
                self.locals.insert(k, value.clone());
                return Ok(());
            }
            (Pat::Record(tag, ps), Operand::Tuple(xs)) if tag == "#tuple" => {
                for ((_, p), x) in ps.iter().zip(xs) {
                    self.pattern(p, x, ops, tests)?;
                }
                return Ok(());
            }
            _ => return Err("unsupported native pattern".into()),
        };
        // The first comparison runs all subject instructions, even if it fails.
        tests.push((
            Block {
                ops: std::mem::take(ops),
                result,
            },
            key,
        ));
        Ok(())
    }

    fn branches(&mut self, arms: &'a Alternatives, subject: &Operand, base: usize) -> Result<Op> {
        let mut branches = vec![];
        for (arm, body) in arms {
            let mut tests = vec![];
            let mut ops = vec![];
            let mut offset = base;
            self.pattern(&arm.pattern, subject, &mut ops, &mut tests)?;
            for (pat, test) in &arm.guards {
                let value = self.value(test, offset, &mut ops)?;
                let end = offset + ops.len();
                self.pattern(pat, &value, &mut ops, &mut tests)?;
                offset = end - ops.len();
            }
            let result = self.term(body, offset, &mut ops)?;
            branches.push(Arm {
                tests,
                body: Block { ops, result },
            });
        }
        Ok(Op::Match(branches))
    }

    fn term(&mut self, t: &'a T, base: usize, ops: &mut Vec<Op>) -> Result<Reg> {
        match self.value(t, base, ops)? {
            Operand::Scalar(r) => Ok(r),
            Operand::Tuple(_) => Err("unsupported native tuple in scalar position".into()),
        }
    }

    fn value(&mut self, t: &'a T, base: usize, ops: &mut Vec<Op>) -> Result<Operand> {
        let op = match &**t {
            Integer(n) => Op::Constant(literal(n)?),
            Bool(b) => Op::Constant(i64::from(*b)),
            Unit => Op::Constant(0),
            Local(k) => {
                return self
                    .locals
                    .get(k.as_str())
                    .cloned()
                    .ok_or_else(|| format!("unknown native local '{k}'"));
            }
            Global(name, levels) if levels.is_empty() && !self.image.functions.contains(name) => {
                Op::Call(self.id(name), vec![])
            }
            Block(body)
            | Specialized(_, _, body)
            | Argument {
                value: body,
                execute: false,
                erased: false,
            } => return self.value(body, base, ops),
            Let(k, value, body) => {
                reject_effect(value)?;
                if self.layout.variables.contains(k) {
                    let r = self.value(value, base, ops)?;
                    self.locals.insert(k, r);
                }
                return self.value(body, base, ops);
            }
            Record(tag, fields) if tag.is("#tuple") => {
                let mut items = vec![];
                for (_, item) in fields {
                    items.push(self.value(item, base, ops)?);
                }
                return Ok(Operand::Tuple(items));
            }
            // Division introduces a checked NonZero record. Only its value
            // survives; never reinterpret a user-defined record as an Int.
            Record(tag, fields)
                if tag.is("builtin.Refined")
                    && matches!(tag.args(), [ty, _] if ty.is("builtin.Int")) =>
            {
                let value = fields
                    .iter()
                    .find(|(k, _)| k == "value")
                    .ok_or("missing refined value")?;
                return self.value(&value.1, base, ops);
            }
            Match(subject, arms) if !arms.is_empty() => {
                let input = self.value(subject, base, ops)?;
                self.branches(arms, &input, base + ops.len())?
            }
            Call(f, args) => {
                let mut f = f;
                while let Specialized(_, _, body) = &**f {
                    f = body;
                }
                match &**f {
                    Global(name, levels) if levels.is_empty() => {
                        self.call(f, name, args, base, ops)?
                    }
                    // Some operators (notably !=) elaborate to an immediately
                    // applied lambda. Its arguments are evaluated just once.
                    Lambda(params, body) => {
                        for (p, arg) in params.iter().zip(args) {
                            reject_effect(arg)?;
                            if !p.erased {
                                let value = self.value(arg, base, ops)?;
                                self.locals.insert(&p.key, value);
                            }
                        }
                        return self.value(body, base, ops);
                    }
                    _ => return Err("unsupported indirect or polymorphic call".into()),
                }
            }
            _ => return Err(format!("unsupported native expression: {t}")),
        };
        let r = base + ops.len();
        ops.push(op);
        Ok(Operand::Scalar(r))
    }

    fn call(
        &mut self,
        f: &T,
        name: &'a str,
        args: &'a [T],
        base: usize,
        ops: &mut Vec<Op>,
    ) -> Result<Op> {
        use Binary::*;
        let kind = match name {
            "builtin.Int.add" => Add,
            "builtin.Int.subtract" => Sub,
            "builtin.Int.multiply" => Mul,
            "builtin.Int.divide" => Div,
            "builtin.Int.remainder" => Rem,
            "builtin.Int.same" => Eq,
            "builtin.Int.le" => Le,
            "builtin.Int.lt" => Lt,
            "builtin.Int.ge" => Ge,
            "builtin.Int.gt" => Gt,
            "builtin.Int.negate" | "builtin.Int.is_nonzero" => {
                let [arg] = args else {
                    return Err("expected one integer".into());
                };
                let negate = name == "builtin.Int.negate";
                if negate && let Integer(n) = &**arg {
                    return Ok(Op::Constant(literal(&-n)?));
                }
                let zero = base + ops.len();
                ops.push(Op::Constant(0));
                return Ok(Op::Binary(
                    if negate { Sub } else { Ne },
                    zero,
                    self.term(arg, base, ops)?,
                ));
            }
            _ => {
                let Some(slots) = self.image.direct_parameters(f, accelerated) else {
                    return Err(format!(
                        "unsupported native call '{}'",
                        sporec_typeck::core::show(name)
                    ));
                };
                let mut inputs = vec![];
                for (p, arg) in slots.iter().zip(args) {
                    reject_effect(arg)?;
                    if self.retained(name, p) {
                        inputs.push(self.term(arg, base, ops)?);
                    }
                }
                return Ok(Op::Call(self.id(name), inputs));
            }
        };
        let [x, y] = args else {
            return Err("expected two integers".into());
        };
        Ok(Op::Binary(
            kind,
            self.term(x, base, ops)?,
            self.term(y, base, ops)?,
        ))
    }
}

fn reject_effect(value: &T) -> Result<()> {
    if matches!(&**value, Argument { execute: true, .. }) {
        return Err("effectful arguments are not supported".into());
    }
    Ok(())
}
