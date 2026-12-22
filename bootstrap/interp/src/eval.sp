import core;

type Value {
    cases {
        case Num { pub field n: Int; }
        case Flag { pub field b: Bool; }
        case Builtin { pub field op: core.Op; }
        case Closure { pub field params: List[Int]; pub field body: Int; pub field env: List[(: Int, : Value)]; }
    }
}

static Env = List[(: Int, : Value)];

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

type State {
    cases {
        case Eval { pub field pc: Int; pub field env: Env; pub field k: Frame; }
        case Return { pub field value: Value; pub field k: Frame; }
        case Invalid;
    }
}

fn lookup(key: Int, env: Env, k: Frame) -> State {
    match env {
        List.Empty {} => State.Invalid {},
        List.Item { value: (let name, let v), rest: let tail } =>
            if key == name { State.Return { value: v, k: k } } else { lookup(key, tail, k) },
    }
}

fn bind(key: Int, value: Value, env: Env) -> Env {
    List[(: Int, : Value)].Item { value: (key, value), rest: env }
}

fn enter(params: List[Int], args: List[Value], body: Int, env: Env, k: Frame) -> State {
    match params {
        List.Empty {} => match args {
            List.Empty {} => State.Eval { pc: body, env: env, k: k },
            _ => State.Invalid {},
        },
        List.Item { value: let key, rest: let ps } => match args {
            List.Item { value: let arg, rest: let xs } => enter(ps, xs, body, bind(key, arg, env), k),
            _ => State.Invalid {},
        },
    }
}

fn number(n: Int, k: Frame) -> State { State.Return { value: Value.Num { n: n }, k: k } }
fn flag(b: Bool, k: Frame) -> State { State.Return { value: Value.Flag { b: b }, k: k } }

fn builtin(op: core.Op, args: List[Value], k: Frame) -> State {
    match args {
        List.Item { value: Value.Num { n: let x }, rest: List.Empty {} } => match op {
            core.Op.Neg {} => number(-x, k),
            core.Op.Nonzero {} => flag(Int.is_nonzero(x), k),
            _ => State.Invalid {},
        },
        List.Item { value: Value.Num { n: let x }, rest: List.Item { value: Value.Num { n: let y }, rest: List.Empty {} } } => match op {
            core.Op.Add {} => number(x + y, k),
            core.Op.Sub {} => number(x - y, k),
            core.Op.Mul {} => number(x * y, k),
            core.Op.Eq {} => flag(x == y, k),
            core.Op.Lt {} => flag(x < y, k),
            core.Op.Le {} => flag(x <= y, k),
            core.Op.Gt {} => flag(x > y, k),
            core.Op.Ge {} => flag(x >= y, k),
            _ => State.Invalid {},
        },
        _ => State.Invalid {},
    }
}

# Evaluate operands in the caller; only the body sees the captured environment.
fn arguments(f: Value, rev: List[Value], rest: List[Int], caller: Env, k: Frame) -> State {
    match rest {
        List.Item { value: let pc, rest: let tail } => State.Eval {
            pc: pc, env: caller, k: Frame.Argument { callee: f, rev: rev, rest: tail, caller: caller, next: k },
        },
        List.Empty {} => {
            let args = List.fold_left[Value, List[Value]]((xs, x) => List[Value].Item { value: x, rest: xs }, [], rev);
            match f {
                Value.Closure { params: let ps, body: let body, env: let env } => enter(ps, args, body, env, k),
                Value.Builtin { op: let op } => builtin(op, args, k),
                _ => State.Invalid {},
            }
        },
    }
}

fn resume(v: Value, frame: Frame) -> State {
    match frame {
        Frame.Halt {} => State.Return { value: v, k: frame },
        Frame.Bind { key: let key, body: let body, env: let env, next: let k } =>
            State.Eval { pc: body, env: bind(key, v, env), k: k },
        Frame.Branch { yes: let yes, no: let no, env: let env, next: let k } => match v {
            Value.Flag { b: let b } => State.Eval { pc: if b { yes } else { no }, env: env, k: k },
            _ => State.Invalid {},
        },
        Frame.Call { args: let args, caller: let env, next: let k } => arguments(v, [], args, env, k),
        Frame.Argument { callee: let f, rev: let rev, rest: let rest, caller: let env, next: let k } =>
            arguments(f, List[Value].Item { value: v, rest: rev }, rest, env, k),
    }
}

# For a unary closure, returning the argument enters the body in the captured
# environment extended by that argument, for every caller and continuation.
fn unary_capture(key: Int, body: Int, captured: Env, caller: Env, v: Value, k: Frame) ->
    (resume(v, Frame.Argument {
        callee: Value.Closure { params: [key], body: body, env: captured },
        rev: [], rest: [], caller: caller, next: k,
    }) ~= State.Eval { pc: body, env: bind(key, v, captured), k: k }) {
        refl(State.Eval { pc: body, env: bind(key, v, captured), k: k })
    }

fn eval(t: core.Term, env: Env, k: Frame) -> State {
    match t {
        core.Term.Num { n: let n } => number(n, k),
        core.Term.Flag { b: let b } => flag(b, k),
        core.Term.Local { key: let key } => lookup(key, env, k),
        core.Term.Global { body: let pc } => State.Eval { pc: pc, env: [], k: k },
        core.Term.Builtin { op: let op } => State.Return { value: Value.Builtin { op: op }, k: k },
        core.Term.Bind { key: let key, value: let x, body: let body } => State.Eval {
            pc: x, env: env, k: Frame.Bind { key: key, body: body, env: env, next: k },
        },
        core.Term.Lambda { params: let ps, body: let body } => State.Return {
            value: Value.Closure { params: ps, body: body, env: env }, k: k,
        },
        core.Term.Call { callee: let f, args: let args } => State.Eval {
            pc: f, env: env, k: Frame.Call { args: args, caller: env, next: k },
        },
        core.Term.Branch { test: let test, yes: let yes, no: let no } => State.Eval {
            pc: test, env: env, k: Frame.Branch { yes: yes, no: no, env: env, next: k },
        },
    }
}

fn fetch(code: List[core.Term], pc: Int, env: Env, k: Frame) -> State {
    match code {
        List.Empty {} => State.Invalid {},
        List.Item { value: let t, rest: let tail } => if pc == 0 { eval(t, env, k) } else { fetch(tail, pc - 1, env, k) },
    }
}

fn step(code: List[core.Term], state: State) -> State {
    match state {
        State.Eval { pc: let pc, env: let env, k: let k } => fetch(code, pc, env, k),
        State.Return { value: let v, k: let k } => resume(v, k),
        State.Invalid {} => state,
    }
}

fn run(code: List[core.Term], state: State, fuel: Nat) -> (: Str, : Int) {
    match state {
        State.Invalid {} => ("invalid", 0),
        State.Return { value: let v, k: Frame.Halt {} } => match v {
            Value.Num { n: let n } => ("int", n),
            Value.Flag { b: let b } => ("bool", if b { 1 } else { 0 }),
            _ => ("function", 0),
        },
        _ => match fuel {
            Nat.Zero {} => ("limit", 0),
            Nat.Succ { previous: let rest } => run(code, step(code, state), rest),
        },
    }
}

pub fn observe(code: List[core.Term], fuel: Nat) -> (: Str, : Int) {
    run(code, State.Eval { pc: 0, env: [], k: Frame.Halt {} }, fuel)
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
