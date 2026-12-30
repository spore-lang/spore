use sporec_parser as parser;
use sporec_typeck as typeck;

fn run_entry(source: &str, name: &str) -> String {
    let module = parser::parse(source).expect("source should parse");
    let checked = typeck::check(&[module]).expect("source should type-check");
    sporec_interp::run(&checked.image, name).expect("entry should evaluate cleanly")
}

#[test]
fn array_getters_specialize_their_elements_at_each_level() {
    let src = r#"
        fn main() -> (: Type@<1>, : Type@<3>, : Type@<1>) {
            let@<v> get = Array.from_list[Type@<v+1>]([Type@<v>]).get_or;
            (get@<0>(0, Type@<0> -> Type@<0>), get@<2>(0, Type@<2> -> Type@<2>),
             get@<0>(0, Type@<0> -> Type@<0>))
        }
    "#;
    assert_eq!(
        run_entry(src, "#root.main"),
        "(Type@<0>, Type@<2>, Type@<0>)"
    );
}

#[test]
fn evaluates_pure_arithmetic_and_builtin_stdlib() {
    let src = r#"
        pub static answer: Int = (19 + 23) - 1;
        pub fn main() -> Int { answer }
    "#;
    assert_eq!(run_entry(src, "#root.main"), "41");
}

#[test]
fn repeated_level_instances_keep_closures_and_cells_independent() {
    let src = r#"
        fn@<i> fresh() ~> (() ~> (: Int, : Type@<i+1>)) {
            let r = Ref.new(0);
            () => { Ref.set(r, Ref.get(r) + 1); (Ref.get(r), Type@<i>) }
        }
        static Small = (: Int, : Type@<1>);
        fn main() ~> (: Small, : Small, : Small, : (: Int, : Type@<3>), : Small) {
            let a = fresh@<0>();
            let b = fresh@<0>();
            let c = fresh@<2>();
            (a(), a(), b(), c(), fresh@<0>()())
        }
    "#;
    assert_eq!(
        run_entry(src, "#root.main"),
        "((1, Type@<0>), (2, Type@<0>), (1, Type@<0>), (1, Type@<2>), (1, Type@<0>))"
    );
}

#[test]
fn discarding_a_deep_parser_stack_preserves_its_shared_base() {
    let src = r#"
        type Frame {
            cases {
                Root;
                Open { pub field mark: Int; pub field parent: Frame; }
            }
        }
        fn top(f: Frame) -> Int {
            match f { Frame.Open { mark: let n, ... } => n, _ => 0 }
        }
        fn inspect(base: Frame) -> Int {
            let frames = List.induct[Scalar](_ => Frame, base,
                (c, _, parent) => Frame.Open { mark: Scalar.to_int(c), parent: parent }, Str.scalars("INPUT"));
            match frames { Frame.Open { parent: let p, ... } => top(p), _ => 0 }
        }
        fn main() -> (: Int, : Int) {
            let base = Frame.Open { mark: 7, parent: Frame.Root {} };
            (inspect(base), top(base))
        }
    "#;
    assert_eq!(
        run_entry(&src.replace("INPUT", &"[".repeat(50_000)), "#root.main"),
        "(91, 7)"
    );
}

#[test]
fn inferred_branches_return_the_projected_value() {
    let src = "type Box { pub field raw: Int; as super = raw; }
        fn main() -> Int {
            let b = Box { raw: 41 };
            let x = if true { b } else { 0 };
            let y = match false { Bool.True {} => 0, _ => b };
            x + y
        }";
    assert_eq!(run_entry(src, "#root.main"), "82");
}

#[test]
fn evaluates_ref_mutation_before_matching_tuples() {
    let src = r#"
        fn seen(log: Ref[Int], n: Int) ~> Bool {
            Ref.set(log, Ref.get(log) * 10 + n);
            n > 1
        }
        pub fn main() ~> (: Int, : Int, : Int) {
            let direct = Ref.new(0);
            if (seen(direct, 1), seen(direct, 2)) { () } else { () };
            let strict = Ref.new(0);
            let pair = (seen(strict, 1), seen(strict, 2));
            if pair { () } else { () };
            let shared = Ref.new(0);
            match (seen(shared, 1), seen(shared, 2)) {
                (Bool.True {}, _) => (),
                (Bool.False {}, Bool.True {}) => (),
                _ => (),
            };
            (Ref.get(direct), Ref.get(strict), Ref.get(shared))
        }
    "#;
    assert_eq!(run_entry(src, "#root.main"), "(12, 12, 12)");
}

#[test]
fn pending_arguments_and_failed_guards_keep_their_own_bindings() {
    let src = r#"
        fn mark(log: Ref[Int], digit: Int) ~> Int {
            Ref.set(log, 10 * Ref.get(log) + digit);
            digit
        }
        fn apply(f: Int -> Int, n: Int) -> Int { f(n) }
        fn main() ~> (: Int, : Int, : Int, : Int) {
            let x = 40;
            let log = Ref.new(0);
            let a = apply(n => x + n, mark(log, 1));
            let b = match (mark(log, 2), mark(log, 3)) {
                (let x, 0) => x,
                (let x, _) when ((let a, 0) = (mark(log, 4), x)) => a,
                (_, let y) when ((let z, 5) = (y, mark(log, 5))) => apply(n => x + n, z),
                _ => 0,
            };
            (a, b, x, Ref.get(log))
        }
    "#;
    assert_eq!(run_entry(src, "#root.main"), "(41, 43, 40, 12345)");
}

#[cfg(unix)]
#[test]
fn a_closure_can_only_capture_a_file_capability_granted_to_this_run() {
    use sporec_exec::Host;
    use sporec_interp::run_with;

    let src = r#"
        import os;
        fn main(fs: os.FileRead) ~> Bool {
            let current = () => fs.current_dir();
            match current() {
                os.Result[os.Path].Ok { ... } => true,
                os.Result[os.Path].Err { ... } => false,
            }
        }
    "#;
    let module = parser::parse(src).expect("source should parse");
    let checked = typeck::check(&[module]).expect("source should type-check");
    let run = |host| run_with(&checked.image, "#root.main", host);
    assert_eq!(run(Host::FileRead).unwrap(), "true");
    assert!(run(Host::Pure).unwrap_err().contains("--allow-file-read"));
}

#[test]
fn evaluates_pure_structured_task_and_driver() {
    let src = r#"
        import task;
        type Ask { pub field number: Int; }
        fn Reply(request: Ask) -> Type { Int }

        pub fn main() ~> Int {
            let t = task {
                let empty = await task.Task.all[Ask, Reply, Int]([]);
                let xs = await task.Task.all[Ask, Reply, Int]([
                    task.Task.done[Ask, Reply, Int](1),
                    task.Task.request[Ask, Reply](Ask { number: 2 }),
                    task.Task.done[Ask, Reply, Int](3),
                ]);
                List.induct[Int](_ => Int, 0, (n, _, k) => n + 10 * k, xs)
            };
            let pending = Ref.new[task.Poll[Ask, Reply]](task.Poll[Ask, Reply].Pending {});
            let send = (ticket: task.Ticket[Ask, Reply]) => Ref.set(pending,
                task.Poll[Ask, Reply].Ready {
                    completed: task.Completed[Ask, Reply] {
                        ticket: ticket, reply: ticket.request.number,
                    },
                });
            let driver = task.Driver[Ask, Reply] {
                submit: send,
                submit_cleanup: send,
                poll: () => task.Poll[Ask, Reply].Pending {},
                wait_any: () => Ref.get(pending),
                cancel: ticket => task.CancelOutcome[Ask, Reply, ticket.request].Cancelled {},
            };
            task.run[Ask, Reply, Int](driver, t)
        }
    "#;
    assert_eq!(run_entry(src, "#root.main"), "321");
}
