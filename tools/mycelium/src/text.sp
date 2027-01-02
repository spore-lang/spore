## Pure string, scalar, list, and Result utilities for mycelium.

pub type Result[A: Type] {
    cases {
        Ok { pub field value: A; }
        Err { pub field reason: Str; }
    }
}

pub fn ok[A: Type](value: A) -> Result[A] {
    Result[A].Ok { value: value }
}

pub fn err[A: Type](reason: Str) -> Result[A] {
    Result[A].Err { reason: reason }
}

pub fn bind[A: Type, B: Type, p: Purity](
    r: Result[A],
    f: A -[p]-> Result[B]
) -[p]-> Result[B] {
    match r {
        Result.Err { reason: let e } => Result[B].Err { reason: e },
        Result.Ok { value: let v } => f(v),
    }
}

pub fn map_ok[A: Type, B: Type](r: Result[A], f: A -> B) -> Result[B] {
    match r {
        Result.Err { reason: let e } => Result[B].Err { reason: e },
        Result.Ok { value: let v } => Result[B].Ok { value: f(v) },
    }
}

pub fn try_fold[X: Type, S: Type, p: Purity](
    step: (S, X) -[p]-> Result[S],
    initial: S,
    xs: List[X]
) -[p]-> Result[S] {
    match xs {
        List.Empty {} => ok[S](initial),
        List.Item { value: let x, rest: let rest } => match step(initial, x) {
            Result.Err { reason: let e } => Result[S].Err { reason: e },
            Result.Ok { value: let next } => try_fold[X, S, p](step, next, rest),
        },
    }
}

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

pub fn push_scalars_rev(acc: List[Scalar], xs: List[Scalar]) -> List[Scalar] {
    List.fold_left[Scalar, List[Scalar]]((inner, c) => push[Scalar](c, inner), acc, xs)
}

pub fn concat(parts: List[Str]) -> Str {
    let rev = List.fold_left[Str, List[Scalar]](
        (acc, part) => push_scalars_rev(acc, Str.scalars(part)),
        [],
        parts
    );
    Str.from_scalars(reverse[Scalar](rev))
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
            let sep_s = Str.scalars(sep);
            let rev = List.fold_left[Str, List[Scalar]](
                (acc, part) => push_scalars_rev(push_scalars_rev(acc, sep_s), Str.scalars(part)),
                push_scalars_rev([], Str.scalars(first)),
                tail
            );
            Str.from_scalars(reverse[Scalar](rev))
        },
    }
}

pub fn is_space_code(n: Int) -> Bool {
    if n == 32 { true }
    else if n >= 9, n <= 13 { true }
    else { false }
}

pub fn is_space(c: Scalar) -> Bool {
    is_space_code(Scalar.to_int(c))
}

fn drop_while_scalar(pred: Scalar -> Bool, xs: List[Scalar]) -> List[Scalar] {
    match xs {
        List.Empty {} => [],
        List.Item { value: let c, rest: let tail } =>
            if pred(c) { drop_while_scalar(pred, tail) } else { xs },
    }
}

pub fn trim_both_by(pred: Scalar -> Bool, xs: List[Scalar]) -> List[Scalar] {
    let left = drop_while_scalar(pred, xs);
    reverse[Scalar](drop_while_scalar(pred, reverse[Scalar](left)))
}

pub fn trim_start(s: Str) -> Str {
    Str.from_scalars(drop_while_scalar(is_space, Str.scalars(s)))
}

pub fn trim_end(s: Str) -> Str {
    Str.from_scalars(reverse[Scalar](drop_while_scalar(is_space, reverse[Scalar](Str.scalars(s)))))
}

pub fn trim_scalars(xs: List[Scalar]) -> List[Scalar] {
    trim_both_by(is_space, xs)
}

pub fn trim(s: Str) -> Str {
    Str.from_scalars(trim_scalars(Str.scalars(s)))
}

pub fn is_blank(s: Str) -> Bool {
    is_empty[Scalar](drop_while_scalar(is_space, Str.scalars(s)))
}

pub fn strip_quotes(s: Str) -> Str {
    let is_q = (c: Scalar) => either(Scalar.to_int(c) == 34, Scalar.to_int(c) == 39);
    Str.from_scalars(trim_both_by(is_q, Str.scalars(s)))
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

pub fn starts_with_scalars(xs: List[Scalar], prefix: List[Scalar]) -> Bool {
    match strip_prefix_scalars(xs, prefix) {
        Option.Some { ... } => true,
        Option.None {} => false,
    }
}

pub fn starts_with(s: Str, prefix: Str) -> Bool {
    starts_with_scalars(Str.scalars(s), Str.scalars(prefix))
}

pub fn ends_with(s: Str, suffix: Str) -> Bool {
    starts_with_scalars(reverse[Scalar](Str.scalars(s)), reverse[Scalar](Str.scalars(suffix)))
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
    List.fold_left[Str, Bool]((found, item) => either(found, item == target), false, xs)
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

pub fn drop_trailing_cr_rev(rev: List[Scalar]) -> List[Scalar] {
    match rev {
        List.Item { value: let c, rest: let tail } =>
            if Scalar.to_int(c) == 13 { tail } else { rev },
        List.Empty {} => [],
    }
}

## Splits text on `\n`, stripping optional `\r` before `\n`.
## Preserves a trailing empty element when the text ends with `\n`.
pub fn split_lines_preserve(s: Str) -> List[Str] {
    let acc = List.fold_left[Scalar, LineAcc](
        (st, c) => if Scalar.to_int(c) == 10 {
            let line = Str.from_scalars(reverse[Scalar](drop_trailing_cr_rev(st.current_rev)));
            LineAcc { lines_rev: push[Str](line, st.lines_rev), current_rev: [] }
        } else {
            LineAcc { lines_rev: st.lines_rev, current_rev: push[Scalar](c, st.current_rev) }
        },
        LineAcc { lines_rev: [], current_rev: [] },
        Str.scalars(s)
    );
    let last = Str.from_scalars(reverse[Scalar](drop_trailing_cr_rev(acc.current_rev)));
    reverse[Str](push[Str](last, acc.lines_rev))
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
    if n == 0 { "0" }
    else if n < 0 { cat2("-", concat(int_to_digits(fuel, 0 - n, []))) }
    else { concat(int_to_digits(fuel, n, [])) }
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

pub fn strip_suffix_scalars(xs: List[Scalar], suffix: List[Scalar]) -> Option[List[Scalar]] {
    match strip_prefix_scalars(reverse[Scalar](xs), reverse[Scalar](suffix)) {
        Option.None {} => Option[List[Scalar]].None {},
        Option.Some { value: let rev_rest } =>
            Option[List[Scalar]].Some { value: reverse[Scalar](rev_rest) },
    }
}

pub fn strip_suffix(s: Str, suffix: Str) -> Option[Str] {
    match strip_suffix_scalars(Str.scalars(s), Str.scalars(suffix)) {
        Option.None {} => Option[Str].None {},
        Option.Some { value: let rest } => Option[Str].Some { value: Str.from_scalars(rest) },
    }
}

type SplitAllAcc {
    pub field parts_rev: List[Str];
    pub field current_rev: List[Scalar];
}

pub fn split_all_code(s: Str, delim: Int) -> List[Str] {
    let acc = List.fold_left[Scalar, SplitAllAcc](
        (st, c) => if Scalar.to_int(c) == delim {
            SplitAllAcc {
                parts_rev: push[Str](Str.from_scalars(reverse[Scalar](st.current_rev)), st.parts_rev),
                current_rev: [],
            }
        } else {
            SplitAllAcc {
                parts_rev: st.parts_rev,
                current_rev: push[Scalar](c, st.current_rev),
            }
        },
        SplitAllAcc { parts_rev: [], current_rev: [] },
        Str.scalars(s)
    );
    reverse[Str](push[Str](Str.from_scalars(reverse[Scalar](acc.current_rev)), acc.parts_rev))
}

pub fn compare_scalars(xs: List[Scalar], ys: List[Scalar]) -> Int {
    match xs {
        List.Empty {} => match ys {
            List.Empty {} => 0,
            _ => -1,
        },
        List.Item { value: let x, rest: let xt } => match ys {
            List.Empty {} => 1,
            List.Item { value: let y, rest: let yt } => {
                let dx = Scalar.to_int(x);
                let dy = Scalar.to_int(y);
                if dx == dy { compare_scalars(xt, yt) } else { dx - dy }
            },
        },
    }
}

pub fn compare_str(a: Str, b: Str) -> Int {
    compare_scalars(Str.scalars(a), Str.scalars(b))
}

fn insert_sorted_str(x: Str, xs: List[Str]) -> List[Str] {
    match xs {
        List.Empty {} => [x],
        List.Item { value: let y, rest: let tail } =>
            if compare_str(x, y) <= 0 {
                push[Str](x, xs)
            } else {
                push[Str](y, insert_sorted_str(x, tail))
            },
    }
}

pub fn sort_strs(xs: List[Str]) -> List[Str] {
    List.fold_left[Str, List[Str]]((acc, x) => insert_sorted_str(x, acc), [], xs)
}

pub fn str_list_eq(xs: List[Str], ys: List[Str]) -> Bool {
    match xs {
        List.Empty {} => match ys {
            List.Empty {} => true,
            _ => false,
        },
        List.Item { value: let x, rest: let xt } => match ys {
            List.Empty {} => false,
            List.Item { value: let y, rest: let yt } =>
                if x == y { str_list_eq(xt, yt) } else { false },
        },
    }
}

pub fn is_digit_code(n: Int) -> Bool {
    if n >= 48, n <= 57 { true } else { false }
}

pub fn is_lower_hex_code(n: Int) -> Bool {
    if n >= 48, n <= 57 { true }
    else if n >= 97, n <= 102 { true }
    else { false }
}

pub fn parse_nonneg_int(s: Str) -> Option[Int] {
    let xs = Str.scalars(s);
    match xs {
        List.Empty {} => Option[Int].None {},
        _ => List.fold_left[Scalar, Option[Int]](
            (acc, c) => match acc {
                Option.None {} => Option[Int].None {},
                Option.Some { value: let total } => {
                    let n = Scalar.to_int(c);
                    if is_digit_code(n) {
                        Option[Int].Some { value: total * 10 + (n - 48) }
                    } else {
                        Option[Int].None {}
                    }
                },
            },
            Option[Int].Some { value: 0 },
            xs
        ),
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
