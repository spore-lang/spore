//! Deterministic inputs for CodSpeed. Each process checks one initial package
//! and alternates edits and undos in the same editor session.
use sporec_parser::parse;
use sporec_typeck::CheckSession;

const APPLY: &str = "pub open fn apply(f: Bool -> Bool, x: Bool) -> Bool { f(x) }";
const CLIENT: &str = "
    import shared;
    fn keep(x: Bool) -> Bool { x }
    fn flip(x: Bool) -> Bool { if x { false } else { true } }
    pub fn run(x: Bool) -> Bool { shared.apply(keep, x) }";

fn replay(kind: &str, pairs: usize) {
    let mut names: Vec<_> = (0..32).map(|i| format!("client{i}")).collect();
    let shared = names.len();
    let last = shared - 1;
    let mut modules = vec![parse(CLIENT).unwrap(); names.len()];
    names.push("shared".into());
    modules.push(parse(APPLY).unwrap());

    let (index, edit) = match kind {
        "local" => (
            last,
            CLIENT.replace("keep, x", "keep, (if x { true } else { false })"),
        ),
        "callback" => (last, CLIENT.replace("keep, x", "flip, x")),
        "shared" => (shared, APPLY.replace("f(x)", "x")),
        _ => panic!("expected local, callback or shared"),
    };
    let mut replacement = parse(&edit).unwrap();
    assert_ne!(modules[index], replacement, "edit must change its module");
    let mut session = CheckSession::default();
    for step in 0..=2 * pairs {
        if step > 0 {
            std::mem::swap(&mut modules[index], &mut replacement);
        }
        let report = session.check_package(&names, &modules).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        #[cfg(test)]
        {
            let fresh = sporec_typeck::check_package(&names, &modules).unwrap();
            assert!(fresh.warnings.is_empty());
            assert_eq!(report.signatures, fresh.signatures);
            assert_eq!(report.instance_members, fresh.instance_members);
            assert_eq!(
                report.image.definitions.len(),
                fresh.image.definitions.len()
            );
            for (name, def) in report.image.definitions {
                assert_eq!(def.body, fresh.image.definitions[&name].body);
            }
        }
    }
}

fn main() {
    replay(&std::env::args().nth(1).expect("edit kind"), 8);
}

#[test]
fn each_edit_and_undo_agrees_with_a_clean_check() {
    for kind in ["local", "callback", "shared"] {
        replay(kind, 1);
    }
}
