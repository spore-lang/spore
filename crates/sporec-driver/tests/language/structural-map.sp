type Root {
    pub field n: Int;
    cases { case A; case B; }
}
type Child <: Root {
    cases {
        case X <: Root.A { pub field extra: Int; }
        case Y <: Root.B;
    }
}
type Seq[+A] {
    cases {
        case Done;
        case Add { pub field head: A; pub field tail: Seq[A]; }
    }
}
fn lift(seq: Seq[Child]) -> Seq[Root] { seq }
axiom static logical: Int;
static item = Child.X { n: 1, extra: logical };
static main = lift(Seq[Child].Add {
    head: item, tail: Seq[Child].Add { head: item, tail: Seq[Child].Done {} }
});
