@doc.module("""
Experimental. Spore preloads these basic types, dependent eliminators, identity proofs and cubical paths.
Write `a ~= b` for `Id` and `a ~~ b` for `Path`.
""")

import numeric;

## Mathematical integers, including negative values.
pub primitive type Int {
    ## Embeds a natural number as a nonnegative integer.
    @doc.example("integer-signs#positive")
    pub primitive fn of_nat(n: Nat) -> Int;

    ## Constructs the integer `-(n + 1)`. Zero as input gives minus one.
    @doc.example("integer-signs#negative")
    pub primitive fn neg_succ(n: Nat) -> Int;

    ## Eliminates an integer into a dependent family. Each branch receives a natural number.
    @doc.example("integer-signs#negative_branch")
    pub primitive fn@<v> induct(
        C: Int -> Type@<v>,
        nonnegative: (n: Nat) -> C(Int.of_nat(n)),
        negative: (n: Nat) -> C(Int.neg_succ(n)),
        x: Int
    ) -> C(x);

    open fn next(n: Nat) -> Nat { Nat.Succ { previous: n } }

    open fn difference(a: Nat, b: Nat) -> Int {
        Nat.induct(
            _ => Nat -> Int,
            Int.of_nat,
            (k, previous) => n => match n {
                Nat.Zero {} => Int.neg_succ(k),
                Nat.Succ { previous: let m } => previous(m)
            },
            b
        )(a)
    }

    ## Adds two mathematical integers without fixed-width overflow.
    @doc.example("integer-signs#cross_zero")
    pub open fn add(x: Int, y: Int) -> Int {
        Int.induct(
            _ => Int,
            a => Int.induct(
                _ => Int,
                b => Int.of_nat(Nat.plus(a, b)),
                b => Int.difference(a, Int.next(b)),
                y
            ),
            a => Int.induct(
                _ => Int,
                b => Int.difference(b, Int.next(a)),
                b => Int.neg_succ(Int.next(Nat.plus(a, b))),
                y
            ),
            x
        )
    }

    ## Returns the additive inverse of an integer.
    @doc.example("operator-values#opposite")
    pub open fn negate(x: Int) -> Int {
        Int.induct(
            _ => Int,
            n => match n {
                Nat.Zero {} => 0,
                Nat.Succ { previous: let k } => Int.neg_succ(k)
            },
            k => Int.of_nat(Int.next(k)),
            x
        )
    }

    ## Subtracts the second integer from the first.
    @doc.example("operator-values#difference")
    pub open fn subtract(x: Int, y: Int) -> Int { Int.add(x, Int.negate(y)) }

    open fn multiple(n: Nat, y: Int) -> Int {
        Nat.induct(_ => Int, 0, (_, total) => Int.add(total, y), n)
    }

    ## Multiplies two mathematical integers without fixed-width overflow.
    @doc.example("operator-values#product")
    pub open fn multiply(x: Int, y: Int) -> Int {
        Int.induct(
            _ => Int,
            n => Int.multiple(n, y),
            k => Int.negate(Int.multiple(Int.next(k), y)),
            x
        )
    }

    ## Tests whether the first integer is less than or equal to the second.
    @doc.example("integer-signs#negative_order")
    pub open fn le(x: Int, y: Int) -> Bool {
        Int.induct(
            _ => Bool,
            a => Int.induct(_ => Bool, b => Nat.le(a, b), _ => false, y),
            a => Int.induct(_ => Bool, _ => true, b => Nat.le(b, a), y),
            x
        )
    }

    open fn invert(b: Bool) -> Bool { if b { false } else { true } }

    ## Tests strict integer order.
    @doc.example("integer-signs#strict_order")
    pub open fn lt(x: Int, y: Int) -> Bool { Int.invert(Int.le(y, x)) }

    ## Tests whether the first integer is greater than or equal to the second.
    @doc.example("integer-signs#nonnegative")
    pub open fn ge(x: Int, y: Int) -> Bool { Int.le(y, x) }

    ## Tests whether the first integer is greater than the second.
    @doc.example("integer-signs#greater")
    pub open fn gt(x: Int, y: Int) -> Bool { Int.lt(y, x) }

    ## Tests integer equality.
    @doc.example("operator-values#integer_equal")
    pub open fn same(x: Int, y: Int) -> Bool { if Int.le(x, y) { Int.le(y, x) } else { false } }

    fn when_unit(b: Bool, erased h: when (b)) -> when (b) {
        Bool.induct(
            t => (erased _: when (t)) -> when (t),
            (erased bad) => match bad {},
            (erased _) => (),
            b
        )(h)
    }

    ## Proves that incrementing a nonnegative integer preserves its lower bound.
    @doc.example("byte-successor#last")
    pub fn succ_nonneg(x: Int, erased h: when (x >= 0)) -> when (x + 1 >= 0) {
        Int.induct(
            a => (erased _: when (a >= 0)) -> when (a + 1 >= 0),
            _ => (erased _) => (),
            _ => (erased bad) => match bad {},
            x
        )(h)
    }

    fn Shift(x: Int, y: Int) -> Type@<0> {
        (erased _: when (x < y)) -> when (x + 1 < y + 1)
    }

    ## Shifts both sides of a strict bound by one, including across zero.
    @doc.example("byte-successor#last")
    pub fn succ_lt_succ(x: Int, y: Int, erased h: when (x < y)) -> when (x + 1 < y + 1) {
        Int.induct(
            a => Int.Shift(a, y),
            n => Int.induct(
                b => Int.Shift(Int.of_nat(n), b),
                m => (erased p) => Int.when_unit(Int.invert(Nat.le(m, n)), p),
                _ => (erased bad) => match bad {},
                y
            ),
            n => match n {
                Nat.Zero {} => Int.induct(
                    b => Int.Shift(Int.neg_succ(Nat.Zero {}), b),
                    _ => (erased _) => (),
                    _ => (erased bad) => match bad {},
                    y
                ),
                Nat.Succ { previous: let a } => Int.induct(
                    b => Int.Shift(Int.neg_succ(Int.next(a)), b),
                    _ => (erased _) => (),
                    m => match m {
                        Nat.Zero {} => (erased _) => (),
                        Nat.Succ { previous: let k } => (erased p) =>
                            Int.when_unit(Int.invert(Nat.le(a, k)), p)
                    },
                    y
                )
            },
            x
        )(h)
    }

    fn NatStep(a: Nat, b: Nat) -> Type@<0> {
        (erased _: when (Int.invert(Nat.le(b, a)))) -> when (Nat.le(Int.next(a), b))
    }

    fn nat_step(a: Nat, b: Nat) -> Int.NatStep(a, b) {
        Nat.induct(
            m => (n: Nat) -> Int.NatStep(m, n),
            n => match n {
                Nat.Zero {} => (erased bad) => match bad {},
                Nat.Succ { ... } => (erased _) => ()
            },
            (_, previous) => n => match n {
                Nat.Zero {} => (erased bad) => match bad {},
                Nat.Succ { previous: let k } => previous(k)
            },
            a
        )(b)
    }

    fn Step(x: Int, y: Int) -> Type@<0> {
        (erased _: when (x < y)) -> when (x + 1 <= y)
    }

    ## Converts a strict bound to an inclusive bound on the successor.
    @doc.example("byte-successor#endpoint")
    pub fn add_one_le_of_lt(x: Int, y: Int, erased h: when (x < y)) -> when (x + 1 <= y) {
        Int.induct(
            a => Int.Step(a, y),
            n => Int.induct(
                b => Int.Step(Int.of_nat(n), b),
                m => Int.nat_step(n, m),
                _ => (erased bad) => match bad {},
                y
            ),
            n => match n {
                Nat.Zero {} => Int.induct(
                    b => Int.Step(Int.neg_succ(Nat.Zero {}), b),
                    _ => (erased _) => (),
                    _ => (erased bad) => match bad {},
                    y
                ),
                Nat.Succ { previous: let a } => Int.induct(
                    b => Int.Step(Int.neg_succ(Int.next(a)), b),
                    _ => (erased _) => (),
                    m => Int.nat_step(m, Int.next(a)),
                    y
                )
            },
            x
        )(h)
    }

    ## Returns `false` for zero and `true` for every other integer.
    @doc.example("integer-division#fallback")
    pub open fn is_nonzero(x: Int) -> Bool {
        if 0 = x { false } else { true }
    }

    ## An integer with evidence that `Int.is_nonzero` holds.
    @doc.example("integer-division#checked")
    pub open static NonZero: Type@<0> = Int when Int.is_nonzero(self);

    ## Returns the Euclidean quotient of `x` by `y` with a nonnegative remainder.
    @doc.example("integer-division#negative_quotient")
    pub primitive fn divide(x: Int, y: Int.NonZero) -> Int;

    ## Returns the Euclidean remainder of `x` by `y`, from zero up to but excluding the absolute value of `y`.
    @doc.example("integer-division#negative_remainder")
    pub primitive fn remainder(x: Int, y: Int.NonZero) -> Int;

    ## Proves that a positive integer is nonzero. Use the result explicitly when dividing.
    pub fn nonzero_of_pos(x: Int, erased h: when (x > 0)) -> when (Int.is_nonzero(x)) {
        if 0 = x { match h {} } else { _ }
    }

    ## Checks the Euclidean equation and both remainder bounds for this dividend and nonzero divisor.
    pub fn division_valid(x: Int, d: Int.NonZero) -> Bool {
        if (x == d.value * (x / d) + x % d,
            x % d >= 0,
            x % d < (if d.value < 0 { -d.value } else { d.value })) {
                true
            } else {
                false
            }
    }

    ## Extracts the equation from evidence of a successful division check.
    pub fn division_equation(
        x: Int, d: Int.NonZero, erased h: when (Int.division_valid(x, d))
    ) -> when (x == d.value * (x / d) + x % d) { _ }

    ## Extracts the nonnegative lower bound and strict upper bound on the remainder.
    pub fn remainder_bounds(
        x: Int, d: Int.NonZero, erased h: when (Int.division_valid(x, d))
    ) -> when (x % d >= 0, x % d < (if d.value < 0 { -d.value } else { d.value })) { _ }

    ## Returns the nonnegative magnitude of an integer.
    pub open fn abs(x: Int) -> Int {
        if Int.lt(x, 0) { Int.negate(x) } else { x }
    }

    ## Converts a nonnegative integer to `Nat`, returning `None` for negative values.
    pub open fn to_nat(x: Int) -> Option[Nat] {
        Int.induct(
            _ => Option[Nat],
            n => Option[Nat].Some { value: n },
            _ => Option[Nat].None {},
            x
        )
    }
}

## Exact rational numbers in canonical reduced form (`denominator > 0`).
pub primitive type Rat {
    ## Embeds an integer as an exact rational with denominator `1`.
    pub primitive fn of_int(n: Int) -> Rat;

    ## Constructs the reduced rational `num / den` for a nonzero integer denominator.
    pub primitive fn of_pair(num: Int, den: Int.NonZero) -> Rat;

    ## Returns the signed canonical numerator (`0` for zero).
    pub primitive fn numerator(x: Rat) -> Int;

    ## Returns the strictly positive canonical denominator (`1` for zero).
    pub primitive fn denominator(x: Rat) -> Int;

    ## Adds two exact rationals.
    pub primitive fn add(x: Rat, y: Rat) -> Rat;

    ## Returns the additive inverse of an exact rational.
    pub primitive fn negate(x: Rat) -> Rat;

    ## Subtracts the second exact rational from the first.
    pub primitive fn subtract(x: Rat, y: Rat) -> Rat;

    ## Multiplies two exact rationals.
    pub primitive fn multiply(x: Rat, y: Rat) -> Rat;

    ## Tests whether the first rational is less than or equal to the second.
    pub primitive fn le(x: Rat, y: Rat) -> Bool;

    ## Tests strict rational order.
    pub open fn lt(x: Rat, y: Rat) -> Bool {
        if Rat.le(y, x) { false } else { true }
    }

    ## Tests whether the first rational is greater than or equal to the second.
    pub open fn ge(x: Rat, y: Rat) -> Bool { Rat.le(y, x) }

    ## Tests whether the first rational is greater than the second.
    pub open fn gt(x: Rat, y: Rat) -> Bool { Rat.lt(y, x) }

    ## Tests canonical rational equality.
    pub primitive fn same(x: Rat, y: Rat) -> Bool;

    ## Returns `false` for zero and `true` for every other rational.
    pub open fn is_nonzero(x: Rat) -> Bool {
        if Rat.same(0.0, x) { false } else { true }
    }

    ## A rational with evidence that `Rat.is_nonzero` holds.
    pub open static NonZero: Type@<0> = Rat when Rat.is_nonzero(self);

    ## Divides two exact rationals using a nonzero divisor.
    pub primitive fn divide(x: Rat, y: Rat.NonZero) -> Rat;

    ## Rounds toward negative infinity to the greatest integer not exceeding `x`.
    pub primitive fn floor(x: Rat) -> Int;

    ## Rounds toward positive infinity to the least integer not less than `x`.
    pub primitive fn ceil(x: Rat) -> Int;

    ## Truncates toward zero to the nearest integer between `0` and `x`.
    pub primitive fn trunc(x: Rat) -> Int;
}

## An 8-bit unsigned machine byte (`numeric.U8`). Host byte channels carry `List[Byte]`.
pub open static Byte: Type@<0> = numeric.U8;

## A Unicode scalar value (`0x0000..=0xD7FF` or `0xE000..=0x10FFFF`).
pub primitive type Scalar {
    ## Returns the Unicode scalar code point as a mathematical integer.
    pub primitive fn to_int(c: Scalar) -> Int;

    ## Returns the Unicode scalar code point as an unsigned 32-bit machine integer.
    pub primitive fn to_u32(c: Scalar) -> numeric.U32;

    ## Converts an integer to `Scalar` when it is a valid Unicode scalar value.
    pub primitive fn try_from_int(n: Int) -> Option[Scalar];

    ## Converts a `U32` to `Scalar` when it is a valid Unicode scalar value.
    pub primitive fn try_from_u32(n: numeric.U32) -> Option[Scalar];

    ## Tests equality of two Unicode scalar values.
    pub primitive fn same(x: Scalar, y: Scalar) -> Bool;

    ## Tests code-point order `x <= y`.
    pub primitive fn le(x: Scalar, y: Scalar) -> Bool;

    ## Tests strict code-point order `x < y`.
    pub open fn lt(x: Scalar, y: Scalar) -> Bool {
        if Scalar.le(y, x) { false } else { true }
    }

    ## Tests code-point order `x >= y`.
    pub open fn ge(x: Scalar, y: Scalar) -> Bool { Scalar.le(y, x) }

    ## Tests strict code-point order `x > y`.
    pub open fn gt(x: Scalar, y: Scalar) -> Bool { Scalar.lt(y, x) }
}

## Unicode strings.
pub primitive type Str {
    ## Tests equality of Unicode scalar sequences without normalization.
    @doc.example("operator-values#text_equal")
    pub primitive fn same(x: Str, y: Str) -> Bool;

    ## Returns the Unicode scalar values in order, preserving NUL and combining characters.
    @doc.example("scalar-utf8#middle")
    pub primitive fn scalars(text: Str) -> List[Scalar];

    ## Constructs a Unicode string from an ordered list of Unicode scalar values without normalization.
    pub primitive fn from_scalars(xs: List[Scalar]) -> Str;
}

## An opaque reference issued by a host. Each operation checks its owner, generation and liveness.
pub primitive type HostHandle {}

## Reports whether the host admitted an operation on a resource.
pub type HandleResult[A: Type] {
    cases {
        ## The operation held a valid lease and returned a value.
        Ok {
            ## The result of the admitted operation.
            pub field value: A;
        }
        ## The handle belongs to another table or its resource is closing, closed or replaced.
        StaleHandle;
    }
}

## The type of the empty tuple. Its only value is `()`.
pub type Unit {
    ## Performs dependent induction on a unit value by returning the base case supplied for `()`.
    @doc.example("builtin-mltt-computation#from_unit")
    pub open fn@<v> induct(C: Unit -> Type@<v>, at_unit: C(()), x: Unit) -> C(x) {
        at_unit
    }
}

## A type with no constructors. An empty match on an inhabitant yields a term of any target type.
pub type Empty {
    cases {}

    ## Eliminates `x: Empty` into `C(x)` without requiring any constructor branches.
    @doc.example("builtin-mltt")
    pub open fn@<v> induct(C: Empty -> Type@<v>, x: Empty) -> C(x) {
        match x {}
    }
}

## Pairs a value with erased evidence that it satisfies the type family `P`.
pub type@<u, v> Refined[A: Type@<u>, P: A -> Type@<v>] {
    ## The underlying value of the refined record. Projection to the base type returns this value.
    pub field value: A;
    ## Erased evidence for the stored value, of type `P(value)`.
    pub erased field valid: P(value);

    refines value;
}

## An optional value that is either `None` or `Some` carrying a payload of type `A`.
pub type@<u> Option[A: Type@<u>] {
    cases {
        ## Represents the absence of a value.
        None;
        ## Wraps a present value of type `A`.
        Some {
            ## The payload value carried when present.
            pub field value: A;
        }
    }

    ## Eliminates an optional value into a dependent motive `C`.
    pub open fn@<i, v> induct[X: Type@<i>](
        C: Option[X] -> Type@<v>,
        at_none: C(Option[X].None {}),
        at_some: (x: X) -> C(Option[X].Some { value: x }),
        opt: Option[X]
    ) -> C(opt) {
        match opt {
            Option[X].None {} => at_none,
            Option[X].Some { value: let x } => at_some(x)
        }
    }
}

## Holds a value from one of two types. The branch determines the type of the payload.
pub type@<u, v> Either[A: Type@<u>, B: Type@<v>] {
    cases {
        ## Constructs the left branch with a value of type A.
        Left {
            ## The value of type A carried by the left branch.
            pub field value: A;
        }
        ## Constructs the right branch with a value of type B.
        Right {
            ## The value of type B carried by the right branch.
            pub field value: B;
        }
    }

    ## Passes the payload to `at_left` or `at_right` according to the branch of the sum.
    @doc.example("builtin-mltt-computation#from_left")
    @doc.example("builtin-mltt-computation#from_right")
    pub open fn@<i, j, w> induct[X: Type@<i>, Y: Type@<j>](
        C: Either[X, Y] -> Type@<w>,
        at_left: (x: X) -> C(Either[X, Y].Left { value: x }),
        at_right: (y: Y) -> C(Either[X, Y].Right { value: y }),
        s: Either[X, Y]
    ) -> C(s) {
        match s {
            Either[X, Y].Left { value: let x } => at_left(x),
            Either[X, Y].Right { value: let y } => at_right(y)
        }
    }
}

## A type with two branches, true and false. In a condition, the default pattern is `Bool.True {}`.
pub type Bool {
    cases {
        ## Constructs the false Boolean value. A condition on this branch always fails.
        False;
        ## Constructs the true Boolean value. A Boolean condition succeeds on this branch.
        True;
    }
    match Bool.True {};

    @doc("""
    Returns `at_false` for `false` and `at_true` for `true`.
    The result type may depend on the input Boolean.
    """)
    @doc.example("builtin-mltt-computation#from_false")
    @doc.example("builtin-mltt-computation#from_true")
    pub open fn@<v> induct(C: Bool -> Type@<v>, at_false: C(false), at_true: C(true), b: Bool) -> C(b) {
        match b { Bool.False {} => at_false, Bool.True {} => at_true }
    }
}
## The preloaded value `Bool.False {}`.
pub open static false: Bool = Bool.False {};
## The preloaded value `Bool.True {}`.
pub open static true: Bool = Bool.True {};

## A runtime mutable cell holding one acyclic value of type `A`. Operations on `Ref` require the runtime arrow `~>`.
## Non-erased fields of `A` must not contain `Ref`, function arrows, or paths.
@doc.example("ref-basic#isolated")
pub primitive type@<u> Ref[A: Type@<u>] {
    ## Allocates a fresh mutable cell initialized with `initial`.
    @doc.example("ref-basic#isolated")
    pub primitive fn@<v> new[T: Type@<v>](initial: T) ~> Ref[T];

    ## Reads the current value stored in `cell`.
    @doc.example("ref-basic#alias")
    pub primitive fn@<v> get[T: Type@<v>](cell: Ref[T]) ~> T;

    ## Replaces the value stored in `cell` with `value`.
    @doc.example("ref-basic#alias")
    pub primitive fn@<v> set[T: Type@<v>](cell: Ref[T], value: T) ~> Unit;
}

## A fixed-length mutable byte buffer. Aliases share writes. Snapshots remain immutable.
pub primitive type ByteBuffer {
    ## Allocates a fresh zero-filled buffer. Returns `None` for an invalid length or failed reservation.
    pub primitive fn new(length: Int) ~> Option[ByteBuffer];

    ## Returns the number of bytes in the buffer.
    pub primitive fn length(buffer: ByteBuffer) ~> Int;

    ## Reads one byte at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u8(buffer: ByteBuffer, offset: Int) ~> Option[Byte];

    ## Writes one byte at `offset`. Returns `false` without changes when out of bounds.
    pub primitive fn write_u8(buffer: ByteBuffer, offset: Int, value: Byte) ~> Bool;

    ## Copies all bytes starting at offset. Returns `false` without changes on failure.
    pub primitive fn write(buffer: ByteBuffer, offset: Int, bytes: List[Byte]) ~> Bool;

    ## Reads a little-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u16_le(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U16];

    ## Writes a little-endian unsigned 16-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u16_le(buffer: ByteBuffer, offset: Int, value: numeric.U16) ~> Bool;

    ## Reads a big-endian unsigned 16-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u16_be(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U16];

    ## Writes a big-endian unsigned 16-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u16_be(buffer: ByteBuffer, offset: Int, value: numeric.U16) ~> Bool;

    ## Reads a little-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u32_le(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U32];

    ## Writes a little-endian unsigned 32-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u32_le(buffer: ByteBuffer, offset: Int, value: numeric.U32) ~> Bool;

    ## Reads a big-endian unsigned 32-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u32_be(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U32];

    ## Writes a big-endian unsigned 32-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u32_be(buffer: ByteBuffer, offset: Int, value: numeric.U32) ~> Bool;

    ## Reads a little-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u64_le(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U64];

    ## Writes a little-endian unsigned 64-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u64_le(buffer: ByteBuffer, offset: Int, value: numeric.U64) ~> Bool;

    ## Reads a big-endian unsigned 64-bit integer at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_u64_be(buffer: ByteBuffer, offset: Int) ~> Option[numeric.U64];

    ## Writes a big-endian unsigned 64-bit integer at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_u64_be(buffer: ByteBuffer, offset: Int, value: numeric.U64) ~> Bool;

    ## Reads a little-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_f32_le(buffer: ByteBuffer, offset: Int) ~> Option[numeric.F32];

    ## Writes a little-endian IEEE 754 binary32 at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_f32_le(buffer: ByteBuffer, offset: Int, value: numeric.F32) ~> Bool;

    ## Reads a big-endian IEEE 754 binary32 at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_f32_be(buffer: ByteBuffer, offset: Int) ~> Option[numeric.F32];

    ## Writes a big-endian IEEE 754 binary32 at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_f32_be(buffer: ByteBuffer, offset: Int, value: numeric.F32) ~> Bool;

    ## Reads a little-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_f64_le(buffer: ByteBuffer, offset: Int) ~> Option[numeric.F64];

    ## Writes a little-endian IEEE 754 binary64 at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_f64_le(buffer: ByteBuffer, offset: Int, value: numeric.F64) ~> Bool;

    ## Reads a big-endian IEEE 754 binary64 at `offset`. Returns `None` when out of bounds.
    pub primitive fn read_f64_be(buffer: ByteBuffer, offset: Int) ~> Option[numeric.F64];

    ## Writes a big-endian IEEE 754 binary64 at `offset`. Failure leaves the buffer unchanged.
    pub primitive fn write_f64_be(buffer: ByteBuffer, offset: Int, value: numeric.F64) ~> Bool;

    ## Captures exactly `length` bytes starting at `offset`. Returns `None` on failure.
    pub primitive fn snapshot(buffer: ByteBuffer, offset: Int, length: Int) ~> Option[List[Byte]];
}

## Natural numbers generated by zero and successor.
pub type Nat {
    cases {
        ## Zero, the starting point for induction on natural numbers.
        Zero;
        ## Constructs the successor of a natural number.
        Succ {
            ## The predecessor. The induction hypothesis applies to this number.
            pub field previous: Nat;
        }
    }

    @doc("""
    Returns `zero` at zero. At a successor, passes the predecessor and its induction result to `step`.

    In `step(k, ih)`, `k` is the predecessor and `ih` has type `C(k)`.
    For example, starting at 2 and adding 3 per successor gives 8 after two successors.
    """)
    @doc.example("builtin-mltt-computation#from_nat")
    pub open fn@<v> induct(
        C: Nat -> Type@<v>, zero: C(Nat.Zero {}),
        step: (n: Nat, ih: C(n)) -> C(Nat.Succ { previous: n }), n: Nat
    ) -> C(n) {
        match n {
            Nat.Zero {} => zero,
            Nat.Succ { previous: let k } => step(k, Nat.induct(C, zero, step, k))
        }
    }

    ## Adds two natural numbers by induction on the second argument.
    @doc.example("operator-values#two")
    pub open fn plus(a: Nat, b: Nat) -> Nat {
        Nat.induct(_ => Nat, a, (_, sum) => Nat.Succ { previous: sum }, b)
    }

    ## Multiplies two natural numbers by repeated addition.
    @doc.example("operator-values#four")
    pub open fn multiply(a: Nat, b: Nat) -> Nat {
        Nat.induct(_ => Nat, Nat.Zero {}, (_, total) => Nat.plus(total, a), b)
    }

    ## Tests whether the first natural number is less than or equal to the second.
    @doc.example("operator-values#natural_le")
    pub open fn le(a: Nat, b: Nat) -> Bool {
        Nat.induct(
            _ => Nat -> Bool,
            _ => true,
            (_, previous) => n => match n {
                Nat.Zero {} => false,
                Nat.Succ { previous: let k } => previous(k)
            },
            a
        )(b)
    }

    ## Tests strict order on natural numbers.
    @doc.example("operator-values#natural_lt")
    pub open fn lt(a: Nat, b: Nat) -> Bool { if Nat.le(b, a) { false } else { true } }

    ## Tests whether the first natural number is greater than or equal to the second.
    @doc.example("operator-values#natural_ge")
    pub open fn ge(a: Nat, b: Nat) -> Bool { Nat.le(b, a) }

    ## Tests whether the first natural number is greater than the second.
    @doc.example("operator-values#natural_gt")
    pub open fn gt(a: Nat, b: Nat) -> Bool { Nat.lt(b, a) }

    ## Tests equality of natural numbers.
    @doc.example("operator-values#natural_equal")
    pub open fn same(a: Nat, b: Nat) -> Bool { if Nat.le(a, b) { Nat.le(b, a) } else { false } }
}

## A finite list of elements of the same type. List literals construct values of this type.
@doc.example("list-literal-values#words")
@doc.example("list-literal-unconstrained")
pub type@<u> List[A: Type@<u>] {
    cases {
        ## Constructs the empty list.
        Empty;
        ## Prepends one element to an existing list.
        Item {
            ## The first element of the list.
            pub field value: A;
            ## The list that remains after removing the first element.
            pub field rest: List[A];
        }
    }

    @doc("""
    Returns `empty` for the empty list.
    For a nonempty list, passes the head, the original tail and the induction result for that tail to `item`.

    Here `tail` is the remaining list and `ih` is its recursive result.
    A fold can ignore `tail`.
    To compute the length, add one to the recursive result at each step.

    ```spore
    fn length(xs: List[Int]) -> Int {
        List.induct[Int](_ => Int, 0, (_, _, ih) => 1 + ih, xs)
    }
    ```
    """)
    @doc.example("builtin-mltt-computation#from_items")
    @doc.example("builtin-mltt-computation#empty_head")
    @doc.example("builtin-mltt-computation#first_head")
    pub open fn@<i, v> induct[X: Type@<i>](
        C: List[X] -> Type@<v>, empty: C(List[X].Empty {}),
        item: (x: X, tail: List[X], ih: C(tail)) -> C(List[X].Item { value: x, rest: tail }),
        xs: List[X]
    ) -> C(xs) {
        match xs {
            List[X].Empty {} => empty,
            List[X].Item { value: let x, rest: let tail } =>
                item(x, tail, List.induct[X](C, empty, item, tail))
        }
    }

    ## Compatibility alias for packages pinned before the rename.
    @deprecated("Use `List.induct` instead.")
    pub open static@<i, v> inductor = List.induct@<i, v>;

    @doc("""
    Threads `initial` through the list from left to right. Each `step` takes the current state first.
    An empty list returns the initial state unchanged.

    ```spore
    fn digit(n: Int, x: Int) -> Int { 10 * n + x }
    static number: List.fold_left[Int, Int](digit, 0, [1, 2, 3]) ~= 123 = refl(123);
    ```
    """)
    pub open fn@<i, v> fold_left[X: Type@<i>, S: Type@<v>](
        step: (S, X) -> S, initial: S, xs: List[X]
    ) -> S {
        # Reduce the incoming state even when the next chunk is still unknown.
        let state = initial;
        match xs {
            List[X].Empty {} => state,
            List[X].Item { value: let x, rest: let tail } =>
                List.fold_left[X, S](step, step(state, x), tail)
        }
    }

    ## Combines each element with the result for its tail. For `[x, y]` this gives `step(x, step(y, initial))`.
    pub open fn@<i, v> fold_right[X: Type@<i>, S: Type@<v>](
        step: (X, S) -> S, initial: S, xs: List[X]
    ) -> S {
        List.induct[X](_ => S, initial, (x, _, rest) => step(x, rest), xs)
    }

    ## Applies the pure function `step` to each element of `xs` and returns the results in input order.
    @doc.example("list-map#sizes")
    @doc.example("list-map#empty")
    pub open fn@<i, v> map[X: Type@<i>, Y: Type@<v>](step: X -> Y, xs: List[X]) -> List[Y] {
        List.fold_right[X, List[Y]]((x, tail) => List[Y].Item { value: step(x), rest: tail }, [], xs)
    }

    ## Returns the same results as `List.map` and permits parallel evaluation of independent elements.
    ## Native builds may use up to eight workers for closed functions from `List[Byte]` to `List[Byte]`.
    ## Use this for substantial work per chunk. Small batches and unsupported representations run sequentially.
    @doc.example("list-map#lengths")
    pub open fn@<i, v> parallel_map[X: Type@<i>, Y: Type@<v>](step: X -> Y, xs: List[X]) -> List[Y] {
        List.map[X, Y](step, xs)
    }

    ## Returns the elements of `xs` followed by those of `ys`, preserving the order of both lists.
    pub open fn@<i> append[X: Type@<i>](xs: List[X], ys: List[X]) -> List[X] {
        List.fold_right[X, List[X]]((x, rest) => List[X].Item { value: x, rest: rest }, ys, xs)
    }

    ## Proves that folding over `List.append(xs, ys)` is the same as passing the final state for `xs` into the fold over `ys`.
    pub fn@<i, v> fold_left_append[X: Type@<i>, S: Type@<v>](
        step: (S, X) -> S, initial: S, xs: List[X], ys: List[X]
    ) -> (
        List.fold_left[X, S](step, initial, List.append[X](xs, ys)) ~=
            List.fold_left[X, S](step, List.fold_left[X, S](step, initial, xs), ys)
    ) {
        match xs {
            List[X].Empty {} => refl(List.fold_left[X, S](step, initial, ys)),
            List[X].Item { value: let x, rest: let tail } =>
                List.fold_left_append[X, S](step, step(initial, x), tail, ys)
        }
    }

    ## Counts the elements in `xs`. The empty list has length zero.
    pub open fn@<i> length[X: Type@<i>](xs: List[X]) -> Int {
        List.fold_left[X, Int]((n, _) => n + 1, 0, xs)
    }

    ## Tests elements from left to right, stopping at the first failure. Returns `true` for an empty list.
    pub open fn@<i> every[X: Type@<i>](xs: List[X], test: X -> Bool) -> Bool {
        match xs {
            List[X].Empty {} => true,
            List[X].Item { value: let x, rest: let tail } =>
                if test(x) { List.every[X](tail, test) } else { false }
        }
    }

    # The stack holds one sorted run for each set bit of the input count,
    # newest first. Only adjacent runs of equal size are combined on insertion.
    type@<i> Run[X: Type@<i>] {
        field size: Int;
        field items: List[X];
    }

    open fn@<i> reverse_onto[X: Type@<i>](rev: List[X], tail: List[X]) -> List[X] {
        List.fold_left[X, List[X]]((rest, x) => List[X].Item { value: x, rest: rest }, tail, rev)
    }

    # The left run came first. Take from the right only when it strictly precedes the left.
    open fn@<i> merge[X: Type@<i>](
        left: List[X], right: List[X], rev: List[X], less: (X, X) -> Bool
    ) -> List[X] {
        match (left, right) {
            (List.Empty {}, _) => List.reverse_onto[X](rev, right),
            (_, List.Empty {}) => List.reverse_onto[X](rev, left),
            (List.Item { value: let x, rest: let xs }, List.Item { value: let y, rest: let ys }) =>
                if less(y, x) {
                    List.merge[X](left, ys, List[X].Item { value: y, rest: rev }, less)
                } else { List.merge[X](xs, right, List[X].Item { value: x, rest: rev }, less) },
        }
    }

    open fn@<i> push_run[X: Type@<i>](
        stack: List[List.Run[X]], run: List.Run[X], less: (X, X) -> Bool
    ) -> List[List.Run[X]] {
        match stack {
            List.Item { value: let older, rest: let tail } when older.size == run.size =>
                List.push_run[X](tail, List.Run[X] {
                    size: run.size * 2, items: List.merge[X](older.items, run.items, [], less)
                }, less),
            _ => List[List.Run[X]].Item { value: run, rest: stack },
        }
    }

    @doc("""
    Stably sorts `xs` using a strict weak order. Pass `less(a, b)` that returns
    `true` when `a` belongs before `b`. Elements that compare neither way keep
    their input order. Sorting takes O(n log n) comparisons in the worst case.
    """)
    @doc.example("list-sort-by#order")
    pub open fn@<i> sort_by[X: Type@<i>](xs: List[X], less: (X, X) -> Bool) -> List[X] {
        let runs = List.fold_left[X, List[List.Run[X]]](
            (stack, x) => List.push_run[X](stack, List.Run[X] { size: 1, items: [x] }, less),
            [],
            xs
        );
        List.fold_left[List.Run[X], List[X]](
            (newer, older) => List.merge[X](older.items, newer, [], less), [], runs
        )
    }
}

## An immutable sequence with zero-based indexing. Use `Array.from_list` to build one from a list literal.
pub type@<u> Array[A: Type@<u>] {
    ## Number of elements, including duplicates.
    pub field length: Int;
    ## Returns the element at `index`, or `fallback` for a negative or out-of-range index.
    pub field get_or: (index: Int, fallback: A) -> A;

    ## Preserves input order. Native code and the interpreter build an index once for constant-time reads.
    pub open fn@<i> from_list[X: Type@<i>](xs: List[X]) -> Array[X] {
        Array[X] { length: List.length[X](xs), get_or: Array.index[X](xs) }
    }

    open fn@<i> index[X: Type@<i>](xs: List[X]) -> ((Int, X) -> X) {
        (i, fallback) => Array.lookup[X](xs, i, fallback)
    }

    open fn@<i> lookup[X: Type@<i>](xs: List[X], index: Int, fallback: X) -> X {
        match xs {
            List.Empty {} => fallback,
            List.Item { value: let x, rest: let rest } =>
                if index == 0 { x } else { Array.lookup[X](rest, index - 1, fallback) },
        }
    }
}

## A well-founded tree. The label `a` determines the indices `B(a)` of its children.
## For example, `Empty` gives a leaf, while `Bool` gives a node with two children.
pub type@<u, v> WellFoundedTree[A: Type@<u>, B: A -> Type@<v>] {
    cases {
        ## Constructs a node from a label and all its immediate subtrees.
        Node {
            ## The node label, which determines the type of subtree indices.
            pub field label: A;
            ## Looks up an immediate subtree by its index.
            pub field children: B(label) -> WellFoundedTree[A, B];
        }
    }

    @doc("""
    Applies `step` to each node.
    The step receives the label, the subtree function and a function giving the induction result at each subtree index.
    """)
    @doc.example("builtin-mltt-computation#from_tree")
    pub open fn@<i, j, w> induct[X: Type@<i>, Y: X -> Type@<j>](
        C: WellFoundedTree[X, Y] -> Type@<w>,
        step: (label: X, children: Y(label) -> WellFoundedTree[X, Y], ih: (index: Y(label)) -> C(children(index)))
            -> C(WellFoundedTree[X, Y].Node { label: label, children: children }),
        tree: WellFoundedTree[X, Y]
    ) -> C(tree) {
        match tree {
            WellFoundedTree[X, Y].Node { label: let a, children: let branches } =>
                step(a, branches, index => WellFoundedTree.induct[X, Y](C, step, branches(index)))
        }
    }
}

@doc("""
The identity type from a to b in A, written `a ~= b`.
Its Kan structure allows transport along paths while `Id.induct` computes definitionally at reflexivity.
""")
@doc.example("id-record-construction")
pub primitive type@<k> Id[T: Type@<k>, x: T, y: T] {
    @doc("""
    Proves that a is identical to itself.
    Reflexivity also applies when the endpoints are definitionally equal.

    ```spore
    static witness: 1 ~= 1 = Id.refl(1);
    ```
    """)
    @doc.example("builtin-preloaded-names")
    @doc.example("false-reflexivity")
    pub primitive fn@<u> refl[A: Type@<u>](a: A) -> Id[A, a, a];

    @doc("""
    Performs dependent induction on an identity proof.
    For `Id.refl(a)`, the result reduces definitionally to `base`.

    Fix the starting point `a` and let the endpoint `x` vary together with the witness.
    A motive defined only on loops cannot be passed directly.
    Use `builtin.Id.transport` when only the endpoint matters.
    """)
    @doc.example("builtin-mltt-computation#from_id")
    @doc.example("identity-path-bridges")
    @doc.example("id-fixed-endpoint-motive")
    pub primitive fn@<u, v> induct[A: Type@<u>, a: A, b: A](
        motive[x: A]: (witness: Id[A, a, x]) -> Type@<v>,
        base: motive(Id.refl(a)), proof: Id[A, a, b]
    ) -> motive(proof);

    @doc("""
    Transports a value of `F(a)` to `F(b)` along an identity proof.
    Transport along `Id.refl(a)` returns the original value by definition.
    """)
    @doc.example("builtin-mltt")
    pub open fn@<u, v> transport[A: Type@<u>, a: A, b: A](
        F: A -> Type@<v>, p: Id[A, a, b], value: F(a)
    ) -> F(b) {
        Id.induct[A, a, b]([x] => _ => F(x), value, p)
    }

    ## Reverses an identity proof, deriving `b ~= a` from `a ~= b`.
    pub open fn@<u> reverse[A: Type@<u>, a: A, b: A](p: a ~= b) -> (b ~= a) {
        Id.transport[A, a, b](x => x ~= a, p, Id.refl(a))
    }

    ## Composes two identity proofs, first p and then q, to obtain a proof from a to c.
    pub open fn@<u> compose[A: Type@<u>, a: A, b: A, c: A](p: a ~= b, q: b ~= c) -> (a ~= c) {
        Id.transport[A, b, c](x => a ~= x, q, p)
    }

    ## Applies f to both endpoints of an identity proof to obtain `f(a) ~= f(b)`.
    pub open fn@<u, v> map[A: Type@<u>, B: Type@<v>, a: A, b: A](
        f: A -> B, p: a ~= b
    ) -> (f(a) ~= f(b)) {
        Id.transport[A, a, b](x => f(a) ~= f(x), p, Id.refl(f(a)))
    }

    @doc("""
    Derives identity of dependent functions from pointwise identity.
    `Id.to_path` converts each proof to a path. `Path.funext` assembles
    a path between the functions, and `Path.to_id` turns it into an identity proof.
    """)
    @doc.example("identity-path-bridges")
    @doc.example("funext-unfolds")
    pub open fn@<u, v> funext[
        A: Type@<u>, B: A -> Type@<v>, f: (x: A) -> B(x), g: (x: A) -> B(x)
    ](pointwise: (x: A) -> (f(x) ~= g(x))) -> (f ~= g) {
        Path.to_id[(x: A) -> B(x), f, g](
            Path.funext[A, B, f, g](x => Id.to_path[B(x), f(x), g(x)](pointwise(x)))
        )
    }

    ## Applies a proof of function identity at each input.
    @doc.example("funext-pointwise")
    pub open fn@<u, v> pointwise[
        A: Type@<u>, B: A -> Type@<v>, f: (x: A) -> B(x), g: (x: A) -> B(x)
    ](p: f ~= g) -> (x: A) -> (f(x) ~= g(x)) {
        (x: A) => Id.map[(y: A) -> B(y), B(x), f, g](h => h(x), p)
    }

    ## Any two values of A have an identity proof.
    @doc.example("homotopy-levels")
    pub open fn@<u> is_prop(A: Type@<u>) -> Type@<u> {
        (a: A, b: A) -> (a ~= b)
    }

    ## Any two identity proofs with the same endpoints in A are identical.
    @doc.example("homotopy-levels")
    pub open fn@<u> is_set(A: Type@<u>) -> Type@<u> {
        [a: A, b: A] -> Id.is_prop(a ~= b)
    }

    ## Uses evidence of `Id.is_set(A)` to prove that p and q with the same endpoints are identical.
    pub open fn@<u> by_uniqueness[A: Type@<u>, a: A, b: A](
        unique: Id.is_set(A), p: a ~= b, q: a ~= b
    ) -> (p ~= q) {
        unique(p, q)
    }

    ## Converts an `Id` proof into a cubical path with the same endpoints.
    @doc.example("identity-path-bridges")
    @doc.example("builtin-path-computation#start")
    @doc.example("id-to-path-implicit")
    pub open fn@<u> to_path[A: Type@<u>, a: A, b: A](p: Id[A, a, b]) -> Path[A, a, b] {
        Id.transport[A, a, b](x => Path[A, a, x], p, Path.refl(a))
    }
}

@doc("""
Constructs an identity proof using the module shorthand.
This transparent alias unfolds to `Id.refl` at the selected universe level.
""")
@doc.example("builtin-preloaded-names")
pub open static@<u> refl = Id.refl@<u>;

@doc("""
A cubical path from a to b, written `a ~~ b`.
Its values at the two ends of the dimension are a and b respectively.
""")
@doc.example("path-record-construction")
pub primitive type@<k> Path[T: Type@<k>, x: T, y: T] {
    ## Constructs the constant path at a.
    pub open fn@<u> refl[A: Type@<u>](a: A) -> Path[A, a, a] { @_ => a }

    @doc("""
    Performs dependent induction on a path and returns `motive(path)`.
    See `Path.induct_refl` for computation at reflexivity.
    """)
    @doc.example("identity-path-bridges")
    pub primitive fn@<u, v> induct[A: Type@<u>, a: A, b: A](
        motive[x: A]: (witness: Path[A, a, x]) -> Type@<v>,
        base: motive(Path.refl(a)), path: Path[A, a, b]
    ) -> motive(path);

    @doc("""
    Witnesses `Path.induct(motive, base, Path.refl(a)) ~~ base` for any motive.
    A constant path also works when the endpoints are definitionally equal.

    In general, this computation needs an explicit path witness.
    The computation rule for `builtin.Id.induct` holds definitionally.
    The counterexample shows why `Path.refl(d)` alone would require an additional definitional equality.
    """)
    @doc.example("path-isset")
    @doc.example("path-induction-refl-not-defeq")
    pub primitive fn@<u, v> induct_refl[A: Type@<u>, a: A](
        motive[x: A]: (witness: Path[A, a, x]) -> Type@<v>, base: motive(Path.refl(a))
    ) -> (Path.induct[A, a, a](motive, base, Path.refl(a)) ~~ base);

    ## Uses the cubical Kan operation to transport a value of `F(a)` to `F(b)` along p.
    pub primitive fn@<u, v> transport[A: Type@<u>, a: A, b: A](
        F: A -> Type@<v>, p: Path[A, a, b], value: F(a)
    ) -> F(b);

    ## Gives a path from the result of transport along a constant path to the original value.
    @doc.example("path-isset")
    @doc.example("path-transport-refl-not-defeq")
    pub primitive fn@<u, v> transport_refl[A: Type@<u>, a: A](
        F: A -> Type@<v>, value: F(a)
    ) -> Path[F(a), Path.transport[A, a, a](F, Path.refl(a), value), value];

    ## Reverses a path to go from b to a.
    pub open fn@<u> reverse[A: Type@<u>, a: A, b: A](p: Path[A, a, b]) -> Path[A, b, a] {
        # Dimensions have no reversal operation. Transport the constant path along p instead.
        Path.transport[A, a, b](x => Path[A, x, a], p, Path.refl(a))
    }

    ## Follows p and then q to construct a path from a to c.
    pub open fn@<u> compose[A: Type@<u>, a: A, b: A, c: A](
        p: Path[A, a, b], q: Path[A, b, c]
    ) -> Path[A, a, c] {
        Path.transport[A, b, c](x => Path[A, a, x], q, p)
    }

    ## Applies f pointwise to p to obtain a path from `f(a)` to `f(b)`.
    @doc.example("builtin-path-computation#end")
    pub open fn@<u, v> map[A: Type@<u>, B: Type@<v>, a: A, b: A](
        f: A -> B, p: Path[A, a, b]
    ) -> Path[B, f(a), f(b)] { @i => f(p@i) }

    ## Assembles paths at each input into a path between dependent functions.
    @doc.example("builtin-path-computation#applied")
    pub open fn@<u, v> funext[
        A: Type@<u>, B: A -> Type@<v>, f: (x: A) -> B(x), g: (x: A) -> B(x)
    ](pointwise: (x: A) -> Path[B(x), f(x), g(x)]) -> Path[(x: A) -> B(x), f, g] {
        @i => (x: A) => pointwise(x)@i
    }

    ## Evaluates a path between dependent functions at each input.
    @doc.example("funext-pointwise")
    pub open fn@<u, v> pointwise[
        A: Type@<u>, B: A -> Type@<v>, f: (x: A) -> B(x), g: (x: A) -> B(x)
    ](p: f ~~ g) -> (x: A) -> (f(x) ~~ g(x)) {
        (x: A) => @i => p@i(x)
    }

    ## Uses evidence of `is_set(A)` to construct a path from p to q.
    @doc.example("id-uniqueness-as-path")
    pub open fn@<u> by_uniqueness[A: Type@<u>, a: A, b: A](
        unique: is_set(A), p: Path[A, a, b], q: Path[A, a, b]
    ) -> Path[Path[A, a, b], p, q] {
        unique(p, q)
    }

    ## Transports reflexivity along a path to obtain an `Id` proof with the same endpoints.
    @doc.example("identity-path-bridges")
    @doc.example("path-to-id-implicit")
    pub open fn@<u> to_id[A: Type@<u>, a: A, b: A](p: Path[A, a, b]) -> Id[A, a, b] {
        Path.transport[A, a, b](x => Id[A, a, x], p, Id.refl(a))
    }
}

## A center in A together with a path from the center to every value.
@doc.example("homotopy-levels")
pub open fn@<u> is_contr(A: Type@<u>) -> Type@<u> {
    (center: A, : (x: A) -> (center ~~ x))
}

## Any two values of A are connected by a path.
@doc.example("homotopy-levels")
pub open fn@<u> is_prop(A: Type@<u>) -> Type@<u> {
    (a: A, b: A) -> (a ~~ b)
}

## Any two paths with the same endpoints in A are connected by a path.
@doc.example("homotopy-levels")
pub open fn@<u> is_set(A: Type@<u>) -> Type@<u> {
    [a: A, b: A] -> is_prop(a ~~ b)
}

## Short for `Id.funext`. For a path between functions use `Path.funext`.
@doc.example("builtin-preloaded-names")
pub open static@<u, v> funext = Id.funext@<u, v>;

## Adds two numbers of the same theoretical numeric type (`Int`, `Nat`, or `Rat`).
@doc.example("overload-arithmetic#integer")
@doc.example("overload-arithmetic#natural")
pub overload add { Int.add; Nat.plus; Rat.add; }

## Multiplies two numbers of the same theoretical numeric type (`Int`, `Nat`, or `Rat`).
@doc.example("overload-arithmetic#product")
pub overload multiply { Int.multiply; Nat.multiply; Rat.multiply; }

## Compares two integers, natural numbers, rationals, strings, or scalars for equality.
@doc.example("overload-arithmetic#text")
pub overload same { Int.same; Nat.same; Rat.same; Str.same; Scalar.same; }

# Preloaded notation. Each declaration binds one role in the surrounding scope.
prefix:70 "-" = overload { Int.negate; Rat.negate; };
infixl:70 "*" = multiply;
infixl:70 "/" = overload { Int.divide; Rat.divide; };
infixl:70 "%" = Int.remainder;
infixl:60 "+" = add;
infixl:60 "-" = overload { Int.subtract; Rat.subtract; };
infix:50 "==" = same;
infix:50 "!=" = overload {
    (x: Int, y: Int) => if Int.same(x, y) { false } else { true };
    (x: Nat, y: Nat) => if Nat.same(x, y) { false } else { true };
    (x: Rat, y: Rat) => if Rat.same(x, y) { false } else { true };
    (x: Str, y: Str) => if Str.same(x, y) { false } else { true };
    (x: Scalar, y: Scalar) => if Scalar.same(x, y) { false } else { true };
};
infix:50 "<" = overload { Int.lt; Nat.lt; Rat.lt; Scalar.lt; };
infix:50 ">" = overload { Int.gt; Nat.gt; Rat.gt; Scalar.gt; };
infix:50 "<=" = overload { Int.le; Nat.le; Rat.le; Scalar.le; };
infix:50 ">=" = overload { Int.ge; Nat.ge; Rat.ge; Scalar.ge; };
