## Unsigned words retain evidence of their bounds. Arithmetic on .value uses Int.
pub open static U32: Type@<0> = Int when (0 <= self, self < 4294967296);
pub open static U64: Type@<0> = Int when (0 <= self, self < 18446744073709551616);

pub type Error {
    cases {
        OutOfRange;
        ShortInput;
        InvalidShift;
    }
}

## A successful prefix read leaves the unconsumed suffix ready for the next field.
pub type Read[A: Type] {
    pub field value: A;
    pub field rest: List[Byte];
}

## Check a dynamic count before applying a one-bit shift. In particular, no
## loop is started for an arbitrarily large or negative count.
pub fn shift[A: Type](
    value: Int, count: Int, width: Int when (0 < self, self <= 64),
    step: Int -> Int, wrap: Int -> A
) -> Either[Error, A] {
    let invalid = Either[Error, A].Left { value: Error.InvalidShift {} };
    if count >= width.value { invalid } else {
        Int.induct(
            _ => Either[Error, A],
            n => Either[Error, A].Right {
                value: wrap(Nat.induct(_ => Int, value, (_, x) => step(x), n))
            },
            _ => invalid,
            count
        )
    }
}
