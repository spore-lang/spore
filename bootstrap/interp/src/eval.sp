import core;

static Code = (Int, core.Term) -> core.Term;
static Reply = (: Str, : Int);

type Value {
    cases {
        case Num { pub field n: Int; }
        case Flag { pub field b: Bool; }
        case Builtin { pub field op: core.Op; }
        case Closure { pub field params: List[Int]; pub field body: Int; pub field env: Env; }
    }
}

type Env {
    cases {
        case Empty;
        case Bind { pub field key: Int; pub field value: Value; pub field rest: Env; }
    }
}

type Frame {
    cases {
        case Halt;
        case Bind { pub field key: Int; pub field body: Int; pub field env: Env; pub field next: Frame; }
        case Branch { pub field yes: Int; pub field no: Int; pub field env: Env; pub field next: Frame; }
        case Call { pub field args: List[Int]; pub field caller: Env; pub field next: Frame; }
        case Argument {
            pub field callee: Value;
            pub field rev: List[Value];
            pub field rest: List[Int];
            pub field caller: Env;
            pub field next: Frame;
        }
    }
}

fn lookup(code: Code, key: Int, env: Env, k: Frame, fuel: Nat) -> Reply {
    match env {
        Env.Empty {} => ("invalid", 0),
        Env.Bind { key: let name, value: let v, rest: let tail } =>
            if key == name { resume(code, v, k, fuel) } else { lookup(code, key, tail, k, fuel) },
    }
}

fn enter(code: Code, params: List[Int], args: List[Value], body: Int, env: Env, k: Frame, fuel: Nat) -> Reply {
    match params {
        List.Empty {} => match args {
            List.Empty {} => run(code, body, env, k, fuel),
            _ => ("invalid", 0),
        },
        List.Item { value: let key, rest: let ps } => match args {
            List.Item { value: let arg, rest: let xs } =>
                enter(code, ps, xs, body, Env.Bind { key: key, value: arg, rest: env }, k, fuel),
            _ => ("invalid", 0),
        },
    }
}

# The last operand is still in hand. For a binary call the first is at the head of rev.
fn builtin(code: Code, op: core.Op, rev: List[Value], last: Value, k: Frame, fuel: Nat) -> Reply {
    match last {
        Value.Num { n: let y } => match rev {
            List.Empty {} => match op {
                core.Op.Neg {} => resume(code, Value.Num { n: -y }, k, fuel),
                core.Op.Nonzero {} => resume(code, Value.Flag { b: Int.is_nonzero(y) }, k, fuel),
                _ => ("invalid", 0),
            },
            List.Item { value: Value.Num { n: let x }, rest: List.Empty {} } => match op {
                core.Op.Add {} => resume(code, Value.Num { n: x + y }, k, fuel),
                core.Op.Sub {} => resume(code, Value.Num { n: x - y }, k, fuel),
                core.Op.Mul {} => resume(code, Value.Num { n: x * y }, k, fuel),
                core.Op.Eq {} => resume(code, Value.Flag { b: x == y }, k, fuel),
                core.Op.Lt {} => resume(code, Value.Flag { b: x < y }, k, fuel),
                core.Op.Le {} => resume(code, Value.Flag { b: x <= y }, k, fuel),
                core.Op.Gt {} => resume(code, Value.Flag { b: x > y }, k, fuel),
                core.Op.Ge {} => resume(code, Value.Flag { b: x >= y }, k, fuel),
                _ => ("invalid", 0),
            },
            _ => ("invalid", 0),
        },
        _ => ("invalid", 0),
    }
}

fn finish(v: Value) -> Reply {
    match v {
        Value.Num { n: let n } => ("int", n),
        Value.Flag { b: let b } => ("bool", if b { 1 } else { 0 }),
        _ => ("function", 0),
    }
}

# A completed return costs no step. Every other return consumes one, just like a fetch.
fn resume(code: Code, v: Value, frame: Frame, fuel: Nat) -> Reply {
    match fuel {
        Nat.Zero {} => match frame {
            Frame.Halt {} => finish(v),
            _ => ("limit", 0),
        },
        Nat.Succ { previous: let left } => match frame {
            Frame.Halt {} => finish(v),
            Frame.Bind { key: let key, body: let body, env: let env, next: let k } =>
                run(code, body, Env.Bind { key: key, value: v, rest: env }, k, left),
            Frame.Branch { yes: let yes, no: let no, env: let env, next: let k } => match v {
                Value.Flag { b: let b } => run(code, if b { yes } else { no }, env, k, left),
                _ => ("invalid", 0),
            },
            Frame.Call { args: let args, caller: let caller, next: let k } => match args {
                List.Empty {} => match v {
                    Value.Closure { params: List.Empty {}, body: let body, env: let env } => run(code, body, env, k, left),
                    _ => ("invalid", 0),
                },
                List.Item { value: let pc, rest: let tail } => run(code, pc, caller, Frame.Argument {
                    callee: v, rev: [], rest: tail, caller: caller, next: k,
                }, left),
            },
            Frame.Argument { callee: let f, rev: let rev, rest: let rest, caller: let caller, next: let k } => match rest {
                List.Item { value: let pc, rest: let tail } => run(code, pc, caller, Frame.Argument {
                    callee: f, rev: List[Value].Item { value: v, rest: rev }, rest: tail, caller: caller, next: k,
                }, left),
                List.Empty {} => match f {
                    Value.Builtin { op: let op } => builtin(code, op, rev, v, k, left),
                    Value.Closure { params: let ps, body: let body, env: let env } => match rev {
                        List.Empty {} => match ps {
                            List.Item { value: let key, rest: List.Empty {} } =>
                                run(code, body, Env.Bind { key: key, value: v, rest: env }, k, left),
                            _ => ("invalid", 0),
                        },
                        _ => {
                            let args = List.fold_left[Value, List[Value]]((xs, x) => List[Value].Item { value: x, rest: xs }, [v], rev);
                            enter(code, ps, args, body, env, k, left)
                        },
                    },
                    _ => ("invalid", 0),
                },
            },
        },
    }
}

# Returning a unary argument enters the body in the captured environment,
# independently of the caller, remaining budget, program and continuation.
fn unary_capture(code: Code, key: Int, body: Int, captured: Env, caller: Env, v: Value, k: Frame, left: Nat) ->
    (resume(code, v, Frame.Argument {
        callee: Value.Closure { params: [key], body: body, env: captured },
        rev: [], rest: [], caller: caller, next: k,
    }, Nat.Succ { previous: left }) ~= run(code, body, Env.Bind { key: key, value: v, rest: captured }, k, left)) {
        refl(run(code, body, Env.Bind { key: key, value: v, rest: captured }, k, left))
    }

fn run(code: Code, pc: Int, env: Env, k: Frame, fuel: Nat) -> Reply {
    match fuel {
        Nat.Zero {} => ("limit", 0),
        Nat.Succ { previous: let left } => match code(pc, core.Term.Invalid {}) {
            core.Term.Invalid {} => ("invalid", 0),
            core.Term.Num { n: let n } => resume(code, Value.Num { n: n }, k, left),
            core.Term.Flag { b: let b } => resume(code, Value.Flag { b: b }, k, left),
            core.Term.Local { key: let key } => lookup(code, key, env, k, left),
            core.Term.Global { body: let body } => run(code, body, Env.Empty {}, k, left),
            core.Term.Builtin { op: let op } => resume(code, Value.Builtin { op: op }, k, left),
            core.Term.Bind { key: let key, value: let x, body: let body } =>
                run(code, x, env, Frame.Bind { key: key, body: body, env: env, next: k }, left),
            core.Term.Lambda { params: let ps, body: let body } =>
                resume(code, Value.Closure { params: ps, body: body, env: env }, k, left),
            core.Term.Call { callee: let f, args: let args } =>
                run(code, f, env, Frame.Call { args: args, caller: env, next: k }, left),
            core.Term.Branch { test: let test, yes: let yes, no: let no } =>
                run(code, test, env, Frame.Branch { yes: yes, no: no, env: env, next: k }, left),
        },
    }
}

pub fn interpret(code: Array[core.Term], fuel: Nat) -> (: Str, : Int) {
    run(code.get_or, 0, Env.Empty {}, Frame.Halt {}, fuel)
}

pub fn observe(code: List[core.Term], fuel: Nat) -> (: Str, : Int) {
    interpret(Array.from_list[core.Term](code), fuel)
}

static two_steps: List[core.Term] = [core.Term.Global { body: 1 }, core.Term.Num { n: 42 }];

fn test_budget_counts_transitions() -> Bool {
    let one = Nat.Succ { previous: Nat.Zero {} };
    let (let short, _) = observe(two_steps, one);
    let (let tag, let n) = observe(two_steps, Nat.Succ { previous: one });
    if short == "limit", tag == "int" { n == 42 } else { false }
}

fn test_only_the_selected_branch_runs() -> Bool {
    let (let tag, let n) = observe([
        core.Term.Branch { test: 1, yes: 0, no: 2 },
        core.Term.Flag { b: false },
        core.Term.Num { n: 7 },
    ], Int.induct(_ => Nat, n => n, _ => Nat.Zero {}, 4));
    if tag == "int" { n == 7 } else { false }
}

fn test_bad_address_is_not_a_timeout() -> Bool {
    let one = Nat.Succ { previous: Nat.Zero {} };
    let (let missing, _) = observe([], one);
    let (let cycle, _) = observe([core.Term.Global { body: 0 }], one);
    if missing == "invalid" { cycle == "limit" } else { false }
}
