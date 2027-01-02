use super::*;

mod branches;

fn project(text: &str, expected: Expect) -> Option<String> {
    projection(text, expected).map(|p| p.replay)
}

#[test]
fn the_index_and_dependent_application_must_agree_in_the_original_scope() {
    let src = "fn step(i: Int) -> Int { i }
        fn@<u> pick[F: Int -> Type@<u>](x: Int, y: Int, b: Bool, use: (a: Int) -> F(a)) -> F(step(x)) {
            match b {
                Bool.True {} when (b) => use(step(x)),
                _ => use(x),
            }
        }";
    assert!(project(src, Convert).is_some());
    let mismatch = src.replace("use(x)", "use(y)");
    assert!(project(&mismatch, Convert).is_none());
    assert!(project(&mismatch, Mismatch).is_some());
    // A constant family of results lets another argument typecheck,
    // but supplies no evidence that this callback is indexed by it.
    let constant = mismatch.replace("-> F(a)", "-> F(x)");
    assert!(checked_module(&parse(&constant).unwrap()).is_ok());
    assert!(project(&constant, Convert).is_none());
}

#[test]
fn tested_recursive_calls_compare_their_receivers_without_reopening_the_same_field() {
    let src = "fn head(xs: List[Int]) -> Int {
        match xs { List[Int].Item { value: let v, ... } => v, _ => 0, }
    }
    fn skip(xs: List[Int]) -> List[Int] {
        match xs {
            List[Int].Item { value: 0, rest: let tail } => skip(tail),
            _ => xs,
        }
    }
    fn@<u> choose[C: Int -> Type@<u>](xs: List[Int], k: (i: Int) -> C(i)) -> C(head(skip(xs))) {
        match skip(xs) {
            List[Int].Item { value: let x, rest: let tail }
                when (List[Int].Item { value: let y, ... } = skip(tail)) => k(x),
            _ => k(head(skip(xs))),
        }
    }";
    assert!(project(src, Convert).is_some());
    // A comparison cutoff is not a mismatch. Both comparison directions
    // must identify the bad argument before exporting this prefix.
    let bad = src.replace("=> k(x)", "=> k(y)");
    let evidence = project(&bad, Mismatch).unwrap();
    assert!(evidence.contains("failed-path localFailure ≡ (0 ∷ [])"));
    assert!(evidence.contains("sameBranch = refl"));
}

fn access_log(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter(|l| l.starts_with("  access") && l.contains(" : "))
        .collect()
}

#[test]
fn a_public_wrapper_does_not_change_the_client_of_an_inner_request() {
    let src = "module nested {
        fn hidden(n: Int) -> Int { n }
        open fn retain(x: Int) -> Int { x }
        pub open fn left(n: Int) -> Int { let x = hidden(n); retain(x) }
        pub open fn right(n: Int) -> Int { hidden(n) }
    }
    fn proof(n: Int) -> (nested.left(n) ~= nested.right(n)) { refl(nested.right(n)) }";
    let first = project(src, Convert).unwrap();
    let changed = project(&src.replace("{ n }", "{ 0 }"), Convert).unwrap();
    let logs = access_log(&first);
    assert_eq!(logs, access_log(&changed));
    let open = logs[0];
    assert!(
        open.contains(
            "(inl (first , false)) ∷ (inl ((more first) , true)) ∷ (inl (first , false))"
        )
    );
    let bad = src.replace("refl(nested.right(n))", "refl(n)");
    assert!(project(&bad, LocalOnly).is_some());
    assert!(project(&bad.replace("fn hidden", "open fn hidden"), Convert).is_some());
}

#[test]
fn a_private_update_preserves_the_client_log_across_different_results() {
    let src = "module inner {
        fn hidden() -> Int { 3 }
        pub open fn via(x: Int) -> Int { hidden() }
    }
    fn proof(x: Int, y: Int) -> (inner.via(x) ~= inner.via(y)) { refl(inner.via(x)) }";
    let original = project(src, Portable(Transfer::Source)).unwrap();
    let next = project(
        &src.replace("{ 3 }", "{ 8 }"),
        Portable(Transfer::SameLookups("accept/client")),
    )
    .unwrap();
    let log = access_log(&original);
    assert_eq!(
        log[0].matches("ReadOpen.pending (global first) 0").count(),
        3
    );
    assert_eq!(log, access_log(&next));
    assert!(original.contains("fullValue ≡ (lit (pos 3))"));
    assert!(next.contains("fullValue ≡ (lit (pos 8))"));
    assert!(original.contains("change = OnCaller.transfer shared"));
    assert!(next.contains("import ObservedProgram.accept.client as Prior"));
    assert!(next.contains("Prior.replacement group edges Reader.boundary refl Open.typed"));
    assert!(next.contains("replayedId = Reused.proof"));
    assert!(original.contains("byReplies = Example.Saved.reuse Example.shared"));

    let public = src
        .replace("{ 3 }", "{ 8 }")
        .replace("{ hidden() }", "{ match 1 { 0 => 0, _ => hidden(), } }");
    let updated = project(&public, Portable(Transfer::SameReplies("accept/client"))).unwrap();
    assert_ne!(log[0], access_log(&updated)[0]);
    assert!(updated.contains("differentBody : ¬ Prior.sameAnswers"));
    assert!(
        updated
            .contains("Prior.byReplies group edges Reader.boundary Saved.allowance Saved.recorded")
    );
    assert!(updated.contains("rawAgreement = refl"));
    assert!(!updated.contains("Prior.replacement "));
    assert!(updated.contains("replayedId = Reused.proof"));
}

#[test]
fn resolving_a_saved_variable_preserves_its_argument() {
    let observe = |left: &str, right: &str, body: &str, test| {
        let src = format!(
            "module saved {{
                fn hold(x: Int) -> Int {{ {body} }}
                open fn keep(x: Int) -> Int {{ x }}
                pub open fn left(n: Int) -> Int {{ {left} }}
                pub open fn right(n: Int) -> Int {{ {right} }}
            }}
            fn proof(n: Int) -> (saved.left(n) ~= saved.right(n)) {{ refl(saved.right(n)) }}"
        );
        project(&src, test).unwrap()
    };
    let direct = "hold(n)";
    let saved = "let y = hold(n); keep(y)";
    let original = observe(saved, direct, "x", Portable(Transfer::Source));
    let swapped = observe(
        direct,
        saved,
        "17",
        Portable(Transfer::Aliases("accept/client")),
    );
    assert_ne!(access_log(&original)[0], access_log(&swapped)[0]);
    assert!(swapped.contains("changedArgs : ¬ (Prior.rawReplies ≡ Saved.saved-replies)"));
    assert!(!swapped.contains("rawAgreement"));
    assert!(swapped.contains("replayedId = Reused.proof"));

    let changed = observe(
        "let y = hold(0); keep(y)",
        direct,
        "x",
        Separated(Difference::Argument("accept/client")),
    );
    assert_eq!(access_log(&original)[0], access_log(&changed)[0]);
    assert!(changed.contains("sameDisplay = refl"));
    assert!(changed.contains("changedArgument : ∀ n → ¬ Prior.Retains"));
    assert!(changed.contains("Prior.byReplies group edges Reader.boundary n same Open.typed"));
}

#[test]
fn equal_pending_heads_cannot_erase_the_argument_of_a_hidden_closure() {
    let src = "module inner {
        fn capture(x: Int) -> (Int -> Int) { (y: Int) => x }
        pub open fn call(x: Int, y: Int) -> Int { capture(x)(y) }
    }
    fn proof(x: Int, y: Int) -> (inner.call(x, y) ~= inner.call(x, 0)) { refl(inner.call(x, y)) }";
    let changed = src.replace("=> x", "=> y");
    let first = project(src, ShapeOnly).unwrap();
    let second = project(&changed, Separated(Difference::Body("reject/client"))).unwrap();
    let log = access_log(&first);
    assert_eq!(log, access_log(&second));
    assert_eq!(
        log[0].matches("ReadOpen.pending (global first) 2").count(),
        3
    );
    assert!(first.contains("sameHeads = refl , refl"));
    assert!(second.contains("noSharedReply together = invalid"));

    // Exposing the definition makes the two calls reduce to x and x
    // in the original program, but to y and 0 in the replacement.
    let reveal = |s: &str| s.replace("fn capture", "open fn capture");
    assert!(project(&reveal(src), Convert).is_some());
    assert!(project(&reveal(&changed), Mismatch).is_some());
}

#[test]
fn an_earlier_guard_can_hide_the_bad_leaf_from_every_ordered_run() {
    let src = "module inner {
        fn hidden(b: Bool) -> Bool { b }
        pub open fn test(b: Bool) -> Bool { hidden(b) }
    }
    fn@<u> pick[C: Bool -> Type@<u>](b: Bool, k: (i: Bool) -> C(i)) -> C(b) {
        match b {
            _ when inner.test(b) => k(b),
            _ => match b { Bool.True {} when inner.test(b) => k(false), _ => k(b), },
        }
    }";
    let bad = project(src, Shadowed).unwrap();
    assert!(bad.contains("failed-path localFailure ≡ (1 ∷ 0 ∷ [])"));
    assert!(bad.contains("AtInput (Motive.typed-at tt)"));
    assert!(bad.contains("separation = Motive.separates orderedResult counter"));
    let fixed = project(&src.replace("k(false)", "k(b)"), Convert).unwrap();
    assert!(fixed.contains("AtInput Open.typed"));
    assert!(!fixed.contains("Motive.typed-at"));
}

#[test]
fn a_dependent_prefix_uses_the_exact_fields_and_stops_at_the_bad_operand() {
    let src = "fn@<u, v> relay[
        B: Int -> Type@<u>, D: (i: Int, x: B(i)) -> Type@<v + 1>,
        C: (i: Int, x: B(i), y: D(i, x)) -> Type@<u>,
    ](a: Int, b: Int, p: B(a), q: D(a, p),
      k: (i: Int, x: B(i), y: D(i, x)) -> C(i, x, y)) -> C(a, p, q) {
        k(a, p, q)
    }";
    let good = project(src, Convert).unwrap();
    assert!(good.contains("Parameters.Trace (((0 , ([]) , true) ∷ (1 , (0 ∷ []) , true) ∷ (2 , (0 ∷ 1 ∷ []) , true) ∷ []) ∷ [])"));
    assert!(good.contains("fieldCount = 2"));
    assert!(
        good.contains("BranchKernel.Recursive group edges problem certified signature (Positions.Suffix.verify signature layout tt)")
    );
    assert!(good.contains("answer3 : Final3.actual ≡ (O.use 0 ((O.arg 0) ∷ (O.arg 1) ∷ []))"));
    assert!(good.contains("Family.WithFields fieldCount refl"));
    let bad = src.replace("k(a, p, q)", "k(b, p, q)");
    let failure = project(&bad, Mismatch).unwrap();
    assert!(failure.contains("Parameters.Trace (((0 , ([]) , false) ∷ []) ∷ [])"));
    assert!(!failure.contains("fieldChecks = Parameters.complete-check"));

    // A locally rebound p can have the same name and a convertible
    // type. The forwarding result requires the original slot.
    let rebound = src.replace("k(a, p, q)", "let p = p; k(a, p, q)");
    assert!(checked_module(&parse(&rebound).unwrap()).is_ok());
    assert!(project(&rebound, Convert).is_none());

    // Two well-formed telescopes need not describe the same header.
    let module = parse(src).unwrap();
    let checker = checked_module(&module).unwrap();
    let altered = parse(&src.replace("v + 1", "v")).unwrap();
    assert!(checked_module(&altered).is_ok());
    let changed = syntax(&altered.items).unwrap();
    assert!(changed.indexed.unwrap().header(&checker).is_none());
}

#[test]
fn a_recursive_result_keeps_its_single_dependent_argument() {
    let src = "fn latest(xs: List[Int], seed: Int) -> Int {
        match xs {
            List[Int].Empty {} => seed,
            List[Int].Item { value: let x, rest: let tail } => latest(tail, x),
        }
    }
    fn@<u, v> deliver[B: Int -> Type@<u>, C: (i: Int, x: B(i)) -> Type@<v>](
        xs: List[Int], seed: Int, p: B(latest(xs, seed)), k: (i: Int, x: B(i)) -> C(i, x),
    ) -> C(latest(xs, seed), p) {
        match xs {
            List[Int].Empty {} => k(seed, p),
            List[Int].Item { value: let x, rest: let tail } => deliver[B, C](tail, x, p, k),
        }
    }";
    let good = project(src, Convert).unwrap();
    assert_eq!(
        good.matches("(0 , ([]) , true) ∷ (1 , (0 ∷ []) , true)")
            .count(),
        2
    );
    assert!(good.contains("fieldCount = 1"));
    assert!(good.contains("Recursion.with-fields fieldCount"));
    assert!(good.contains(
        "BranchKernel.Recursive group edges problem certified signature Execution.suffix"
    ));
    assert!(good.contains("answer3 : Final3.actual ≡ (O.use 0 "));
    assert!(good.contains("Family.WithFields fieldCount refl"));

    let changed = src.replace("(tail, x, p, k)", "(tail, seed, p, k)");
    let bad = project(&changed, Mismatch).unwrap();
    assert!(bad.contains("failed-path localFailure ≡ (1 ∷ [])"));
    assert!(bad.contains("fieldChecks = Parameters.failed-check localFailure"));
    assert!(!bad.contains("Family.WithFields"));
}

#[test]
fn an_unvisited_recursive_call_has_no_transfer() {
    let src = "fn@<u> relay[C: Int -> Type@<u>](
        xs: List[Int], a: Int, b: Int, k: (i: Int) -> C(i),
    ) -> C(a) {
        match xs {
            List[Int].Empty {} => k(a),
            List[Int].Item { rest: let ys, ... } => relay[C](ys, a, b, k),
        }
    }";
    let good = project(src, Convert).unwrap();
    assert!(good.contains("Positions.again ((var 0) ∷ (var 2) ∷ (var 3) ∷ [])"));
    assert!(good.contains("fieldCount = 0"));
    assert!(good.contains("Family.WithFields fieldCount refl using (module Bind; module Supply;"));
    assert!(good.contains("Recursion.with-fields fieldCount"));
    assert!(good.contains(
        "BranchKernel.Recursive group edges problem certified signature Execution.suffix"
    ));
    assert!(good.contains("answer3 : Final3.actual ≡ (O.use 0 "));
    let bad = project(&src.replace("=> k(a)", "=> k(b)"), Mismatch).unwrap();
    assert!(bad.contains("Positions.deferred"));
    assert!(!bad.contains("Transfers.Verified"));
    let changed = src.replace("ys, a, b, k)", "ys, a, b, n => k(n))");
    let moved = project(&changed, Convert).unwrap();
    assert!(moved.contains("O.lambda (O.use 0"));
    assert!(moved.contains("Recursion.dependent signature"));
}

// A fixed leading index isolates the dependent substitution here.
// The paired conformance cases also change the index expression.
const TRANSFER: &str = "fn@<u, v, w> relay[
        B: Int -> Type@<u>,
        D: (i: Int, x: B(i)) -> Type@<v>,
        C: (i: Int, x: B(i), y: D(i, x)) -> Type@<w>,
    ](
        xs: List[Int], n: Int, p: B(n), q: D(n, p),
        change: (i: Int, x: B(i)) -> B(i),
        copy: (i: Int, x: B(i), y: D(i, x)) -> D(i, change(i, x)),
        read: (i: Int, x: B(i), y: D(i, x)) -> C(i, x, y),
        k: (i: Int, x: B(i), y: D(i, x)) -> C(i, change(i, x), copy(i, x, y)),
    ) -> C(n, change(n, p), copy(n, p, q)) {
        match xs {
            List[Int].Empty {} => k(n, p, q),
            List[Int].Item { rest: let ys, ... } =>
                relay[B, D, C](ys, n, change(n, p), copy(n, p, q),
                    (i, a) => a, (i, a, b) => b, read, read),
        }
    }";

#[test]
fn rewritten_fields_and_operations() {
    let trace = project(TRANSFER, Convert).expect("changed callback and dependent fields");
    assert!(trace.contains("O.signature fieldCount 2"));
    assert!(trace.contains("Positions.passing"));
    assert!(trace.contains("O.lambda (O.arg 0)"));
    assert!(trace.contains(
        "BranchKernel.Recursive group edges problem certified signature Execution.suffix"
    ));
    assert!(trace.contains("answer0 : Final0.actual ≡ (O.use 3 "));
    assert!(trace.contains("answer3 : Final3.actual ≡ (O.use 2 "));
}

#[test]
fn a_direct_application_is_the_one_site_case() {
    let (header, _) = TRANSFER.split_once("match xs").unwrap();
    let trace = project(&format!("{header}k(n, p, q) }}"), Convert).unwrap();
    assert!(
        trace.contains("BranchKernel.Recursive group edges problem certified signature (Positions.Suffix.verify signature layout tt)")
    );
    assert!(!trace.contains("Transfers.Verified"));
    assert!(trace.contains("returnedIndex0 : Final0.output-index"));
    assert!(trace.contains("answer3 : Final3.actual ≡ (O.use 3 "));
}

#[test]
fn reindexing_checks_both_a_named_family_and_a_replacement_body() {
    let body = "(i, a, b) => read(i, change(i, a), b)";
    let src = TRANSFER
        .replace(
            "relay[B, D, C]",
            "relay[B, (i, a) => D(i, change(i, a)), (i, a, b) => C(i, change(i, a), b)]",
        )
        .replace("ys, n, change(n, p),", "ys, n, p,")
        .replace("read, read)", &format!("{body}, {body})"));
    let trace = project(&src, Convert).unwrap();
    assert!(trace.contains("Positions.reindex"));
    assert!(trace.contains("O.named 0"));
    assert!(trace.contains("O.computed ((O.use 0 "));
    let fail = project(&src.replacen(body, "read", 1), BadSubstitution).unwrap();
    assert!(fail.contains("Suffix.failure ≡ hit ((1 ∷ []) , (O.operand-at 4))"));
}

#[test]
fn the_first_failed_substitution_has_no_result_or_descent() {
    for (from, to, ordinal) in [
        ("copy(n, p, q),", "q,", 1),
        ("(i, a, b) => b,", "copy,", 3),
        ("read, read)", "read, k)", 5),
        ("ys, n, change(n, p), copy(n, p, q),", "ys, n, p, q,", 6),
    ] {
        let src = TRANSFER.replace(from, to);
        assert_eq!(
            checked_module(&parse(&src).unwrap()).err().unwrap().code,
            "type_mismatch"
        );
        let trace = project(&src, BadSubstitution)
            .unwrap_or_else(|| panic!("expected failure at {ordinal}"));
        assert!(trace.contains(&format!(
            "Suffix.failure ≡ hit ((1 ∷ []) , (O.operand-at {ordinal}))"
        )));
        assert!(trace.contains("noTransfer : ¬ Suffix.Typed"));
        assert!(!trace.contains("Transfers.Verified"));
        assert!(!trace.contains("answer0"));
    }
}

#[test]
fn an_invalid_family_precedes_the_explicit_arguments() {
    let src = TRANSFER.replace(
        "relay[B, D, C]",
        "relay[B, (i, a) => D(i, change(i, a)), C]",
    );
    for text in [&src, &src.replace("change(n, p), copy(n, p, q),", "q, p,")] {
        let trace = project(text, BadSubstitution).expect("the third family has the old domain");
        assert!(trace.contains("Positions.preparing"));
        assert!(trace.contains("Suffix.failure ≡ hit ((1 ∷ []) , (O.family-at 2))"));
        assert!(trace.contains("noArguments = Suffix.no-arguments"));
        assert!(!trace.contains("Transfers.Verified"));
        assert!(!trace.contains("answer0"));
    }
}

#[test]
fn a_replacement_can_use_old_operations_but_cannot_capture_the_wrong_fibre() {
    let src = "fn@<u, v> relay[B: Int -> Type@<u>, C: Int -> Type@<v>](
        xs: List[Int], n: Int, p: B(n),
        step: (i: Int, a: B(i)) -> B(i), k: (i: Int, a: B(i)) -> C(i),
    ) -> C(n) {
        match xs {
            List[Int].Empty {} => k(n, p),
            List[Int].Item { rest: let ys, ... } =>
                relay[B, C](ys, n, step(n, p), (i, a) => step(i, step(i, a)), (i, a) => k(i, step(i, a))),
        }
    }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("Saved.source"));
    assert!(trace.contains("answer3"));
    assert!(project(&src.replace("k(i, step(i, a))", "k(i, p)"), Convert).is_none());
    assert!(project(&src.replace("(ys, n,", "(xs, n,"), Convert).is_none());
}

#[test]
fn a_recursive_index_keeps_its_explicit_or_inferred_instance() {
    let src = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn@<u> relay[C: Int -> Type@<u>](
            xs: List[Int], a: Int, k: (i: Int) -> C(i),
        ) -> C(keep(a)) {
            match xs {
                List[Int].Empty {} => k(a),
                List[Int].Item { rest: let ys, ... } => relay[C](ys, a, k),
            }
        }";
    let inferred = project(src, Convert).unwrap();
    let explicit = src.replace("keep(a)", "keep[Int](a)");
    assert_eq!(project(&explicit, Convert).unwrap(), inferred);
    assert!(project(&src.replace("keep(a)", "keep[Bool](a)"), Convert).is_none());
}

#[test]
fn a_guarded_result_keeps_pattern_and_guard_slots_local_to_their_arm() {
    let src = "fn take(xs: List[Int], seed: Int) -> Int {
        match xs {
            List[Int].Item { value: let x, rest: let ys } when (let y = x) => take(ys, y),
            _ => seed,
        }
    }
    fn@<u> apply[C: Int -> Type@<u>](xs: List[Int], seed: Int, k: (i: Int) -> C(i))
        -> C(match xs {
            List[Int].Item { value: let x, rest: let ys } when (let y = x) => { let z = y; take(ys, z) },
            _ => seed,
        }) {
        match xs {
            List[Int].Item { value: let x, rest: let ys } => apply[C](ys, x, k),
            List[Int].Empty {} => k(seed),
        }
    }";
    let good = project(src, Convert).unwrap();
    let renamed = src.replace(
        "value: let x, rest: let ys } when (let y = x)",
        "value: let n, rest: let ys } when (let y = n)",
    );
    assert_eq!(project(&renamed, Convert).unwrap(), good);
    let wrong = src.replace("apply[C](ys, x, k)", "apply[C](ys, seed, k)");
    assert!(project(&wrong, Mismatch).is_some());
    // The wildcard supplies no constructor for the result match.
    let fallback = src.replace("List[Int].Empty {} => k(seed)", "_ => k(seed)");
    let trace = project(&fallback, Mismatch).unwrap();
    assert!(trace.contains("failed-path localFailure ≡ (1 ∷ [])"));
}

#[test]
fn a_recursive_actual_stays_free_under_tuple_and_lambda_binders() {
    let src = "fn at(f: Int -> Int, i: Int) -> Int { f(i) }
    fn@<u> retain[C: Int -> Type@<u>](
        xs: List[Int], seed: Int, b: Bool, k: (i: Int) -> C(i),
    ) -> C(if b { let (let x, let y) = (0, 1); at((x: Int) => seed, y) } else { 0 }) {
        match xs {
            List[Int].Empty {} => match b { Bool.True {} => k(seed), Bool.False {} => k(0) },
            List[Int].Item { rest: let tail, ... } => { let x = seed; retain[C](tail, x, b, k) },
        }
    }";
    // The recursive result replaces seed with the x bound in the
    // caller. Both binders named x in the index must leave it free.
    let good = project(src, Convert).unwrap();
    let renamed = src.replace(
        "let x = seed; retain[C](tail, x",
        "let n = seed; retain[C](tail, n",
    );
    assert_eq!(project(&renamed, Convert).unwrap(), good);
    let captured = src.replace("=> seed, y)", "=> x, y)");
    assert!(project(&captured, Mismatch).is_some());
}

#[test]
fn neutral_comparison_exhaustion_still_allows_a_checked_induction() {
    let src = "fn keep(xs: List[Int], a: Int, b: Int) -> Int {
        match xs {
            List[Int].Empty {} => a,
            List[Int].Item { rest: let tail, ... } => keep(tail, a, b),
        }
    }
    fn proof(xs: List[Int], a: Int, b: Int) -> (keep(xs, a, b) ~= keep(xs, a, 0)) {
        match xs {
            List[Int].Empty {} => refl(a),
            List[Int].Item { rest: let tail, ... } => proof(tail, a, b),
        }
    }";
    let output = project(src, Convert).unwrap();
    let comparison = output
        .lines()
        .find(|l| l.starts_with("  comparisonOpen :"))
        .unwrap();
    let budget = crate::normalize::EXPANSIONS;
    assert!(comparison.contains(&format!("ReadOpen.cutoff-at (({budget} , {budget} , 1)")));
    assert!(!comparison.contains("decided false"));
    assert!(output.contains("full = Established.universal"));
    let bare = src.replace("proof(tail, a, b)", "refl(keep(tail, a, b))");
    let error = checked_module(&parse(&bare).unwrap()).err().unwrap();
    assert_eq!(error.code, "type_mismatch");
    assert!(project(&bare, Mismatch).is_none());
}

#[test]
fn the_second_endpoint_follows_the_actual_recursive_arguments() {
    let src = "fn hold(xs: List[Int], seed: Int, spare: Int) -> Int {
        match xs {
            List[Int].Empty {} => seed,
            List[Int].Item { rest: let tail, ... } => hold(tail, seed, spare),
        }
    }
    fn proof(xs: List[Int], seed: Int, spare: Int) -> (seed ~= hold(xs, seed, spare)) {
        match xs {
            List[Int].Empty {} => refl(seed),
            List[Int].Item { rest: let tail, ... } => proof(tail, seed, spare),
        }
    }";
    let good = project(src, Convert).unwrap();
    assert!(good.contains("Endpoint.Proven (Open.other-end resultTyping)"));
    // Choosing directly from the projection would compare seed with
    // itself at every call, even though the kernel proves the full Id.
    assert!(good.contains("module Result = Family.Equation (Query.right-end problem) full"));
    assert!(good.contains("module OnCaller = Checking.Written 4096 tt accessOpen"));
    assert!(good.contains("module Chosen = Result.Chosen OnCaller.observation"));
    // On a neutral tail, comparing the two recursive hold bodies
    // consumes the comparison budget. A diagnostic by itself cannot
    // certify either endpoint as unequal.
    let changed = src.replace("proof(tail, seed, spare)", "proof(tail, seed, 0)");
    let module = parse(&changed).unwrap();
    let source = syntax(&module.items).unwrap();
    let (checked, trace) = local::Trace::run(&module, &source);
    assert_eq!(checked.err().unwrap().code, "type_mismatch");
    assert!(trace.validate(Some(1)).is_none());

    // If hold actually returns spare in this arm the comparison is
    // decisive. Only the right endpoint disagrees.
    let reads_spare = changed.replace("=> hold(tail, seed, spare)", "=> spare");
    let bad = project(&reads_spare, Mismatch).unwrap();
    assert!(bad.contains("true , false) ∷ [])"));
    assert!(bad.contains("badResult = Return.denied localFailure"));
}

#[test]
fn tuple_views_must_project_both_fields_of_the_same_literal_in_order() {
    let pair = |a, b| {
        T::from(Form::Record(
            T::named("#tuple"),
            vec![("0".into(), a), ("1".into(), b)],
        ))
    };
    let (x, y, v) = (T::local("x"), T::local("y"), T::local("v"));
    let view = |x, y| {
        T::from(Form::Let(
            "v".into(),
            pair(T::local("x"), T::local("y")),
            pair(x, y),
        ))
    };
    let (first, second) = (v.select("0"), v.select("1"));
    assert_eq!(
        project::tuple(&view(first.clone(), second.clone()), 2),
        Some([("0".into(), x.clone()), ("1".into(), y.clone())].as_slice())
    );
    for bad in [
        view(second.clone(), first.clone()),
        view(first.clone(), first.clone()),
        view(x.select("0"), second.clone()),
        view(first.clone(), second.call(vec![y.clone()])),
        Form::Let("v".into(), x, pair(first, second)).into(),
    ] {
        assert!(project::tuple(&bad, 2).is_none());
    }
}

#[test]
fn tuple_refinement_preserves_field_positions() {
    let src = "fn first(p: (: Int, : Int)) -> Int {
        match p { (let x, _) => x }
    }
    fn proof(p: (: Int, : Int)) -> (first(p) ~= first(p)) {
        match p { (let x, let y) => refl(x) }
    }";
    assert!(project(src, Convert).is_some());
    let second = src.replace("refl(x)", "refl(y)");
    assert!(project(&second, Mismatch).is_some());
}

#[test]
fn identical_types_still_require_the_source_binder_order() {
    let src = "fn proof(x: Bool, i: Int, j: Int) -> (i ~= i) {
        let (let x, let y) = (i, j);
        refl(x)
    }";
    let module = parse(src).unwrap();
    let source = syntax(&module.items).unwrap();
    let (checked, leaves) = local::Trace::run(&module, &source);
    assert!(checked.is_ok());
    let visits = leaves.validate(None).unwrap();
    let mut groups = source.leaves[0].groups.clone();
    let int = T::builtin("Int");
    let bool_ty = T::builtin("Bool");
    assert_eq!(
        visits[0]
            .telescope(&groups)
            .map(|ts| ts.into_iter().map(|(_, t)| t).collect::<Vec<_>>()),
        Some(vec![&int, &int, &bool_ty, &int, &int])
    );
    assert!(visits[0].telescope(&groups[1..]).is_none());
    groups[1].swap(0, 1);
    assert!(visits[0].telescope(&groups).is_none());
}

#[test]
fn only_direct_reads_of_captured_inputs_get_a_closure_descent() {
    let src = "fn nested(f: Bool -> Bool, g: Bool -> Bool) -> Bool -> Bool -> Bool {
        x => {
            let saved = g;
            y => match f(x) {
                Bool.True {} => { let f = g; f(saved(y)) },
                _ => g(y),
            }
        }
    }";
    let module = parse(src).unwrap();
    let image = checked_module(&module).unwrap();
    let group = program(&module.items, &image, []).unwrap();
    // The inner f shadows a parameter. saved was captured but is an alias.
    assert_eq!(group.graph.captures, [vec![Some(1), None, None, Some(0)]]);
}

#[test]
fn a_solved_cycle_keeps_the_inputs_of_both_captured_calls() {
    let src = "fn down(n: Nat, use: Bool -> Bool) -> Bool {
        match n {
            Nat.Zero {} => use(true),
            Nat.Succ { previous: let k } => down(k, x => use(use(x))),
        }
    }";
    let module = parse(src).unwrap();
    let image = checked_module(&module).unwrap();
    let group = program(&module.items, &image, []).unwrap();
    let [cycle] = group.graph.cycles.as_slice() else {
        panic!("expected a single closure cycle")
    };
    assert_eq!(cycle.size, 1);
    assert_eq!(cycle.edges.len(), 2);
    for edge in &cycle.edges {
        assert_eq!((edge.from, edge.to), (0, 0));
        assert_eq!(edge.sources.len(), 1);
        let input = match edge.sources.first().copied() {
            Some((0, 1, 0)) => None,        // outer call
            Some((0, 2, 0)) => Some(false), // inner call
            _ => panic!("unexpected call position"),
        };
        assert_eq!(edge.matrix, [[input, None], [None, Some(true)]]);
    }
    assert!(group.out.contains("decreasing0 = Cycle0.well-founded tt"));

    // The solver merges identical matrices. Two lexical sites can
    // then explain one edge. Both need independent certificates.
    let repeated = src.replace(
        "use(use(x))",
        "match use(x) { Bool.True {} => use(x), _ => x }",
    );
    let module = parse(&repeated).unwrap();
    let image = checked_module(&module).unwrap();
    let group = program(&module.items, &image, []).unwrap();
    let cycles = group.graph.cycles;
    assert_eq!(cycles.len(), 1);
    let [edge] = cycles[0].edges.as_slice() else {
        panic!("identical matrices must coalesce")
    };
    assert_eq!(edge.sources, [(0, 1, 0), (0, 2, 0)].into());
    assert!(group.out.contains("strictCalls first 1 0 refl"));
    assert!(group.out.contains("strictCalls first 2 0 refl"));
}

#[test]
fn a_destructuring_let_preserves_outer_positions_and_the_error_path() {
    let src = "fn keep(x: Int) -> Int { x }
    fn proof(x: Int, y: Int) -> (keep(x) ~= x) {
        let pair = (y, x);
        let (let x, let y) = pair;
        refl(y)
    }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("(let-in (put tuple (var 1) (var 0))"));
    assert!(trace.contains("(arm (fields tuple bind bind) done (var 1) end)"));
    let wrong = src.replace("refl(y)", "refl(x)");
    let trace = project(&wrong, Mismatch).unwrap();
    assert!(trace.contains("Cases.local (Cases.nested (Cases.this Cases.original))"));
    assert!(trace.contains("(arm (fields tuple bind bind) done (var 0) end)"));
    assert!(trace.contains("invalid = Test0.counterexample arguments0 evidence0 verdict0"));
}

#[test]
fn a_nested_case_refines_only_the_scrutinized_local() {
    let src = "fn single(xs: List[Int]) -> Int {
        match xs {
            List[Int].Item { value: let x, rest: List[Int].Empty {} } => x,
            _ => 9,
        }
    }
    fn proof(xs: List[Int], ys: List[Int]) -> (single(xs) ~= single(xs)) {
        match xs {
            List[Int].Item { value: let x, rest: List[Int].Empty {} } => refl(x),
            _ => refl(single(xs)),
        }
    }";
    let check = |s: &str| checked_module(&parse(s).unwrap());
    assert!(
        project(src, Convert)
            .unwrap()
            .contains("Family.Ordered using (proof")
    );
    for bad in [
        src.replace("refl(x)", "refl(9)"),
        src.replace("single(xs) ~= single(xs)", "single(xs) ~= single(ys)"),
        src.replace(
            "rest: List[Int].Empty {} } => refl(x)",
            "rest: _ } => refl(x)",
        ),
    ] {
        assert_eq!(check(&bad).err().unwrap().code, "type_mismatch");
    }
    // Every probe supplies xs and ys with the same contents. Even then
    // a rejected arm requires an independent counterexample in Agda.
    for (i, witness) in ["refl(x)", "refl(single(xs))"].into_iter().enumerate() {
        let wrong = src.replace(witness, "refl(single(ys))");
        let trace = project(&wrong, Mismatch).unwrap();
        assert_eq!(trace.matches(".accept evidence").count(), 4);
        assert!(trace.contains(&format!("failed-path localFailure ≡ ({i} ∷ [])")));
        assert!(trace.contains("Motive.find"));
    }
    // Failure of an unrelated declaration must never discharge a
    // negative conversion obligation in the observer.
    let unrelated = src.replace("=> x,", "=> false,");
    assert!(project(&unrelated, Mismatch).is_none());
}

#[test]
fn residual_integer_facts_are_local_to_the_failed_test() {
    let src = "fn choose(n: Int) -> Int {
        match n { 0 => 42, 2 => 15, _ => n }
    }
    fn proof(x: Int, y: Int) -> (choose(x) ~= choose(x)) {
        match x { 0 => refl(42), 2 => refl(15), _ => refl(x) }
    }";
    let check = |s: &str| checked_module(&parse(s).unwrap());
    let named = src.replace("_ => refl(x)", "let rest => refl(rest)");
    for text in [src, &named] {
        assert!(project(text, Convert).unwrap().contains("Cases.verify"));
        let guarded = text.replace("0 => refl(42)", "0 when false => refl(42)");
        let trace = project(&guarded, Mismatch).unwrap();
        // The failed guard leaves 0 available to the last row. The
        // unguarded 2 stays excluded, even in the focused check.
        assert!(trace.contains("verdict0 = Test0.reject"));
        assert!(trace.contains("verdict2 = Test2.accept"));
    }
    for bad in [
        src.replace("2 => refl(15), ", ""),
        src.replace(
            "match x { 0 => refl(42), 2 => refl(15), _ => refl(x)",
            "match y { 0 => refl(choose(x)), 2 => refl(choose(x)), _ => refl(x)",
        ),
        src.replace("_ => refl(x)", "_ => refl(42)"),
    ] {
        assert_eq!(check(&bad).err().unwrap().code, "type_mismatch");
    }
}

#[test]
fn one_unknown_test_blocks_the_entire_match() {
    let src = "fn tag(xs: List[Int]) -> Int {
        match xs { List[Int].Item { value: 3, ... } => 8, _ => 2 }
    }
    fn proof(x: Int) -> (tag([x]) ~= 2) { refl(2) }";
    let open = project(src, Blocked).unwrap();
    assert!(open.contains("Test.blocked-left"));
    assert!(project(src, Mismatch).is_none());
    let closed = src.replace("[x]", "[3]");
    assert!(project(&closed, Blocked).is_none());
    let mismatch = project(&closed, Mismatch).unwrap();
    assert!(mismatch.contains("false , false , true)"));
    assert!(mismatch.contains("headRefutation"));
}

#[test]
fn a_later_mismatch_cannot_rescue_a_blocked_first_test() {
    let fields = "rest: List[Int].Empty {}, value: 0";
    let src = format!(
        "fn test(xs: List[Int]) -> Int {{
        match xs {{ List[Int].Item {{ {fields} }} => 1, _ => 2 }}
    }}
    fn proof(x: Int) -> (test([x, 1]) ~= 2) {{ refl(2) }}"
    );
    let trace = project(&src, Convert).unwrap();
    assert!(trace.contains("(swapped item (annotated (list int) empty) (number (pos 0)))"));
    assert!(
        trace.contains(
            "observed0 : Test.report evidence0 ≡ ((((inl (first , true)) ∷ (inr 1) ∷ [])"
        )
    );
    let blocked = src.replace(fields, "value: 0, rest: List[Int].Empty {}");
    assert!(project(&blocked, Convert).is_none());
    let trace = project(&blocked, PointwiseOnly).unwrap();
    assert!(trace.contains("(fields item (number (pos 0)) (annotated (list int) empty))"));
    assert!(trace.contains("Test.blocked-left"));
    assert!(trace.contains("instantiated = General.pointwise tt"));
    assert!(trace.contains("noReflection"));
    assert!(!trace.contains("actual : K.Tm"));
    // Now substituting zero genuinely changes the outcome.
    let wrong = blocked.replace("[x, 1]", "[x]");
    assert!(project(&wrong, PointwiseOnly).is_none());
    assert!(
        project(&wrong, Blocked)
            .unwrap()
            .contains("invalid = Test0.counterexample arguments0 evidence0 verdict0")
    );
}

#[test]
fn failure_keeps_the_original_branch_scope_and_stops_at_the_reported_leaf() {
    let fields = "enabled: Bool.True {}, items: List[Int].Item { ... }";
    let src = format!(
        "type Batch {{ cases {{
            Missing;
            Ready {{ pub field items: List[Int]; pub field enabled: Bool; }}
        }} }}
        fn result(b: Batch) -> Int {{
            match b {{ Batch.Ready {{ {fields} }} => 1, _ => 2 }}
        }}
        fn proof(b: Batch) -> (result(b) ~= result(b)) {{
            match b {{
                Batch.Missing {{}} => refl(2),
                Batch.Ready {{ enabled: Bool.False {{}}, ... }} => refl(2),
                Batch.Ready {{ items: List[Int].Empty {{}}, enabled: Bool.True {{}} }} => refl(2),
                Batch.Ready {{ {fields} }} => refl(1),
            }}
        }}"
    );
    let good = project(&src, Convert).unwrap();
    assert!(good.contains("Checking.immediate 4096 tt localProof tt"));
    assert!(good.contains("Open.report localProof"));
    assert!(good.contains("module Chosen = Family.Chosen OnCaller.observation"));
    assert!(good.contains("module Branch = Family.AtSite using (proof"));
    assert!(good.contains("module Samples = Family.Examples tt"));
    let blocked = src.replacen(
        fields,
        "items: List[Int].Item { ... }, enabled: Bool.True {}",
        1,
    );
    assert!(project(&blocked, Convert).is_none());
    let trace = project(&blocked, BlockedArm).unwrap();
    assert!(
        trace.contains(
            "sourcePaths : Open.paths ≡ ((0 ∷ []) ∷ (1 ∷ []) ∷ (2 ∷ []) ∷ (3 ∷ []) ∷ [])"
        )
    );
    assert!(trace.contains("failed-path localFailure ≡ (1 ∷ [])"));
    let scope = "((sum unit (product (list int) bool)) ∷ [])";
    assert!(trace.contains(&format!(
        "failed-report localFailure ≡ (({scope} , true , true) ∷ ({scope} , false , false) ∷ [])"
    )));
    assert!(trace.contains("Open.stuck (there here) tt"));
    assert!(trace.contains("Checking.Written 4096 tt accessOpen"));
    assert!(!trace.contains("module Chosen ="));
    assert!(!trace.contains("Family.Ordered using (proof"));
    assert!(!trace.contains("Family.AtSite using (proof"));
    assert!(!trace.contains("Family.Examples"));
}

#[test]
fn written_bindings_reconstruct_fields_in_declaration_order() {
    let src = "type Message { cases {
        Empty;
        Three { pub field a: Int; pub field b: Int; pub field c: Int; }
    } }
    fn pick(m: Message) -> Int {
        match m {
            Message.Three { c: let z, b: let y, a: let x } => x,
            _ => 0,
        }
    }
    fn proof(i: Int, j: Int) -> (pick(Message.Three { a: i, b: j, c: j }) ~= i) { refl(i) }";
    for (written, first, then, x) in [
        ("a: let x, b: let y, c: let z", "fields", "fields", 0),
        ("a: let x, c: let z, b: let y", "fields", "swapped", 0),
        (
            "b: let y, a: let x, c: let z",
            "ordered (column 1 1)",
            "fields",
            1,
        ),
        (
            "b: let y, c: let z, a: let x",
            "ordered (column 1 1)",
            "swapped",
            2,
        ),
        (
            "c: let z, a: let x, b: let y",
            "ordered (column 2 0)",
            "fields",
            1,
        ),
        (
            "c: let z, b: let y, a: let x",
            "ordered (column 2 0)",
            "swapped",
            2,
        ),
    ] {
        let source = src.replace("c: let z, b: let y, a: let x", written);
        let trace = project(&source, Convert).unwrap();
        assert!(trace.contains(&format!("({first} tuple bind ({then} tuple bind bind))")));
        assert!(trace.contains(&format!("done (var {x})")));
    }
    assert!(project(&src.replace("=> x,", "=> z,"), Mismatch).is_some());
}

#[test]
fn nominal_inputs_keep_their_tag_and_independent_field_values() {
    let src = "type Index { cases {
        Missing;
        Solo { pub field value: Int; }
        Batch { pub field a: Int; pub field flags: List[Bool]; pub field b: Int; }
    } }
    fn pick(t: Index) -> Int {
        match t {
            Index.Missing {} => 0,
            Index.Solo { value: let n } => n,
            Index.Batch { a: let x, ... } => x,
        }
    }
    fn proof(t: Index) -> (pick(t) ~= pick(t)) {
        match t {
            Index.Missing {} => refl(0),
            Index.Solo { value: let n } => refl(n),
            Index.Batch { b: let y, a: let x, ... } => refl(x),
        }
    }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("Motive.Sample ((wrap left one)"));
    assert!(trace.contains("Motive.Sample ((wrap right (wrap left (lit (neg 0)))"));
    assert!(trace.contains("Motive.Sample ((wrap right (wrap right (pack tuple (lit (pos 2))"));
    assert!(trace.contains("(pack item (flag true) (pack item (flag false) none)) (lit (pos 4))"));
    let bad = src.replace("refl(x)", "refl(y)");
    let trace = project(&bad, Mismatch).unwrap();
    assert!(trace.contains("verdict1 = Test1.accept"));
    assert!(trace.contains("verdict2 = Test2.reject"));
    assert!(trace.contains("sameBranch : Motive.selected-path ≡ Open.failed-path localFailure"));
    assert!(trace.contains("invalid = Test2.counterexample arguments2 evidence2 verdict2"));
}

#[test]
fn exposing_a_nested_arm_moves_each_guard_and_fallback_once() {
    let src = "fn pick(x: Int, y: Int, b: Bool) -> Int {
        match x {
            0 when b => 0,
            1 => 1,
            2 when b => 2,
            let n when b => match y { 0 when b => n, 1 => x, _ => y },
            _ => x,
        }
    }";
    let checked = checked_module(&parse(src).unwrap()).unwrap();
    let (_, body, _) = function(&checked.report.image.definitions["#root.pick"]).unwrap();
    let Form::Match(x, arms) = &**body else {
        panic!()
    };
    let Form::Match(y, inner) = &**arms[3].1.unblock() else {
        panic!()
    };

    // An already first row stays in place even if its guard can fail.
    assert_eq!(expose(body, &[0]).unwrap().term, *body);
    // Only the unguarded 1 excludes a value from n. The other tests
    // are retried in source order if the selected guard fails.
    let mut rows = arms.clone();
    let (head, _) = rows.remove(3);
    let mut nested = inner.clone();
    nested.swap(0, 1);
    rows.swap(0, 1);
    rows.insert(1, (head, Form::Match(y.clone(), nested).into()));
    let expected = Form::Match(x.clone(), rows);
    let focused = expose(body, &[3, 1]).unwrap();
    assert_eq!(focused.term, T::from(expected));
    assert_eq!(
        focused.order,
        "((1 ∷ 3 ∷ 0 ∷ 2 ∷ 4 ∷ []) ∷ ((1 ∷ 0 ∷ 2 ∷ []) ∷ []))"
    );
}

#[test]
fn the_rejected_path_preserves_guards_and_reaches_a_shadowed_arm() {
    let src = "fn choose(b: Bool, x: Int) -> Int { x }
    fn proof(b: Bool, x: Int, y: Int) -> (choose(b, x) ~= x) {
        match b {
            _ => refl(x),
            Bool.True {} => match y { 0 when false => refl(x), _ => refl(y) },
        }
    }";
    let trace = project(src, Mismatch).unwrap();
    let path = trace
        .lines()
        .find(|s| s.contains("Arms.For.Branch group edges problem layout"))
        .unwrap();
    assert_eq!(path.matches("Cases.later").count(), 2);
    assert!(trace.contains("rowOrder : Motive.row-order ≡ ((1 ∷ 0 ∷ []) ∷ ((1 ∷ 0 ∷ []) ∷ []))"));
    assert!(trace.contains("(check (test true) (bit false) done)"));
    assert!(trace.contains("invalid = Test0.counterexample arguments0 evidence0 verdict0"));
    assert!(trace.contains("true , false , false)"));
}

#[test]
fn failed_guards_discard_bindings_and_record_only_committed_rows() {
    let src = "type Token { cases {
        Missing;
        One { pub field x: Int; pub field keep: Bool; }
        Many { pub field xs: List[Int]; }
    } }
    fn read(t: Token) -> Int {
        match t {
            Token.One { x: let n, keep: let b } when b => { let v = n; v },
            Token.One { ... } => 7,
            Token.Many { xs: List[Int].Item { value: let x, ... } } => x,
            _ => 0,
        }
    }
    fn proof(x: Int) -> (
        [read(Token.One { x: x, keep: false }), read(Token.One { x: x, keep: true }),
         read(Token.Many { xs: [x] }), read(Token.Missing {})] ~= [7, x, x, 0]
    ) { refl([7, x, x, 0]) }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("(fields tuple omitted omitted)"));
    assert!(trace.contains("(let-in (var 0) (var 0))"));
    assert!(trace.contains("(((inl (first , true)) ∷ (inr 1) ∷ (inl (first , true)) ∷ (inr 0) ∷ (inl (first , true)) ∷ (inr 2) ∷ (inl (first , true)) ∷ (inr 3) ∷ []) , (pack item"));
}

#[test]
fn applying_a_branch_field_reaches_a_subtree_but_reusing_the_root_does_not() {
    let program = "type Tree { cases {
        Branch { pub field child: Int -> Tree; }
        Leaf { pub field x: Int; }
    } }
    fn read(t: Tree) -> Int { match t {
        Tree.Branch { child: let f } => read(f(1)),
        Tree.Leaf { x: let x } => x,
    } }";
    let pass = format!(
        "{program}
        fn law(x: Int) -> (read(Tree.Branch {{ child: (n: Int) => Tree.Leaf {{ x: x }} }}) ~= x) {{
            refl(x)
        }}"
    );
    let trace = project(&pass, Convert).unwrap();
    assert!(trace.contains("(grow int int right"));
    assert!(trace.contains("calls first first = ((cell (cell strong end-row) end-row) ∷ [])"));
    let cycle = program.replace("read(f(1))", "read(t)");
    let trace = project(&cycle, Stalled).unwrap();
    assert!(trace.contains("calls first first = ((cell (cell weak end-row) end-row) ∷ [])"));
    assert!(trace.contains("Refusal.fails"));
    assert!(project(&cycle.replace("=> x,", "=> false,"), Stalled).is_none());
}

#[test]
fn forwarding_retains_the_body_and_instance_edges() {
    let input = "fn walk(n: Nat, f: Int -> Int) -> (Int -> Int) {
        match n {
            Nat.Zero {} => f,
            Nat.Succ { previous: let k } => walk(k, y => f(y)),
        }
    }";
    let direct = input.replace("walk", "direct").replace("y => f(y)", "f");
    let arg = "Nat.Succ { previous: Nat.Zero {} }, t => t";
    let src = format!(
        "{input}\n{direct}\nfn law(x: Int) -> (
        walk({arg})(x) ~= direct({arg})(x)
    ) {{ refl(x) }}"
    );
    let trace = project(&src, Forward).unwrap();
    let (named, closures) = trace.split_once("  closures0 :").unwrap();
    assert_eq!(named.matches("cell strong").count(), 2);
    assert_eq!(closures.matches("cell strong").count(), 1);
    assert_eq!(trace.matches("(lam int (app (var 2) (var 0)))").count(), 1);
    assert!(trace.contains("mappedBody = AllCalls.typed-body first"));
    assert!(trace.contains("mappedQuery = AllCalls.retyped"));
    assert!(trace.contains("Realized.Redirect Transfer.π correspondence"));
    assert!(trace.contains("allArguments"));
}

#[test]
fn passing_a_named_callback_records_the_edge_from_its_actual_application() {
    let src = "fn keep(x: Int) -> Int { x }

    fn walk(xs: List[Int], use: Int -> Int) -> Int {
        match xs {
            List[Int].Empty {} => use(7),
            List[Int].Item { rest: let tail, ... } => walk(tail, keep),
        }
    }

    fn proof(x: Int) -> ([walk([], y => x), walk([x], y => x)] ~= [x, 7]) {
        refl([x, 7])
    }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("(invoke (more first) ((var 0) ∷ (entry first) ∷ []))"));
    let mut edge = vec![vec![None; 2]; 2];
    assert!(trace.contains(&format!(
        "calls (more first) first = ({} ∷ [])",
        matrix(&edge)
    )));
    edge[0][0] = Some(true);
    assert!(trace.contains(&format!(
        "calls (more first) (more first) = ({} ∷ [])",
        matrix(&edge)
    )));
    let wrong = src.replace("refl([x, 7])", "refl([x, x])");
    assert!(project(&wrong, Mismatch).is_some());
}

#[test]
fn a_tail_can_move_to_the_other_slot_before_the_next_call() {
    let src = "fn weave(xs: List[Int], ys: List[Int]) -> List[Int] {
        match xs {
            List[Int].Empty {} => ys,
            List[Int].Item { value: let x, rest: let tail } => weave(ys, tail),
        }
    }";
    let accepted = format!(
        "{src}
        fn law(x: Int) -> (weave([x], [x, x]) ~= [x]) {{ refl([x]) }}"
    );
    let checker = checked_module(&parse(&accepted).unwrap()).unwrap();
    assert!(termination::structural_inputs(&checker, &["#root.weave".into()], &[1], 1).is_none());
    let trace = project(&accepted, Convert).unwrap();
    assert!(trace.contains("(invoke first ((var 2) ∷ (var 1) ∷ []))"));
    // Row 0 supplies its tail at column 1. Row 1 survives at column 0.
    assert!(trace.contains(
        "(cell (cell unknown (cell strong end-row)) (cell (cell weak (cell unknown end-row)) end-row))"
    ));
    let unchanged = src.replace("weave(ys, tail)", "weave(ys, xs)");
    let cycle = project(&unchanged, Stalled).unwrap();
    assert_eq!(cycle.matches("cell weak").count(), 4);
    assert!(cycle.contains("impossibleClosure = Refusal.refute (cell (cell weak"));
    assert!(!cycle.contains("cell strong"));

    // The only strict edge goes from input 0 to input 1. No input 1
    // is read by the next call. The reported loop must be the square.
    let reset = src.replace("weave(ys, tail)", "weave([x], tail)");
    let broken = project(&reset, Stalled).unwrap();
    assert!(broken.contains("calls first first = ((cell (cell unknown (cell strong end-row))"));
    let empty = matrix(&[vec![None; 2], vec![None; 2]]);
    assert!(broken.contains(&format!("impossibleClosure = Refusal.refute {empty} tt")));
    assert!(!broken.contains("impossibleOrder"));
}

#[test]
fn a_function_argument_keeps_its_declaration_and_the_chosen_tuple_slot() {
    let src = "fn wrap(x: Int) -> List[Int] {
        List[Int].Item { value: x, rest: List[Int].Empty {} }
    }
    fn read(f: Int -> List[Int], p: (: Int, : Int)) -> List[Int] {
        match p { (_, let last) => f(last) }
    }
    fn proof(x: Int, y: Int) -> (read(wrap, (x, y)) ~= [y]) { refl([y]) }";
    let trace = project(src, Convert).unwrap();
    assert!(trace.contains("(put item (var 0) (nil int))"));
    assert!(
        trace.contains("(invoke (more first) ((entry first) ∷ (put tuple (var 0) (var 1)) ∷ []))")
    );
    let swapped = src.replace("(x, y)", "(y, x)");
    let trace = project(&swapped, Mismatch).unwrap();
    assert!(trace.contains("false , false , true)"));
}

#[test]
fn the_reader_rejects_swapped_binders_and_nominal_lookalikes() {
    let src = "type A { cases { Left; Right; } }
        type B { cases { Left; Right; } }
        fn pick(a: A, b: A) -> A { a }";
    let module = parse(src).unwrap();
    let image = checked_module(&module).unwrap();
    assert!(program(&module.items, &image, []).is_some());
    for modified in [
        src.replace("{ a }", "{ b }"),
        src.replace("b: A", "b: B"),
        src.replace("a: A, b: A) -> A", "a: B, b: A) -> B"),
    ] {
        let changed = parse(&modified).unwrap();
        assert!(checked_module(&changed).is_ok());
        assert!(program(&changed.items, &image, []).is_none());
    }
}
#[test]
fn a_shared_body_checks_binders_before_instantiating_them() {
    let src = "fn take[A: Type@<0>, B: Type@<0>](x: A, y: B) -> A { x }
        fn tag[T: Type@<0>](x: Int) -> Int { x }
        fn use(x: Int) -> Int { tag[Int](take[Int, Int](x, x)) }";
    let module = parse(src).unwrap();
    let image = checked_module(&module).unwrap();
    assert!(program(&module.items, &image, []).is_some());
    // Both changed declarations are legal and yield the same Int at
    // the use site. Neither is the declaration in this checked image.
    for changed in [
        src.replace("y: B", "y: A"),
        src.replace("tag[Int]", "tag[Bool]"),
    ] {
        let altered = parse(&changed).unwrap();
        assert!(checked_module(&altered).is_ok());
        assert!(program(&altered.items, &image, []).is_none());
    }
}

#[test]
fn both_instances_unfold_the_same_generic_body() {
    let src = "fn keep[A: Type@<0>](x: A) -> A { x }
        fn relay[B: Type@<0>](x: B) -> B { keep[B](x) }
        fn test(b: Bool, x: Int) -> Int {
            match b { Bool.True {} when relay(b) => relay[Int](x), _ => 0, }
        }
        fn law(x: Int) -> (test(true, x) ~= x) { refl(x) }";
    let trace = project(src, Convert).unwrap();
    assert_eq!(trace.matches("template1 param0 ref0 =").count(), 1);
    assert!(trace.contains("Targets.Link first (param0 ∷ [])"));
    for ty in ["bool", "int"] {
        assert!(trace.contains(&format!("(template1 {ty} (Targets.link ")));
    }
    assert!(trace.contains("calls = λ i j → declaredCalls (instanceOf i) (instanceOf j)"));
}

const RETURN_PATH: &str = "fn@<u, v, w> fold[
    B: Int -> Type@<u>,
    C: (i: Int, a: B(i)) -> Type@<v>,
    D: (i: Int, a: B(i), y: C(i, a)) -> Type@<w>,
](
    xs: List[Int], n: Int, p: B(n),
    prove: (i: Int, a: B(i), y: C(i, a)) -> D(i, a, y),
    step: (i: Int, a: B(i), y: C(i, a), d: D(i, a, y)) -> C(i, a),
    k: (i: Int, a: B(i)) -> C(i, a),
) -> C(n, p) {
    match xs {
        List[Int].Empty {} => k(n, p),
        List[Int].Item { rest: let tail, ... } => {
            let y = fold[B, C, D](tail, n, p, prove, step, k);
            let proof = prove(n, p, y);
            step(n, p, y, proof)
        },
    }
}";

#[test]
fn the_checker_converts_the_written_call_only_to_the_matching_expansion() {
    // Leave the families, fields and callbacks abstract. Only the
    // constructor spine is fixed, so the checker must unfold the let.
    let (params, _) = RETURN_PATH.split_once(") -> C(n, p) {").unwrap();
    let law = params
        .replace("fold[", "law[")
        .replace("xs: List[Int]", "x: Int");
    let proof = |op: &str| {
        let value = format!("{op}(n, p, k(n, p), prove(n, p, k(n, p)))");
        format!(
            "{RETURN_PATH}
             {law}
                other: (i: Int, a: B(i), y: C(i, a), d: D(i, a, y)) -> C(i, a),
             ) -> (fold[B, C, D]([x], n, p, prove, step, k) ~= {value}) {{ refl({value}) }}"
        )
    };
    checked_module(&parse(&proof("step")).unwrap()).unwrap();
    let changed = proof("other");
    let error = checked_module(&parse(&changed).unwrap()).err().unwrap();
    assert_eq!(error.code, "type_mismatch");
    assert_eq!(error.span.start, changed.rfind("refl(").unwrap());
}

#[test]
fn return_path_supplies_the_child_to_a_later_dependent_operand() {
    let trace = project(RETURN_PATH, Convert).unwrap();
    assert!(trace.contains("Positions.followed"));
    assert!(trace.contains("O.saved 0"));
    let bad = RETURN_PATH.replace("prove(n, p, y)", "prove(n, p, k(n, p))");
    let error = project(&bad, BadSubstitution).unwrap();
    assert!(error.contains("O.post-at 1 (2 ∷ [])"));
    assert!(project(&bad, Mismatch).is_none());
}

#[test]
fn a_nested_child_with_the_wrong_data_index_has_no_suffix_refutation() {
    let src = "fn@<u> fold[C: Int -> Type@<u>](
        xs: List[Int], n: Int, step: (i: Int, y: C(i)) -> C(i), k: (i: Int) -> C(i),
    ) -> C(n) {
        match xs {
            List[Int].Empty {} => k(n),
            List[Int].Item { rest: let tail, ... } => step(n, fold[C](tail, 1, step, k)),
        }
    }";
    let error = project(src, Mismatch).unwrap();
    assert!(error.contains("Open.refute localFailure"));
    assert!(project(src, BadSubstitution).is_none());
}

#[test]
fn the_selected_data_steps_do_not_depend_on_demand_for_the_result() {
    let unused = RETURN_PATH.replace("step(n, p, y, proof)", "k(n, p)");
    let both = project(RETURN_PATH, Convert).unwrap();
    let neither = project(&unused, Convert).unwrap();
    fn entry<'a>(text: &'a str, field: &str) -> &'a str {
        text.lines().find(|l| l.contains(field)).unwrap()
    }
    let path = entry(&both, "Final3.visits");
    assert_eq!(path, entry(&neither, "Final3.visits"));
    assert_eq!(path.matches("((1 ∷ []) , ").count(), 3);
    assert_eq!(path.matches("((0 ∷ []) , ").count(), 1);
    assert!(both.contains("answer3 : Final3.actual ≡ (O.use 1 "));
    assert!(neither.contains("answer3 : Final3.actual ≡ (O.use 2 "));
    // The same data inputs do not imply that the intermediate
    // results agree. Even an ignored child has a specialized result.
    assert!(entry(&both, "Final3.children").contains("O.use 1 "));
    let ignored = entry(&neither, "Final3.children");
    assert_eq!(ignored.matches("O.use 2 ").count(), 3);
    assert!(!ignored.contains("O.use 1 "));
}

#[test]
fn an_inserted_call_is_observed_once_at_its_argument() {
    let plain = RETURN_PATH
        .replace(
            "    prove:",
            "    next: (i: Int, a: B(i), y: C(i, a)) -> C(i, a),\n    prove:",
        )
        .replace("p, prove, step, k);", "p, next, prove, step, k);");
    let call = "fold[B, C, D](tail, n, p, next, prove, step, k)";
    let inserted = plain.replace(call, &format!("next(n, p, next(n, p, {call}))"));
    let trace = project(&inserted, Convert).unwrap();
    assert!(trace.contains("Positions.inside"));
    // A separate unused binding contributes a second child. With
    // three list cells there are 1 + 2 + 4 + 8 distinct invocations.
    let two = inserted.replace("let proof", &format!("let unused = {call}; let proof"));
    let result = project(&two, Convert).unwrap();
    assert!(result.contains("Branch.embedded") && result.contains("Branch.ask"));
    let events = result
        .lines()
        .find(|l| l.contains("Final3.events"))
        .unwrap();
    assert_eq!(events.matches("Run.enter ").count(), 15);
    assert_eq!(events.matches("Run.child ").count(), 14);
}
