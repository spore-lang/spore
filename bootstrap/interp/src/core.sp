pub type Op {
    cases {
        Add;
        Sub;
        Mul;
        Neg;
        Nonzero;
        Eq;
        Lt;
        Le;
        Gt;
        Ge;
    }
}

# Child addresses index the same immutable program. Binder keys are a
# separate namespace: a global reference never inherits the caller's locals.
pub type Term {
    cases {
        Invalid;
        Num { pub field n: Int; }
        Flag { pub field b: Bool; }
        Local { pub field key: Int; }
        Global { pub field body: Int; }
        Builtin { pub field op: Op; }
        Bind { pub field key: Int; pub field value: Int; pub field body: Int; }
        Lambda { pub field params: List[Int]; pub field body: Int; }
        Call { pub field callee: Int; pub field args: List[Int]; }
        Branch { pub field test: Int; pub field yes: Int; pub field no: Int; }
    }
}
