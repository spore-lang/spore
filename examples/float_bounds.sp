import numeric;

static F32 = numeric.F32;
static F64 = numeric.F64;

# Store an F64 coordinate in an F32 bounding box without shrinking it.
type Enclosure[x: F64] {
    cases {
        Unordered;
        Bounds {
            pub field lower: F32;
            pub field upper: F32;
            pub erased field valid: when (
                F64.le(F64.from_f32(lower), x),
                F64.le(x, F64.from_f32(upper))
            );
        }
    }
}

fn enclose(x: F64) -> Enclosure[x] {
    let lo = F32.from_f64_down(x);
    let hi = F32.from_f64_up(x);
    # The runtime checks supply the evidence required by Bounds.
    if F64.le(F64.from_f32(lo), x), F64.le(x, F64.from_f32(hi)) {
        Enclosure[x].Bounds { lower: lo, upper: hi, valid: _ }
    } else {
        Enclosure[x].Unordered {}
    }
}

static tenth = 0.1f64;

fn test_adjacent_bounds() -> Bool {
    match enclose(tenth) {
        Enclosure.Bounds { lower: let lo, upper: let hi, ... } => F32.same(F32.next_up(lo), hi),
        _ => false,
    }
}

fn test_nan_is_unordered() -> Bool {
    let zero = 0.0f64;
    match enclose(F64.divide(zero, zero)) {
        Enclosure.Unordered {} => true,
        _ => false,
    }
}

fn main() -> Enclosure[tenth] { enclose(tenth) }
