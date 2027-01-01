use super::*;

#[test]
fn guard_propagates_refinement_evidence_and_preserves_definitional_equality() {
    let prog = check(
        r#"
        fn safe_div(x: Int, y: Int, fallback: Int) -> Int {
            guard Int.is_nonzero(y) else {
                return fallback;
            };
            x / y
        }

        fn safe_rat(x: Rat, y: Rat, fallback: Rat) -> Rat {
            guard Rat.is_nonzero(y) else {
                return fallback;
            };
            x / y
        }

        fn named_guard(x: Option[Int], y: Int) -> Int {
            guard h: Option[Int].Some { value: let n } = x, Int.is_nonzero(y) else {
                let _ = h;
                return 0;
            };
            n / y
        }

        fn named_single(x: Int, y: Int) -> Int {
            guard h: Int.is_nonzero(y) else {
                let refuted: when (Int.is_nonzero(y)) -> Empty = h;
                return 0;
            };
            let ok: when (Int.is_nonzero(y)) = h;
            x / y
        }

        static div_ok: (safe_div(6, 2, 99) ~= 3) = refl(3);
        static div_zero: (safe_div(6, 0, 99) ~= 99) = refl(99);
        static rat_ok: (safe_rat(3.0, 2.0, 0.0) ~= 1.5) = refl(1.5);
        static named_ok: (named_guard(Option[Int].Some { value: 12 }, 3) ~= 4) = refl(4);
        static named_none: (named_guard(Option[Int].None {}, 3) ~= 0) = refl(0);
        static single_ok: (named_single(10, 5) ~= 2) = refl(2);
        "#,
    );
    assert_eq!(prog.run_binding("safe_div").ok(), None);
}

#[test]
fn guard_allows_empty_match_in_static_and_contextual_guard_identifier() {
    let source = r#"
        fn guard() -> Int { 7 }

        fn helper(x: Int, erased h: when (x > 0)) -> Int {
            guard neg: x > 0 else {
                match neg(h) {}
            };
            x + 1
        }

        fn main() -> Int {
            guard() + helper(3, ())
        }
    "#;
    assert_eq!(run(source), "11");

    let static_guard = r#"
        fn accept(x: Option[Int], erased proof: when (Option[Int].Some { value: let v } = x)) -> Int {
            guard neg: Option[Int].Some { value: let v } = x else {
                match neg(proof) {}
            };
            v
        }
        static main = accept(Option[Int].Some { value: 42 }, ());
    "#;
    assert_eq!(run(static_guard), "42");
}

#[test]
fn early_return_works_in_if_match_let_unit_lambda_and_task() {
    assert_eq!(
        run(r#"
        fn early_if(x: Int) -> Int {
            if 0 = x {
                return 0;
            } else {
                ()
            };
            10 / x
        }

        fn early_match(o: Option[Int]) -> Int {
            let n = match o {
                Option.None {} => return 10,
                Option.Some { value: let v } => v,
            };
            n + 1
        }

        fn unit_early(log: Ref[Int], flag: Bool) ~> Unit {
            guard flag else {
                return;
            };
            Ref.set(log, Ref.get(log) + 5)
        }

        fn closure_early() -> Int {
            let f = (x: Int) => {
                if x < 0 {
                    return 0;
                } else {
                    ()
                };
                x + 2
            };
            f(-1) + f(3)
        }

        fn main() ~> Int {
            let log = Ref.new(1);
            unit_early(log, false);
            let after_false = Ref.get(log);
            unit_early(log, true);
            let after_true = Ref.get(log);
            early_if(2) * 10000 + early_if(0) + early_match(Option[Int].Some { value: 4 }) * 1000
                + early_match(Option[Int].None {}) * 100 + closure_early() + after_false + after_true
        }
        "#),
        "56012"
    );
}

#[test]
fn guard_and_return_preserve_side_effects_and_compose_with_task_await() {
    assert_eq!(
        run(r#"
        import task;

        fn step(log: Ref[Int], y: Int) ~> Int {
            Ref.set(log, Ref.get(log) * 10 + 1);
            guard Int.is_nonzero(y) else {
                return 0;
            };
            Ref.set(log, Ref.get(log) * 10 + 2);
            10 / y
        }

        fn Reply(q: Int) -> Type {
            Option[Int]
        }

        fn run_once(reply: Option[Int]) ~> Int {
            let sent = Ref.new[task.Poll[Int, Reply]](task.Poll[Int, Reply].Pending {});
            let driver = task.Driver[Int, Reply] {
                submit: t => Ref.set(sent, task.Poll[Int, Reply].Ready {
                    completed: task.Completed[Int, Reply] { ticket: t, reply: reply },
                }),
                submit_cleanup: _ => (),
                poll: () => Ref.get(sent),
                wait_any: () => Ref.get(sent),
                cancel: t => task.CancelOutcome[Int, Reply, t.request].Cancelled {},
            };
            task.run(driver, task {
                guard Option[Int].Some { value: let n } = await task.Task.request[Int, Reply](0) else {
                    return 7;
                };
                n + await task.Task.done[Int, Reply, Int](3)
            })
        }

        fn main() ~> Int {
            let log = Ref.new(0);
            let a = step(log, 2);
            let b = step(log, 0);
            let c = run_once(Option[Int].Some { value: 5 });
            let d = run_once(Option[Int].None {});
            Ref.get(log) * 10000 + a * 100 + b + c * 10 + d
        }
        "#),
        "1210587"
    );
}

#[test]
fn guard_and_return_reject_invalid_scope_position_fallthrough_and_unreachable() {
    reject(
        "fn bad(x: Int) -> Int { guard x > 0 else { 0 }; x }",
        "guard_falls_through",
    );
    reject(
        "fn bad(x: Int) -> Int { guard x > 0 else { if x < 0 { return 1; } else { 2 } }; x }",
        "guard_falls_through",
    );
    reject(
        "static bad: Int = { return 0; 1 };",
        "return_outside_function",
    );
    reject(
        "fn bad(x: Int when ({ return true; })) -> Int { x }",
        "return_outside_function",
    );
    reject(
        "fn bad() -> Int { let x = (@i => { return 0; })@0; x }",
        "return_outside_function",
    );
    reject(
        "fn id(x: Int) -> Int { x } fn bad() -> Int { id(return 0) }",
        "return_position",
    );
    reject("fn bad() -> Int { 1 + { return 0; } }", "return_position");
    reject(
        "fn bad() -> Int { return if true { return 1; } else { 2 }; }",
        "return_position",
    );
    reject("fn bad() -> Int { return 1; 2 }", "unreachable_after_exit");
    reject(
        "fn bad(b: Bool) -> Int { if b { return 1; } else { return 2; }; 3 }",
        "unreachable_after_exit",
    );
    reject(
        "fn bad(b: Bool) -> Int { if b { return true; } else { 1 } }",
        "type_mismatch",
    );
}

#[test]
fn hole_report_inside_guard_keeps_refinement_evidence_in_scope() {
    let source = r#"
        fn safe(x: Int, y: Int) -> Int {
            guard Int.is_nonzero(y) else {
                return 0;
            };
            let _ = x / y;
            @{}
        }
    "#;
    let Err(CheckFailure::Diagnostics { diagnostics, .. }) =
        CheckedFiles::from_sources(vec![source_file("example.sp", source)])
    else {
        panic!("expected incomplete hole")
    };
    assert_eq!(diagnostics[0].code, "unsolved_hole");
    let hole = diagnostics[0].hole.as_ref().expect("hole report");
    assert_eq!(hole.expected_type.as_deref(), Some("Int"));
    assert!(hole.bindings.iter().any(|b| b.name == "x"));
    assert!(hole.bindings.iter().any(|b| b.name == "y"));
    assert!(!hole.evidence.is_empty());
}
