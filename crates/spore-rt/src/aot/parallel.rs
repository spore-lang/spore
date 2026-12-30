//! Optional managed execution of List.parallel_map over byte chunks. Only closed
//! code and owned data cross threads. The source definition is the fallback.
use super::{Next, Node, Program, Result, Runtime, Value, compiled};
use std::thread;

#[cfg(test)]
mod tests;

const MAX_WORKERS: usize = 8;
const MAX_JOBS: usize = 128;
const MIN_BYTES: usize = 64 * 1024;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_CELLS: usize = 128 * 1024;

// Limit the compact payload and the number of expanded list cells separately.
// Workers share no counters. Their output budgets sum to at most one batch.
struct Budget {
    bytes: usize,
    cells: usize,
}

impl Budget {
    fn share(workers: usize) -> Self {
        Self {
            bytes: MAX_BYTES / workers,
            cells: MAX_CELLS / workers,
        }
    }
}

// A linked prefix can end in either a constructor or a compact host slice.
// Flattening both to Vec<u8> would change the labels visible to the printer.
struct Prefix {
    item: &'static str,
    byte: &'static str,
    values: Vec<u8>,
}

enum Tail {
    Empty(&'static str),
    Bytes(Vec<u8>),
}

struct Block {
    prefix: Option<Prefix>,
    tail: Tail,
}

impl Block {
    fn pack(mut xs: &Value, budget: &mut Budget) -> Option<Self> {
        let mut prefix = None;
        let tail = loop {
            match &*xs.0 {
                Node::Bytes(data, start) => {
                    let slice = &data[*start..];
                    budget.bytes = budget.bytes.checked_sub(slice.len())?;
                    let mut copy = Vec::new();
                    copy.try_reserve_exact(slice.len()).ok()?;
                    copy.extend_from_slice(slice);
                    break Tail::Bytes(copy);
                }
                Node::Record {
                    tag: "builtin.List.Empty",
                    label,
                    fields,
                } if fields.is_empty() => {
                    break Tail::Empty(label.literal()?);
                }
                Node::Record {
                    tag: "builtin.List.Item",
                    label,
                    fields,
                } => {
                    budget.cells = budget.cells.checked_sub(1)?;
                    let [("value", x), ("rest", rest)] = fields.as_slice() else {
                        return None;
                    };
                    let Node::Record {
                        tag: "builtin.Refined",
                        label: refined,
                        fields,
                    } = &*x.0
                    else {
                        return None;
                    };
                    let [("value", n)] = fields.as_slice() else {
                        return None;
                    };
                    let Node::Int(n) = &*n.0 else { return None };
                    let (item, byte) = (label.literal()?, refined.literal()?);
                    let p = prefix.get_or_insert_with(|| Prefix {
                        item,
                        byte,
                        values: vec![],
                    });
                    if p.item != item || p.byte != byte {
                        return None;
                    }
                    p.values.try_reserve(1).ok()?;
                    p.values.push(u8::try_from(n.big()).ok()?);
                    xs = rest;
                }
                _ => return None,
            }
        };
        Some(Self { prefix, tail })
    }

    fn unpack(self) -> Value {
        let mut tail = match self.tail {
            Tail::Bytes(bytes) => Value::bytes(bytes),
            Tail::Empty(label) => Value::record("builtin.List.Empty", label, vec![]),
        };
        if let Some(p) = self.prefix {
            let mut cache = [const { None }; 256];
            for n in p.values.into_iter().rev() {
                let byte = cache[usize::from(n)].get_or_insert_with(|| {
                    Value::record("builtin.Refined", p.byte, vec![("value", Value::int(n))])
                });
                tail = Value::record(
                    "builtin.List.Item",
                    p.item,
                    vec![("value", byte.clone()), ("rest", tail)],
                );
            }
        }
        tail
    }
}

pub(super) fn map(vm: &mut Runtime, f: Value, args: Vec<Value>) -> Result<Value> {
    let Some(results) = prepare(vm, &args) else {
        return vm.call(f, args);
    };
    // Let the original specialization build the outer list, including erased
    // fields and caller-specific labels. The intermediate spine is private.
    let items = Value::list("", "", results?.into_iter().rev().map(Block::unpack));
    let identity = Value::closure(|_, _, xs| Ok(Next::Done(xs[0].clone())), vec![]);
    vm.call(f, vec![identity, items])
}

fn prepare(vm: &mut Runtime, args: &[Value]) -> Option<Result<Vec<Block>>> {
    let [step, input] = args else { return None };
    let Node::Compiled(id, captures) = &*step.0 else {
        return None;
    };
    if !captures.is_empty() || input.field("rest")?.tag() != Some("builtin.List.Item") {
        return None;
    }
    // Query the platform at most once per runtime. A worker has one slot,
    // so a nested call takes the source path before allocating any packets.
    let available = *vm
        .map_workers
        .get_or_insert_with(|| thread::available_parallelism().map_or(1, usize::from));
    if available < 2 {
        return None;
    }
    let mut xs = input.clone();
    let mut budget = Budget::share(1);
    let mut jobs = Vec::new();
    while xs.tag() == Some("builtin.List.Item") {
        if jobs.len() == MAX_JOBS {
            return None;
        }
        jobs.push(Block::pack(&xs.field("value")?, &mut budget)?);
        xs = xs.field("rest")?;
    }
    let size = MAX_BYTES - budget.bytes + MAX_CELLS - budget.cells;
    if xs.tag() != Some("builtin.List.Empty") || size < MIN_BYTES {
        return None;
    }
    execute(vm.program?, *id, jobs, available)
}

fn execute(
    mut program: Program,
    id: u32,
    mut jobs: Vec<Block>,
    available: usize,
) -> Option<Result<Vec<Block>>> {
    let workers = available.min(MAX_WORKERS).min(jobs.len());
    if workers < 2 {
        return None;
    }
    program.request = |_, _, _| Err("host operations are unavailable in a pure map".into());
    let width = jobs.len().div_ceil(workers);
    thread::scope(|scope| {
        let mut handles = vec![];
        // fold_right evaluates the last element first. Join in that order
        // so completion timing cannot change the first error.
        while !jobs.is_empty() {
            let chunk = jobs.split_off(jobs.len().saturating_sub(width));
            let task = move || run(program, id, chunk, Budget::share(workers));
            let Ok(handle) = thread::Builder::new().spawn_scoped(scope, task) else {
                return None;
            };
            handles.push(handle);
        }
        let mut rows = Vec::new();
        for handle in handles {
            rows.extend(handle.join().ok()??);
        }
        Some(rows.into_iter().collect())
    })
}

fn run(
    program: Program,
    id: u32,
    chunk: Vec<Block>,
    mut budget: Budget,
) -> Option<Vec<Result<Block>>> {
    let mut vm = Runtime {
        program: Some(program),
        map_workers: Some(1),
        ..Runtime::default()
    };
    let step = compiled(id, vec![]);
    let mut rows = Vec::new();
    for item in chunk.into_iter().rev() {
        match vm.call(step.clone(), vec![item.unpack()]) {
            Ok(result) => rows.push(Ok(Block::pack(&result, &mut budget)?)),
            Err(e) => {
                rows.push(Err(e));
                break;
            }
        }
    }
    Some(rows)
}
