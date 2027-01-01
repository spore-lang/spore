use super::*;

#[cfg(feature = "native")]
fn run_native(checked: &CheckedFiles) -> String {
    let program = checked
        .native(sporec_driver::Host::Pure)
        .unwrap_or_else(|e| panic!("native lowering failed: {e}"));
    let dir = tempfile::tempdir().unwrap();
    let app = dir
        .path()
        .join(format!("app{}", std::env::consts::EXE_SUFFIX));
    sporec_driver::build::executable(program, &app).unwrap();
    let output = std::process::Command::new(app)
        .current_dir(dir.path())
        .env_clear()
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "native execution failed: {:?}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .strip_suffix('\n')
        .unwrap()
        .to_owned()
}

fn assert_both(source: &str, expected: &str) {
    let checked = check(source);
    let interp = checked
        .run()
        .unwrap_or_else(|e| panic!("{source}\ninterp: {e}"));
    assert_eq!(interp, expected, "interp mismatch for:\n{source}");
    #[cfg(feature = "native")]
    {
        let native = run_native(&checked);
        assert_eq!(native, expected, "native mismatch for:\n{source}");
    }
}

#[test]
fn cyclic_nodes_rings_closures_and_cases_execute_identically_in_interp_and_native() {
    let self_loop = r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        static main: Node = rec {
            let n = Node { value: 7, next: n };
            n
        };
    "#;
    assert_both(self_loop, "Node { value: 7, next: <cycle> }");

    let shared_tuple = r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        static main: (: Node, : Node) = rec {
            let n = Node { value: 7, next: n };
            (n, n)
        };
    "#;
    assert_both(shared_tuple, "(Node { value: 7, next: <cycle> }, <shared>)");

    let two_ring = r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn link(v: Int, next: Node) -> Node { Node { value: v, next: next } }
        static main: Node = rec {
            let a = link(1, b);
            let b = Node { value: 2, next: a };
            a
        };
    "#;
    assert_both(
        two_ring,
        "Node { value: 1, next: Node { value: 2, next: <cycle> } }",
    );

    let cases_ring = r#"
        cyclic type Graph {
            cases {
                Tip;
                Link { pub field weight: Int; pub field next: Graph; }
            }
        }
        static main: Int = {
            let g: Graph = rec {
                let x = Graph.Link { weight: 30, next: y };
                let y = Graph.Link { weight: 12, next: x };
                x
            };
            match g {
                Graph.Tip {} => 0,
                Graph.Link { weight: let w, next: let nxt } => match nxt {
                    Graph.Tip {} => w,
                    Graph.Link { weight: let w2, next: _ } => w + w2,
                },
            }
        };
    "#;
    assert_both(cases_ring, "42");

    let closure_cycle = r#"
        cyclic type CallbackNode {
            pub field value: Int;
            pub field get: () -> Int;
            pub field next: CallbackNode;
        }
        static main: Int = {
            let root = rec {
                let read: () -> Int = () => cell.value;
                let cell = CallbackNode { value: 21, get: read, next: cell };
                cell
            };
            root.get() + root.next.get()
        };
    "#;
    assert_both(closure_cycle, "42");

    assert_both(include_str!("../../../../examples/cyclic_graph.sp"), "42");
}

#[test]
fn rec_supports_purity_join_acyclic_coexistence_refl_and_contextual_names() {
    let runtime_rec = r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn main() ~> Int {
            let log = Ref.new(0);
            let ring = rec {
                let a = Node { value: 19, next: b };
                let b = {
                    Ref.set(log, 23);
                    Node { value: Ref.get(log), next: a }
                };
                a
            };
            ring.value + ring.next.value
        }
    "#;
    assert_both(runtime_rec, "42");

    check(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn refl_node(n: Node) -> (n ~= n) { refl(n) }
        fn same_rec() -> (
            rec { let a = Node { value: 1, next: a }; a }
            ~=
            rec { let b = Node { value: 1, next: b }; b }
        ) {
            refl(rec { let c = Node { value: 1, next: c }; c })
        }
    "#,
    );

    let contextual = r#"
        fn cyclic(rec: Int) -> Int {
            let cyclic = rec + 1;
            cyclic
        }
        fn main() -> Int { cyclic(41) }
    "#;
    assert_both(contextual, "42");
}

#[test]
fn rec_rejects_non_cyclic_early_read_alias_escape_and_unsafe_calls() {
    // Non-cyclic plain types and pure closure-only cycles are rejected.
    reject(
        r#"
        type Plain { pub field value: Int; pub field next: Plain; }
        fn bad() -> Plain {
            rec {
                let a = Plain { value: 1, next: b };
                let b = Plain { value: 2, next: a };
                a
            }
        }
        "#,
        "non_cyclic_rec",
    );
    reject(
        r#"
        fn bad() -> Int {
            rec {
                let f: () -> Int = () => g();
                let g: () -> Int = () => f();
                f()
            }
        }
        "#,
        "non_cyclic_rec",
    );

    // Initialization checks run before non_cyclic_rec.
    reject(
        r#"
        fn bad() -> Int {
            rec {
                let x: Int = x + 1;
                x
            }
        }
        "#,
        "rec_early_read",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad() -> Node {
            rec {
                let a = Node { value: b.value + 1, next: b };
                let b = Node { value: 2, next: a };
                a
            }
        }
        "#,
        "rec_early_read",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn peek(n: Node) -> Int { n.value }
        fn bad() -> Node {
            rec {
                let a = Node { value: peek(b), next: b };
                let b = Node { value: 2, next: a };
                a
            }
        }
        "#,
        "rec_early_read",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad() -> Node {
            rec {
                let a: Node = b;
                let b: Node = a;
                a
            }
        }
        "#,
        "rec_alias_cycle",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad() -> Node {
            rec {
                let a: Node = rec {
                    let b = Node { value: 1, next: a };
                    b
                };
                a
            }
        }
        "#,
        "rec_escape",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad(wrap: Node -> Node) -> Node {
            rec {
                let a = wrap(b);
                let b = Node { value: 2, next: a };
                a
            }
        }
        "#,
        "rec_unknown_call",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn spin(steps: Nat, n: Node) -> Node {
            match steps {
                Nat.Zero {} => n,
                Nat.Succ { previous: let k } => spin(k, n),
            }
        }
        fn bad() -> Node {
            rec {
                let a = spin(Nat.Succ { previous: Nat.Zero {} }, b);
                let b = Node { value: 1, next: a };
                a
            }
        }
        "#,
        "rec_recursive_call",
    );
    reject(
        r#"
        fn bad() -> Int {
            rec {
                let x = x;
                1
            }
        }
        "#,
        "rec_annotation",
    );
}

#[test]
fn cyclic_type_enforces_subtype_carrier_termination_positivity_and_task_boundaries() {
    reject(
        r#"
        type Base { pub field value: Int; }
        cyclic type Sub <: Base { pub field value: Int; pub field next: Sub; }
        "#,
        "cyclic_subtype",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad(n: Node) -> (n ~~ n) { Path.refl(n) }
        "#,
        "non_kan_carrier",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn bad(n: Node) ~> Ref[Node] { Ref.new(n) }
        "#,
        "non_acyclic_ref",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn loop_pure(n: Node) -> Int { n.value + loop_pure(n.next) }
        "#,
        "purity_mismatch",
    );
    reject(
        r#"
        cyclic type Node { pub field value: Int; pub field next: Node; }
        fn loop_match(n: Node) -> Int {
            match n {
                Node { value: let v, next: let nxt } => v + loop_match(nxt),
            }
        }
        "#,
        "purity_mismatch",
    );
    reject(
        r#"
        cyclic type Bad { pub field run: (Bad -> Int) -> Int; }
        "#,
        "negative_recursion",
    );
    reject(
        r#"
        import task;
        fn bad() -> task.Task[Int, _ => Int, Int] {
            task {
                rec {
                    let x = await task.Task.request[Int, _ => Int](1);
                    x
                }
            }
        }
        "#,
        "await_outside_task",
    );
    reject("primitive cyclic type Bad;", "parse-error");
}
