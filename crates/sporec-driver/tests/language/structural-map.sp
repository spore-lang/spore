type Root {
    pub field n: Int;
    cases { A; B; }
}
type Child <: Root {
    cases {
        X <: Root.A { pub field extra: Int; }
        Y <: Root.B;
    }
}
type Seq[+A] {
    cases {
        Done;
        Add { pub field head: A; pub field tail: Seq[A]; }
    }
}
fn lift(seq: Seq[Child]) -> Seq[Root] { seq }
axiom static logical: Int;
static item = Child.X { n: 1, extra: logical };
static main = lift(Seq[Child].Add {
    head: item, tail: Seq[Child].Add { head: item, tail: Seq[Child].Done {} }
});
