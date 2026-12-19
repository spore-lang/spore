type Option[A: Type@<0>] {
    cases {
        case None;
        case Some { pub field value: A; }
    }
}
type Monad[F: [A: Type@<0>] -> Type@<0>] {
    pub field pure: (a: Type@<0>, x: a) -> F[a];
    pub field bind: (a: Type@<0>, b: Type@<0>, m: F[a], f: a -> F[b]) -> F[b];
    pub erased field left: (a: Type@<0>, b: Type@<0>, x: a, f: a -> F[b]) ->
        (bind(a, b, pure(a, x), f) ~= f(x));
    pub erased field right: (a: Type@<0>, m: F[a]) ->
        (bind(a, a, m, x => pure(a, x)) ~= m);
    pub erased field associative: (
        a: Type@<0>, b: Type@<0>, c: Type@<0>, m: F[a], f: a -> F[b], g: b -> F[c]
    ) -> (bind(b, c, bind(a, b, m, f), g) ~= bind(a, c, m, x => bind(b, c, f(x), g)));

    pub method map(a: Type@<0>, b: Type@<0>, f: a -> b, m: F[a]) -> F[b] {
        self.bind(a, b, m, x => self.pure(b, f(x)))
    }
}

fn some(a: Type@<0>, x: a) -> Option[a] { Option[a].Some { value: x } }
fn chain(a: Type@<0>, b: Type@<0>, m: Option[a], f: a -> Option[b]) -> Option[b] {
    match m {
        Option.None {} => Option[b].None {},
        Option.Some { value: let x } => f(x)
    }
}

static option: Monad[[a] => Option[a]] = Monad[[a] => Option[a]] {
    pure: some,
    bind: chain,
    left: (a, b, x, f) => refl(f(x)),
    right: (a, m) => match m {
        Option.None {} => refl(Option[a].None {}),
        Option.Some { value: let x } => refl(some(a, x))
    },
    associative: (a, b, c, m, f, g) => match m {
        Option.None {} => refl(Option[c].None {}),
        Option.Some { value: let x } => refl(chain(b, c, f(x), g))
    }
};

type Laws[F: [a: Type@<0>] -> Type@<0>, m: Monad[F]] {
    pub erased field identity: (a: Type@<0>) ->
        (((x: F[a]) => m.map(a, a, y => y, x)) ~= ((x: F[a]) => x));
    pub erased field composition: (a: Type@<0>, b: Type@<0>, c: Type@<0>, f: a -> b, g: b -> c) ->
        (((x: F[a]) => m.map(a, c, y => g(f(y)), x)) ~=
            ((x: F[a]) => m.map(b, c, g, m.map(a, b, f, x))));
}

static laws: Laws[[a] => Option[a], option] = Laws[[a] => Option[a], option] {
    identity: a => funext[Option[a], x => Option[a], x => option.map(a, a, y => y, x), x => x](
        x => option.right(a, x)
    ),
    composition: (a, b, c, f, g) => funext[
        Option[a], x => Option[c],
        x => option.map(a, c, y => g(f(y)), x),
        x => option.map(b, c, g, option.map(a, b, f, x))
    ](x => match x {
        Option.None {} => refl(Option[c].None {}),
        Option.Some { value: let n } => refl(some(c, g(f(n))))
    })
};

fn twice(x: Int) -> Int { x * 2 }
fn inc(x: Int) -> Int { x + 1 }
fn program(x: Option[Int]) -> Option[Int] { option.map(Int, Int, x => inc(twice(x)), x) }
static main = (program(some(Int, 20)), program(Option[Int].None {}));
