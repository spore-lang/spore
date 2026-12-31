## Pure string, scalar, and list utilities for mycelium.

pub fn not(b: Bool) -> Bool {
    if b { false } else { true }
}

pub fn both(a: Bool, b: Bool) -> Bool {
    if a, b { true } else { false }
}

pub fn either(a: Bool, b: Bool) -> Bool {
    if a { true } else { b }
}

pub fn reverse[A: Type](xs: List[A]) -> List[A] {
    List.fold_left[A, List[A]]((acc, x) => List[A].Item { value: x, rest: acc }, [], xs)
}

pub fn length[A: Type](xs: List[A]) -> Int {
    List.fold_left[A, Int]((n, _) => n + 1, 0, xs)
}

pub fn is_empty[A: Type](xs: List[A]) -> Bool {
    match xs {
        List.Empty {} => true,
        _ => false,
    }
}

pub fn push[A: Type](x: A, xs: List[A]) -> List[A] {
    List[A].Item { value: x, rest: xs }
}

pub fn concat(parts: List[Str]) -> Str {
    let scalars_rev = List.fold_left[Str, List[Scalar]](
        (acc, part) => List.fold_left[Scalar, List[Scalar]](
            (inner, c) => List[Scalar].Item { value: c, rest: inner },
            acc,
            Str.scalars(part)
        ),
        [],
        parts
    );
    Str.from_scalars(reverse[Scalar](scalars_rev))
}

pub fn cat2(a: Str, b: Str) -> Str {
    concat([a, b])
}

pub fn cat3(a: Str, b: Str, c: Str) -> Str {
    concat([a, b, c])
}

pub fn join(sep: Str, parts: List[Str]) -> Str {
    match parts {
        List.Empty {} => "",
        List.Item { value: let first, rest: let tail } => {
            let sep_scalars = Str.scalars(sep);
            let push_str = (acc: List[Scalar], s: Str) => List.fold_left[Scalar, List[Scalar]](
                (inner, c) => List[Scalar].Item { value: c, rest: inner },
                acc,
                Str.scalars(s)
            );
            let initial = push_str([], first);
            let scalars_rev = List.fold_left[Str, List[Scalar]](
                (acc, part) => {
                    let with_sep = List.fold_left[Scalar, List[Scalar]](
                        (inner, c) => List[Scalar].Item { value: c, rest: inner },
                        acc,
                        sep_scalars
                    );
                    push_str(with_sep, part)
                },
                initial,
                tail
            );
            Str.from_scalars(reverse[Scalar](scalars_rev))
        },
    }
}

pub fn is_space_code(n: Int) -> Bool {
    if n == 32 { true }
    else if n == 9 { true }
    else if n == 10 { true }
    else if n == 13 { true }
    else if n == 11 { true }
    else if n == 12 { true }
    else { false }
}

pub fn is_space(c: Scalar) -> Bool {
    is_space_code(Scalar.to_int(c))
}

pub fn drop_leading_spaces(xs: List[Scalar]) -> List[Scalar] {
    match xs {
        List.Empty {} => [],
        List.Item { value: let c, rest: let tail } =>
            if is_space(c) { drop_leading_spaces(tail) } else { xs },
    }
}

pub fn trim_start_scalars(xs: List[Scalar]) -> List[Scalar] {
    drop_leading_spaces(xs)
}

pub fn trim_end_scalars(xs: List[Scalar]) -> List[Scalar] {
    reverse[Scalar](drop_leading_spaces(reverse[Scalar](xs)))
}

pub fn trim_scalars(xs: List[Scalar]) -> List[Scalar] {
    trim_end_scalars(trim_start_scalars(xs))
}

pub fn trim_start(s: Str) -> Str {
    Str.from_scalars(trim_start_scalars(Str.scalars(s)))
}

pub fn trim_end(s: Str) -> Str {
    Str.from_scalars(trim_end_scalars(Str.scalars(s)))
}

pub fn trim(s: Str) -> Str {
    Str.from_scalars(trim_scalars(Str.scalars(s)))
}

pub fn is_blank(s: Str) -> Bool {
    is_empty[Scalar](trim_start_scalars(Str.scalars(s)))
}

pub fn starts_with_scalars(xs: List[Scalar], prefix: List[Scalar]) -> Bool {
    match prefix {
        List.Empty {} => true,
        List.Item { value: let p, rest: let pt } => match xs {
            List.Empty {} => false,
            List.Item { value: let x, rest: let xt } =>
                if Scalar.same(x, p) { starts_with_scalars(xt, pt) } else { false },
        },
    }
}

pub fn starts_with(s: Str, prefix: Str) -> Bool {
    starts_with_scalars(Str.scalars(s), Str.scalars(prefix))
}

pub fn ends_with(s: Str, suffix: Str) -> Bool {
    starts_with_scalars(reverse[Scalar](Str.scalars(s)), reverse[Scalar](Str.scalars(suffix)))
}

pub fn strip_prefix_scalars(xs: List[Scalar], prefix: List[Scalar]) -> Option[List[Scalar]] {
    match prefix {
        List.Empty {} => Option[List[Scalar]].Some { value: xs },
        List.Item { value: let p, rest: let pt } => match xs {
            List.Empty {} => Option[List[Scalar]].None {},
            List.Item { value: let x, rest: let xt } =>
                if Scalar.same(x, p) { strip_prefix_scalars(xt, pt) } else { Option[List[Scalar]].None {} },
        },
    }
}

pub fn strip_prefix(s: Str, prefix: Str) -> Option[Str] {
    match strip_prefix_scalars(Str.scalars(s), Str.scalars(prefix)) {
        Option.None {} => Option[Str].None {},
        Option.Some { value: let rest } => Option[Str].Some { value: Str.from_scalars(rest) },
    }
}

pub fn contains_scalars(hay: List[Scalar], needle: List[Scalar]) -> Bool {
    match needle {
        List.Empty {} => true,
        _ => match hay {
            List.Empty {} => false,
            List.Item { value: _, rest: let tail } =>
                if starts_with_scalars(hay, needle) { true } else { contains_scalars(tail, needle) },
        },
    }
}

pub fn contains(hay: Str, needle: Str) -> Bool {
    contains_scalars(Str.scalars(hay), Str.scalars(needle))
}

pub fn contains_str(xs: List[Str], target: Str) -> Bool {
    List.fold_left[Str, Bool]((found, item) => if found { true } else { item == target }, false, xs)
}

pub type SplitResult {
    cases {
        NotFound;
        Split {
            pub field before: Str;
            pub field after: Str;
        }
    }
}

fn split_once_loop(xs: List[Scalar], delim: Int, before_rev: List[Scalar]) -> SplitResult {
    match xs {
        List.Empty {} => SplitResult.NotFound {},
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == delim {
                SplitResult.Split {
                    before: Str.from_scalars(reverse[Scalar](before_rev)),
                    after: Str.from_scalars(tail),
                }
            } else {
                split_once_loop(tail, delim, push[Scalar](c, before_rev))
            },
    }
}

pub fn split_once_code(s: Str, delim: Int) -> SplitResult {
    split_once_loop(Str.scalars(s), delim, [])
}

type LineAcc {
    pub field lines_rev: List[Str];
    pub field current_rev: List[Scalar];
}

fn drop_trailing_cr(rev: List[Scalar]) -> List[Scalar] {
    match rev {
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 13 { tail } else { rev },
        List.Empty {} => [],
    }
}

## Splits text on `\n`, stripping optional `\r` before `\n`.
## Preserves a trailing empty element when the text ends with `\n`.
pub fn split_lines_preserve(s: Str) -> List[Str] {
    let final_acc = List.fold_left[Scalar, LineAcc](
        (acc, c) => if Scalar.to_int(c) == 10 {
            let line = Str.from_scalars(reverse[Scalar](drop_trailing_cr(acc.current_rev)));
            LineAcc {
                lines_rev: push[Str](line, acc.lines_rev),
                current_rev: [],
            }
        } else {
            LineAcc {
                lines_rev: acc.lines_rev,
                current_rev: push[Scalar](c, acc.current_rev),
            }
        },
        LineAcc { lines_rev: [], current_rev: [] },
        Str.scalars(s)
    );
    let last_line = Str.from_scalars(reverse[Scalar](drop_trailing_cr(final_acc.current_rev)));
    reverse[Str](push[Str](last_line, final_acc.lines_rev))
}

fn is_quote(c: Scalar) -> Bool {
    let n = Scalar.to_int(c);
    if n == 34 { true } else if n == 39 { true } else { false }
}

fn drop_leading_quotes(xs: List[Scalar]) -> List[Scalar] {
    match xs {
        List.Empty {} => [],
        List.Item { value: let c, rest: let tail } =>
            if is_quote(c) { drop_leading_quotes(tail) } else { xs },
    }
}

pub fn strip_quotes(s: Str) -> Str {
    let left = drop_leading_quotes(Str.scalars(s));
    let right = reverse[Scalar](drop_leading_quotes(reverse[Scalar](left)));
    Str.from_scalars(right)
}

pub fn to_ascii_lower_scalar(c: Scalar) -> Scalar {
    let n = Scalar.to_int(c);
    if n >= 65, n <= 90 {
        match Scalar.try_from_int(n + 32) {
            Option.Some { value: let low } => low,
            Option.None {} => c,
        }
    } else {
        c
    }
}

pub fn is_word_code(n: Int) -> Bool {
    if n >= 97, n <= 122 { true }
    else if n >= 65, n <= 90 { true }
    else if n >= 48, n <= 57 { true }
    else if n == 95 { true }
    else if n >= 128 {
        if n >= 8192, n <= 8303 { false }
        else if n >= 12288, n <= 12351 { false }
        else { true }
    } else {
        false
    }
}

fn digit_str(d: Int) -> Str {
    if d == 0 { "0" }
    else if d == 1 { "1" }
    else if d == 2 { "2" }
    else if d == 3 { "3" }
    else if d == 4 { "4" }
    else if d == 5 { "5" }
    else if d == 6 { "6" }
    else if d == 7 { "7" }
    else if d == 8 { "8" }
    else { "9" }
}

fn int_to_digits(fuel: List[Int], n: Int, acc: List[Str]) -> List[Str] {
    match fuel {
        List.Empty {} => acc,
        List.Item { value: _, rest: let rest } =>
            if n == 0 {
                acc
            } else {
                let base = 10;
                if Int.is_nonzero(base) {
                    int_to_digits(rest, n / base, push[Str](digit_str(n % base), acc))
                } else {
                    acc
                }
            },
    }
}

pub fn int_to_str(n: Int) -> Str {
    let fuel = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    if n == 0 {
        "0"
    } else if n < 0 {
        cat2("-", concat(int_to_digits(fuel, 0 - n, [])))
    } else {
        concat(int_to_digits(fuel, n, []))
    }
}

pub fn file_stem(rel_path: Str) -> Str {
    let base_rev = List.fold_left[Scalar, List[Scalar]](
        (acc, c) => if Scalar.to_int(c) == 47 { [] } else { push[Scalar](c, acc) },
        [],
        Str.scalars(rel_path)
    );
    let base = Str.from_scalars(reverse[Scalar](base_rev));
    match split_once_code(base, 46) {
        SplitResult.Split { before: let stem, ... } => if stem == "" { base } else { stem },
        SplitResult.NotFound {} => base,
    }
}

fn test_text_trim_and_quotes() -> Bool {
    if trim("  hello world \t\r ") == "hello world",
    strip_quotes("'\"spore\"'") == "spore",
    starts_with("https://example.com", "https://"),
    ends_with("docs/guide.md", ".md"),
    contains("CHECK spore-test exit=0", "spore-test"),
    not(contains("CHECK spore-check exit=0", "spore-test")) {
        true
    } else {
        false
    }
}

fn test_text_int_and_stem() -> Bool {
    if int_to_str(0) == "0",
    int_to_str(42) == "42",
    int_to_str(-17) == "-17",
    file_stem("skills/spore/SKILL.md") == "SKILL",
    join(" ", ["a", "b", "c"]) == "a b c" {
        true
    } else {
        false
    }
}
