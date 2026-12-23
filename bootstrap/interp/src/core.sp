pub type Op {
    cases {
        case Add;
        case Sub;
        case Mul;
        case Neg;
        case Nonzero;
        case Eq;
        case Lt;
        case Le;
        case Gt;
        case Ge;
    }
}

# Child addresses index the same immutable program. Binder keys are a
# separate namespace: a global reference never inherits the caller's locals.
pub type Term {
    cases {
        case Invalid;
        case Num { pub field n: Int; }
        case Flag { pub field b: Bool; }
        case Local { pub field key: Int; }
        case Global { pub field body: Int; }
        case Builtin { pub field op: Op; }
        case Bind { pub field key: Int; pub field value: Int; pub field body: Int; }
        case Lambda { pub field params: List[Int]; pub field body: Int; }
        case Call { pub field callee: Int; pub field args: List[Int]; }
        case Branch { pub field test: Int; pub field yes: Int; pub field no: Int; }
    }
}
