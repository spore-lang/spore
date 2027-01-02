use super::*;

const RESULTS: &str = "fn@<u, v> fold[
    C: Int -> Type@<u>,
    D: (i: Int, x: C(i)) -> Type@<v>,
](
    xs: List[Int], n: Int,
    prove: (i: Int, x: C(i)) -> D(i, x),
    use: (i: Int, x: C(i), d: D(i, x)) -> C(i),
    alt: (i: Int) -> C(i),
    k: (i: Int) -> C(i),
) -> Option[C(n)] {
    match xs {
        List[Int].Empty {} => Option[C(n)].Some { value: k(n) },
        List[Int].Item { rest: let tail, ... } => {
            let a = fold[C, D](tail, n, prove, use, alt, k);
            let b = fold[C, D](tail, n, prove, use, k, alt);
            match a {
                Option[C(n)].Some { value: let x } => match a {
                    Option[C(n)].Some { value: let y } =>
                        Option[C(n)].Some { value: use(n, y, prove(n, x)) },
                    Option[C(n)].None {} => b,
                },
                Option[C(n)].None {} => b,
            }
        },
    }
}";

fn events(program: &str) -> &str {
    program
        .lines()
        .find(|l| l.contains("Final1.events"))
        .unwrap()
}

#[test]
fn application_observes_the_declared_fold_inside_the_checked_client() {
    let main = format!(
        "{RESULTS}\nfn main() -> Option[Int] {{
            fold[i => Int, (i, x) => Int]([1], 5, (i, x) => x,
                (i, x, d) => d, i => i, i => i + 1)
        }}"
    );
    let observed = application(RESULTS, &main).unwrap();
    assert!(observed.branching);
    assert_eq!(
        events(&observed.replay),
        events(&project(RESULTS, Convert).unwrap())
    );

    // The fold alone is still valid, so checking just the prefix would pass.
    assert!(application(RESULTS, &main.replace("i + 1", "false")).is_none());
    // A well-typed change in the second call must not borrow the old proof.
    let changed = main.replace("use, k, alt", "use, alt, k");
    assert!(checked_module(&parse(&changed).unwrap()).is_ok());
    assert!(application(RESULTS, &changed).is_none());
}

#[test]
fn the_subject_position_survives_conversion_of_equal_calls() {
    let reopened = project(RESULTS, Convert).unwrap();
    let log = events(&reopened);
    assert_eq!(log.matches("Run.selected 0 0").count(), 2);
    for op in [2, 3] {
        assert!(log.contains(&format!("Run.child ([]) (hit (O.use {op} ")));
    }
    // The second producer has the same result type as the first.
    // Its payload cannot receive a proof about the first payload.
    let distinct = RESULTS.replace("=> match a", "=> match b");
    assert!(project(&distinct, Convert).is_none());
    let bad = project(&distinct, BadSubstitution).unwrap();
    assert!(bad.contains("Branch.conversion (O.post-at 0 (1 ∷ []))"));
    assert!(project(&distinct, Escaping).is_none());
    let same = distinct.replace("use, k, alt", "use, alt, k");
    let both = project(&same, Convert).unwrap();
    assert!(both.contains("Branch.inspect-from 1 0 true"));
    assert!(events(&both).contains("Run.selected 1 0"));
    assert_eq!(
        events(&both)
            .matches("Run.child ([]) (hit (O.use 3 ")
            .count(),
        2
    );
}

#[test]
fn scopes_are_checked_before_comparing_inferred_row_types() {
    let start = RESULTS.find("=> match a").unwrap();
    let end = RESULTS[start..]
        .find("},\n                Option[C(n)].None")
        .unwrap();
    let mut joined = RESULTS.to_string();
    joined.replace_range(
        start..start + end,
        "=> {
        let d = match a {
            Option[C(n)].Some { value: let y } => prove(n, y),
            Option[C(n)].None {} => prove(n, x),
        };
        Option[C(n)].Some { value: use(n, x, d) }
    ",
    );
    assert!(
        project(&joined, Escaping)
            .unwrap()
            .contains("Branch.escaping")
    );
    assert!(project(&joined, BadSubstitution).is_none());
    let legal = joined.replace("prove(n, y)", "prove(n, x)");
    let good = project(&legal, Convert).unwrap();
    assert!(events(&good).contains("Run.bound-result "));
    let mismatch = legal.replace("None {} => prove(n, x)", "None {} => k(n)");
    assert!(project(&mismatch, BadSubstitution).is_some());
    assert!(project(&mismatch, Escaping).is_none());
}

#[test]
fn only_the_verified_nullary_and_unary_sum_is_erased() {
    let shape = "type@<u> Outcome[A: Type@<u>] {
        cases {
            Absent {}
            Found { pub field item: A; }
        }
    }";
    let user = format!("{shape}\n{RESULTS}")
        .replace("Option", "Outcome")
        .replace("Some", "Found")
        .replace("None", "Absent")
        .replace("value:", "item:");
    assert_eq!(
        project(&user, Convert).unwrap(),
        project(RESULTS, Convert).unwrap()
    );
    let extra = user.replacen("Absent {}", "Absent {} Unknown {}", 1);
    assert!(syntax(&parse(&extra).unwrap().items).is_none());
    let foreign = user.replace("item: A;", "item: Int;");
    assert!(syntax(&parse(&foreign).unwrap().items).is_none());
    let other_index = user.replace(
        "Outcome[C(n)].Found { item: let y",
        "Outcome[C(4)].Found { item: let y",
    );
    assert!(project(&other_index, Convert).is_none());
    assert!(project(&other_index, BadSubstitution).is_none());
}

#[test]
fn a_mistyped_recursive_argument_is_seen_even_in_a_dead_row() {
    let bad = RESULTS.replacen(
        "None {} => b",
        "None {} => fold[C, D](tail, n, prove, prove, alt, k)",
        1,
    );
    let rejection = project(&bad, BadSubstitution).unwrap();
    assert!(rejection.contains("(0 ∷ 0 ∷ 0 ∷ 1 ∷ []) , Branch.conversion (O.operand-at 1)"));
    assert!(!rejection.contains("Final0"));
}

#[test]
fn one_strict_call_cannot_justify_a_sibling_cycle() {
    let f = "fn@<u> fold[C: Int -> Type@<u>](
    xs: List[Int], n: Int,
    join: (i: Int, x: C(i), y: C(i)) -> C(i),
    k: (i: Int) -> C(i),
) -> C(n) {
    match xs {
        List[Int].Empty {} => k(n),
        List[Int].Item { rest: let tail, ... } =>
            join(n, fold[C](tail, n, join, k), fold[C](xs, n, join, k)),
    }
}";
    let rejected = project(f, NonDecreasing(&[1], &[0])).unwrap();
    assert!(rejected.contains("impossibleOrder") && rejected.contains("impossibleClosure"));
    assert!(!rejected.contains("Final0"));
    assert!(project(f, BadSubstitution).is_none());
    let valid = f.replace("fold[C](xs,", "fold[C](tail,");
    assert!(project(&valid, NonDecreasing(&[1], &[0])).is_none());
    assert!(project(&valid, Convert).is_some());
}
