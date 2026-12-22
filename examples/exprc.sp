type Op {
    cases {
        case Add;
        case Sub;
        case Mul;
    }
}

type Expr {
    cases {
        case Literal { pub field value: Int; }
        case Binary { pub field op: Op; pub field left: Expr; pub field right: Expr; }
    }
}

fn apply(op: Op, x: Int, y: Int) -> Int {
    match op {
        Op.Add {} => x + y,
        Op.Sub {} => x - y,
        Op.Mul {} => x * y,
    }
}

fn eval(e: Expr) -> Int {
    match e {
        Expr.Literal { value: let x } => x,
        Expr.Binary { op: let op, left: let a, right: let b } => apply(op, eval(a), eval(b)),
    }
}

type Code {
    cases {
        case Halt;
        case Push { pub field value: Int; pub field next: Code; }
        case Apply { pub field op: Op; pub field next: Code; }
    }
}

static Stack = List[Int];
fn push(x: Int, s: Stack) -> Stack { List[Int].Item { value: x, rest: s } }

fn execute(code: Code, s: Stack) -> Stack {
    match code {
        Code.Halt {} => s,
        Code.Push { value: let x, next: let k } => execute(k, push(x, s)),
        Code.Apply { op: let op, next: let k } => match s {
            List[Int].Item { value: let y, rest: List[Int].Item { value: let x, rest: let tail } } =>
                execute(k, push(apply(op, x, y), tail)),
            _ => [],
        },
    }
}

# Compile into the continuation instead of concatenating instruction lists.
fn compile(e: Expr, k: Code) -> Code {
    match e {
        Expr.Literal { value: let x } => Code.Push { value: x, next: k },
        Expr.Binary { op: let op, left: let a, right: let b } =>
            compile(a, compile(b, Code.Apply { op: op, next: k })),
    }
}

fn step(op: Op, x: Int, y: Int, k: Code, s: Stack) ->
    (execute(Code.Apply { op: op, next: k }, push(y, push(x, s))) ~= execute(k, push(apply(op, x, y), s))) {
        refl(execute(k, push(apply(op, x, y), s)))
    }

# Quantifying over the remaining code and stack lets the two induction
# hypotheses compose even when the right argument is itself a tree.
fn correct(e: Expr, k: Code, s: Stack) ->
    (execute(compile(e, k), s) ~= execute(k, push(eval(e), s))) {
        match e {
            Expr.Literal { value: let x } =>
                Id.map[Int, Stack, x, eval(e)](n => execute(k, push(n, s)), refl(x)),
            Expr.Binary { op: let op, left: let a, right: let b } => {
                let last = Code.Apply { op: op, next: k };
                let both = Id.compose(correct(a, compile(b, last), s), correct(b, last, push(eval(a), s)));
                let done = Id.compose(both, step(op, eval(a), eval(b), k, s));
                Id.compose(done, Id.map[Int, Stack, apply(op, eval(a), eval(b)), eval(e)](
                    n => execute(k, push(n, s)), refl(eval(e))
                ))
            },
        }
    }

static sample = Expr.Binary {
    op: Op.Sub {}, left: Expr.Literal { value: 1 },
    right: Expr.Binary { op: Op.Mul {}, left: Expr.Literal { value: 6 }, right: Expr.Literal { value: 7 } },
};

fn test_subtraction_order() -> Bool {
    match execute(compile(sample, Code.Halt {}), []) {
        List[Int].Item { value: let result, rest: List[Int].Empty {} } => if result == -41 { result == eval(sample) } else { false },
        _ => false,
    }
}

fn main() -> (: Int, : Stack) { (eval(sample), execute(compile(sample, Code.Halt {}), [])) }
