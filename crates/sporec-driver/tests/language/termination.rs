use super::*;

#[test]
fn distinguish_acquisition_from_invocation_through_aliases_and_arguments() {
    for body in [
        "let alias = back; alias()",
        "let thunk = () => back(); thunk()",
        "call(back)",
        "let saved = Job { run: back }; saved.run()",
        "let next = store(back); next()",
    ] {
        let source = format!(
            r#"
          type Job {{pub field run: () -> Int;}}
          fn call(f: () -> Int) -> Int {{f()}}
          fn store(f: () -> Int) -> (() -> Int) {{ f }}
          fn back() -> Int {{ {body} }}
        "#
        );
        reject(&source, "purity_mismatch");
    }
    let p = r#"
        fn call(f: () -> Int) -> Int { f() }
        fn value() -> Int { 31 }
        fn inner() -> Int { call(value) }
        fn ignore(f: () -> Int) -> Int { 9 }
        fn main() -> Int { let unused = () => main(); call(inner) + ignore(main) }
    "#;
    assert_eq!(run(p), "40");
}

#[test]
fn resolve_returned_callbacks_within_each_recursive_group() {
    let program = |inner: &str, outer: &str| {
        format!(
            r#"
            type Route {{ pub field choose: () -> (() -> Int); }}
            fn call(r: Route) -> Int {{ let f = r.choose(); f() }}
            fn leaf() -> Int {{ 41 }}
            fn step() -> Int {{ call(Route {{ choose: () => {inner} }}) + 1 }}
            fn main() -> Int {{ call(Route {{ choose: () => {outer} }}) }}
        "#
        )
    };
    // The route supplied by main must not create a cycle inside step.
    assert_eq!(run(&program("leaf", "step")), "42");
    // The same cycle is real when step itself supplies the callback.
    reject(&program("step", "leaf"), "purity_mismatch");
}

#[test]
fn reevaluate_use_sites_when_recursion_changes_an_inferred_arrow() {
    let group = r#"
      fn fast() { if true {slow()} else {2} }
      fn slow() { if true {fast()} else {3} }
    "#;
    for consumer in [
        "fn lie() -> Int { fast() }",
        "static lie = slow();",
        "fn call(f: () -> Int) -> Int { f() } fn lie() -> Int { call(fast) }",
    ] {
        let code = if consumer.contains("call(") {
            "type_mismatch"
        } else {
            "purity_mismatch"
        };
        reject(&format!("{group}\n{consumer}"), code);
        reject(&format!("{consumer}\n{group}"), code);
    }
    assert_eq!(check(group).signatures["slow"].to_string(), "() ~> Int");
}

#[test]
fn recursive_callbacks_can_flow_through_both_sides_of_a_record() {
    reject(
        r#"
        type Supply { pub field fetch: () -> (() -> Int); }
        fn recur() -> Int {
            let cap = Supply { fetch: () => recur };
            let f = cap.fetch(); f()
        }"#,
        "purity_mismatch",
    );
    reject(
        r#"
        type Visit { pub field visit: (() -> Int) -> Int; }
        fn recur() -> Int { let v = Visit { visit: f => f() }; v.visit(recur) }
    "#,
        "purity_mismatch",
    );
}

#[test]
fn recursive_groups_can_share_a_scope_but_not_their_decrease_checks() {
    // Taking a reference to the other function makes both declaration
    // sets identical. Neither function invokes the other.
    let source = r#"
        fn ignore(f: Nat -> Int) -> Int { 21 }
        fn left(n: Nat) -> Int decreases n {
            match n {
                Nat.Zero {} => ignore(right),
                Nat.Succ { previous: let k } => left(k),
            }
        }
        fn right(n: Nat) -> Int decreases n {
            match n {
                Nat.Zero {} => ignore(left),
                Nat.Succ { previous: let k } => right(k),
            }
        }
        fn main() -> Int { left(Nat.Zero {}) + right(Nat.Zero {}) }
    "#;
    assert_eq!(run(source), "42");
    // Invoking the other callback makes the mutual cycle real.
    reject(
        &source.replace("{ 21 }", "{ f(Nat.Zero {}) }"),
        "invalid_decreases",
    );
    for name in ["left", "right"] {
        reject(
            &source.replace(&format!("{name}(k)"), &format!("{name}(n)")),
            "invalid_decreases",
        );
    }
}

#[test]
fn report_the_smallest_reachable_set_first_then_break_ties_by_name() {
    let source = r#"
        fn leaf() -> Int { 2 }
        fn a(n: Nat) -> Int decreases n { leaf() + a(n) }
        static z: Int = z;
    "#;
    reject(source, "cyclic_definition");
    reject(&source.replace("leaf() + ", ""), "invalid_decreases");
}

#[test]
fn cyclic_initializers_are_not_total_constants() {
    reject("static never: Int = never;", "cyclic_definition");
    reject(
        "static first: Int = second(); fn second() -> Int { first }",
        "cyclic_definition",
    );
}

#[test]
fn reject_negative_cycles_even_inside_other_families() {
    for source in [
        "type FnBox { pub field apply: FnBox -> Empty; }",
        "type A { pub field b: B; } type B {pub field from_a: A -> Unit;}",
        "type K[A] { pub field apply: A -> Int; } type Loop { pub field k: K[Loop]; }",
        "type Tree { cases {Neg {pub field f: Tree -> Empty;} } }",
        "type T { pub field delayed: (T -> Int) -> Int; }",
        "static Input = R -> Empty; type R { pub field func: Input; }",
    ] {
        reject(source, "negative_recursion");
    }
    check(
        r#"
        type Tree { cases { Done; Fork { pub field grow: Int -> Tree; } } }
        type Forest {cases {Branch {pub field next: List[Forest];} Stop;}}
        fn descend(t: WellFoundedTree[Unit, _ => Unit]) -> Int {
            match t { WellFoundedTree.Node { label: _, children: let child } => descend(child(())) }
        }
    "#,
    );
}

#[test]
fn composition_must_keep_a_strict_path_through_a_permutation() {
    let rotate = r#"
        fn rotate(a: Nat, b: Nat) -> Int {
            match a {
                Nat.Zero {} => 5,
                Nat.Succ {previous: let rest} => rotate(b, rest)
            }
        }
        fn main() -> Int { rotate(Nat.Succ {previous: Nat.Zero {}}, Nat.Zero {}) }
    "#;
    assert_eq!(run(rotate), "5");
    reject(
        &rotate.replace(
            "rotate(b, rest)",
            "rotate(Nat.Succ { previous: rest }, rest)",
        ),
        "purity_mismatch",
    );
}

#[test]
fn nested_folds_keep_their_step_callbacks_separate() {
    let source = r#"
        fn sum[A: Type@<0>](xs: List[A], f: A -> Nat) -> Nat {
            List.induct[A](_ => Nat, Nat.Zero {}, (x, _, rest) => f(x) + rest, xs)
        }
        fn pairs(xs: List[Nat], ys: List[Nat]) -> Nat {
            sum(xs, x => sum(ys, y => x + y))
        }
        static one = Nat.Succ { previous: Nat.Zero {} };
        static main = Int.of_nat(pairs([one, one], [one, Nat.Zero {}]));
    "#;
    assert_eq!(run(source), "6");
    reject(&source.replace("x + y", "pairs(xs, ys)"), "type_mismatch");
}

#[test]
fn a_fold_can_call_a_function_stored_in_its_previous_result() {
    let source = r#"
        type Step { pub field apply: Int -> Int; }
        fn build(n: Nat) -> Step {
            Nat.induct(_ => Step, Step { apply: x => x },
                (_, prev) => Step { apply: x => prev.apply(x) + 1 }, n)
        }
        static main = build(Nat.Succ { previous: Nat.Zero {} }).apply(41);
    "#;
    assert_eq!(run(source), "42");
    reject(
        &source.replace("prev.apply", "build(n).apply"),
        "purity_mismatch",
    );
}

#[test]
fn nested_applications_receive_independent_callbacks() {
    let nested = r#"
        fn invoke(f: () -> Int) -> Int { f() }
        fn main() -> Int { invoke(() => invoke(() => 42)) }
    "#;
    assert_eq!(run(nested), "42");
    reject(&nested.replace("() => 42", "main"), "purity_mismatch");
    assert_eq!(
        run(r#"
        type Wrap[X] {
            pub field value:X;
            pub method use(f: X -> Int) -> Int { f(value) }
        }
        fn main() -> Int {
            Wrap[Int] { value: 9 }.use(x => Wrap[Int] { value: 5 }.use(y => x-y))
        }
    "#),
        "4"
    );
}

#[test]
fn aliased_folds_keep_induction_hypotheses_separate() {
    let source = r#"
        static on_ints = List.inductor[Int];
        fn main() -> Int {
            let fold = on_ints;
            let first = fold(_ => (Int -> Int), x => x, (a, _, ih) => x => ih(x + a), [2]);
            let second = () => fold(_ => (Int -> Int), x => x,
                (a, _, ih) => { let prev = ih; x => prev(x * a) }, [3]);
            second()(first(5))
        }
    "#;
    assert_eq!(run(source), "21");
    reject(&source.replace("prev(x * a)", "main()"), "type_mismatch");
}

#[test]
fn descent_follows_the_bound_receiver_across_argument_groups_and_aliases() {
    let source = |call: &str| {
        format!(
            r#"
        type Chain {{
            cases {{ End; More {{pub field rest: Chain;}} }}
            pub method again() -> Int {{ self.length() }}
            pub method length() -> Int {{
                match self {{
                    Chain.End {{}} => 0,
                    Chain.More {{rest: let r}} => 1 + {{ {call} }},
                }}
            }}
        }}
        fn next(s: Chain) -> Int {{ s.length() }}
        fn main() -> Int {{Chain.More {{rest: Chain.More {{rest: Chain.End {{}}}}}}.length()}}
    "#
        )
    };
    for step in [
        "r.length()",
        "let f = r.length; f()",
        "r.again()",
        "next(r)",
    ] {
        assert_eq!(run(&source(step)), "2");
    }
    for step in [
        "self.length()",
        "let f = self.length; f()",
        "self.again()",
        "next(self)",
    ] {
        reject(&source(step), "purity_mismatch");
    }
}

#[test]
fn computed_measures_use_call_arguments_and_the_current_branch() {
    assert_eq!(
        run(r#"
        type Counter { pub field n: Nat; }
        fn count(x: Counter) -> Int decreases x.n {
            let current=x.n;
            match current {
                Nat.Zero {} => 0,
                Nat.Succ {previous: let j} => 1+count(Counter{n:j}),
            }
        }
        static main=count(Counter{n:Nat.Succ{previous:Nat.Succ{previous:Nat.Zero{}}}});
    "#),
        "2"
    );
    let by_length = r#"
        fn size(xs: List[Int]) -> Nat {
            match xs {
                List.Empty {} => Nat.Zero {},
                List.Item { rest:let more,... } => Nat.Succ { previous:size(more) },
            }
        }
        fn walk(xs: List[Int], offset: Nat) -> Int decreases Nat.plus(offset, size(xs)) {
            match xs {
                List.Empty {} => 0,
                List.Item { rest:let rest,... } => 1 + walk(rest,offset),
            }
        }
        static main=walk([5,6,7],Nat.Zero{});
    "#;
    assert_eq!(run(by_length), "3");
    reject(
        &by_length.replace("walk(rest,offset)", "walk(xs,offset)"),
        "invalid_decreases",
    );
    reject(
        &by_length.replace("walk(rest,offset)", "walk(rest,Nat.Succ{previous:offset})"),
        "invalid_decreases",
    );
}

#[test]
fn a_measure_must_be_independently_total_and_cannot_be_an_assumption() {
    for prefix in [
        "axiom fn size(n: Nat) -> Nat;",
        "fn size(n: Nat) -> Nat { Nat.Zero {} }",
        "fn size(n: Nat) -> Nat { loop(n) }",
        "fn size(n: Nat) ~> Nat { size(n) }",
    ] {
        reject(
            &format!(
                r#"
          {prefix}
          fn loop(n: Nat) -> Nat decreases size(n) {{
            match n {{ Nat.Zero {{}} => n, Nat.Succ {{previous:let p}} => loop(p) }}
          }}
        "#
            ),
            "invalid_decreases",
        );
    }
}

#[test]
fn projection_calls_a_dimension_abstraction_and_tracks_its_result() {
    for bad in [
        "fn cycle() -> Empty { (@i => cycle())@1 }",
        "fn cycle(x:Int) -> Int { let line = @i => cycle(x); line@1 }",
        "fn cycle() -> Int { let s = @(i,j) => cycle(); let p = s@0; p@1 }",
    ] {
        reject(bad, "effectful_index");
    }
    reject(
        "fn loop(x:Int) -> Int {let f= @i => (x:Int) => loop(x); f@0(x)}",
        "purity_mismatch",
    );
    assert_eq!(
        run("fn stop() -> Int {let p = @i => stop(); 1} static main=stop();"),
        "1"
    );
}

#[test]
fn a_signed_branch_can_return_a_callback_through_a_record() {
    let source = r#"
        type Choice { pub field callback: Nat -> (() -> Int); }
        fn pass(c: Choice) -> (Nat -> (() -> Int)) { c.callback }
        fn value() -> Int { 42 }
        fn back() -> Int {
            let select = Int.induct;
            let branch = pass(Choice { callback: _ => value });
            let result = select(_ => () -> Int, branch, _ => value, 2);
            result()
        }
        fn main() -> Int { back() }
    "#;
    assert_eq!(run(source), "42");
    reject(
        &source.replace("callback: _ => value", "callback: _ => back"),
        "purity_mismatch",
    );
}

#[test]
fn transporting_a_callback_is_distinct_from_calling_it() {
    for expression in [
        "Path.transport[Int,3,3](x => ()->Int, Path.refl(3), loop)",
        "Id.transport[Int,3,3](x => ()->Int, Id.refl(3), loop)",
        "let cast = Path.transport[Int,3,3]; cast(x => ()->Int, Path.refl(3), loop)",
        "Path.transport_refl[Int,3](x => ()->Int, loop)@1",
        "Int.induct(_ => ()->Int, _ => loop, _ => loop, 1)",
        "let pick = Int.induct; pick(_ => ()->Int, _ => loop, _ => loop, 1)",
    ] {
        reject(
            &format!("fn loop() -> Int {{ {expression}() }}"),
            "purity_mismatch",
        );
        let finite = format!("fn loop() -> Int {{ {expression}; 1 }} static main=loop();");
        assert_eq!(run(&finite), "1");
    }
    reject(
        "fn loop() -> Int { let select = Int.induct; select(_=>Int, _=>loop(), _=>1, 7) }",
        "type_mismatch",
    );
}

#[test]
fn recursive_field_termination_reads_instance_namespace_on_collision() {
    assert_eq!(
        run(r#"
        type Tree {
            cases {
                Done;
                Fork {
                    pub field grow: Int -> Tree;
                    pub static grow = 0;
                }
            }
        }
        fn depth(t: Tree) -> Int {
            match t {
                Tree.Done {} => 0,
                Tree.Fork { grow: let f } => 1 + depth(f(0)),
            }
        }
        static main = depth(Tree.Fork { grow: _ => Tree.Done {} }) + Tree.Fork.grow;
    "#),
        "1"
    );
    assert_eq!(
        run(r#"
        type Tree {
            cases {
                Done;
                Fork {
                    pub field next: Tree;
                    pub static next: Int -> Tree = _ => Tree.Done {};
                }
            }
        }
        fn size(t: Tree) -> Int {
            match t {
                Tree.Done {} => 0,
                Tree.Fork { next: let child } => 1 + size(child),
            }
        }
        static main = size(Tree.Fork { next: Tree.Fork.next(0) });
    "#),
        "1"
    );
}

#[test]
fn mutually_recursive_decreases_works_inside_generic_types() {
    let source = r#"
        type Box[A: Type] {
            pub fn even(n: Nat, x: A) -> A decreases n {
                match n {
                    Nat.Zero {} => x,
                    Nat.Succ { previous: let k } => Box.odd(k, x),
                }
            }
            pub fn odd(n: Nat, x: A) -> A decreases n {
                match n {
                    Nat.Zero {} => x,
                    Nat.Succ { previous: let k } => Box.even(k, x),
                }
            }
        }
        fn main() -> Int {
            Box[Int].even(Nat.Succ { previous: Nat.Succ { previous: Nat.Zero {} } }, 42)
        }
    "#;
    assert_eq!(run(source), "42");
    reject(
        &source.replace("Box.odd(k, x)", "Box.odd(n, x)"),
        "invalid_decreases",
    );

    // Higher-order mutual recursion with decreases inside a generic type.
    assert_eq!(
        run(r#"
        type Box[A: Type] {
            pub fn even(n: Nat, f: A -> A, x: A) -> A decreases n {
                match n {
                    Nat.Zero {} => x,
                    Nat.Succ { previous: let k } => Box.odd(k, f, f(x)),
                }
            }
            pub fn odd(n: Nat, f: A -> A, x: A) -> A decreases n {
                match n {
                    Nat.Zero {} => x,
                    Nat.Succ { previous: let k } => Box.even(k, f, f(x)),
                }
            }
        }
        fn main() -> Int {
            Box[Int].even(
                Nat.Succ { previous: Nat.Succ { previous: Nat.Zero {} } },
                x => x + 1,
                40,
            )
        }
    "#),
        "42"
    );

    // A generic type parameter supplying a recursive callback cannot hide divergence.
    reject(
        r#"
        type Caller[f: Int -> Int] {
            pub fn run(x: Int) -> Int { f(x) }
        }
        fn loop(x: Int) -> Int { Caller[loop].run(x) }
    "#,
        "purity_mismatch",
    );
}
