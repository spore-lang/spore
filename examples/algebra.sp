type Category {
    pub field Obj: Type@<1>;
    pub field Hom: (a: Obj, b: Obj) -> Type@<0>;
    pub field identity: (a: Obj) -> Hom(a, a);
    pub field compose: (a: Obj, b: Obj, c: Obj, f: Hom(a, b), g: Hom(b, c)) -> Hom(a, c);
    pub erased field left: (a: Obj, b: Obj, f: Hom(a, b)) ->
        (compose(a, a, b, identity(a), f) ~= f);
    pub erased field right: (a: Obj, b: Obj, f: Hom(a, b)) ->
        (compose(a, b, b, f, identity(b)) ~= f);
    pub erased field associative: (
        a: Obj, b: Obj, c: Obj, d: Obj, f: Hom(a, b), g: Hom(b, c), h: Hom(c, d)
    ) -> (compose(a, c, d, compose(a, b, c, f, g), h) ~= compose(a, b, d, f, compose(b, c, d, g, h)));
}

static small: Category = Category {
    Obj: Type@<0>,
    Hom: (a, b) => a -> b,
    identity: a => x => x,
    compose: (a, b, c, f, g) => x => g(f(x)),
    left: (a, b, f) => refl(f),
    right: (a, b, f) => refl(f),
    associative: (a, b, c, d, f, g, h) => refl(x => h(g(f(x))))
};

type Functor[C: Category, D: Category] {
    pub field obj: C.Obj -> D.Obj;
    pub field map: (a: C.Obj, b: C.Obj, f: C.Hom(a, b)) -> D.Hom(obj(a), obj(b));
    pub erased field preserve: (a: C.Obj) ->
        (map(a, a, C.identity(a)) ~= D.identity(obj(a)));
    pub erased field composition: (a: C.Obj, b: C.Obj, c: C.Obj, f: C.Hom(a, b), g: C.Hom(b, c)) ->
        (map(a, c, C.compose(a, b, c, f, g)) ~= D.compose(obj(a), obj(b), obj(c), map(a, b, f), map(b, c, g)));
}

static same: Functor[small, small] = Functor[small, small] {
    obj: t => t,
    map: (a, b, f) => f,
    preserve: a => refl(small.identity(a)),
    composition: (a, b, c, f, g) => refl(small.compose(a, b, c, f, g))
};

type Monoid[A: Type@<0>] {
    pub field unit: A;
    pub field join: (A, A) -> A;
    pub erased field left: (x: A) -> (join(unit, x) ~= x);
    pub erased field right: (x: A) -> (join(x, unit) ~= x);
    pub erased field associative: (x: A, y: A, z: A) -> (join(join(x, y), z) ~= join(x, join(y, z)));
}

fn endomorphisms(c: Category, a: c.Obj) -> Monoid[c.Hom(a, a)] {
    Monoid[c.Hom(a, a)] {
        unit: c.identity(a),
        join: (f, g) => c.compose(a, a, a, f, g),
        left: f => c.left(a, a, f),
        right: f => c.right(a, a, f),
        associative: (f, g, h) => c.associative(a, a, a, a, f, g, h)
    }
}

fn twice(n: Int) -> Int { n * 2 }
fn inc(n: Int) -> Int { n + 1 }
static composed = endomorphisms(small, Int).join(twice, inc);
static main = same.map(Int, Int, composed)(20);
