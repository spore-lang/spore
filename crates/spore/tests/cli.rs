use serde_json::Value;
use std::process::Command;

#[test]
fn json_check_and_run_emit_warnings_before_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.sp");
    std::fs::write(
        &file,
        "fn keep[A, unused:A](item:A) -> A { item } static main = 42;",
    )
    .unwrap();
    for verb in ["check", "run"] {
        let output = Command::new(env!("CARGO_BIN_EXE_sporec"))
            .args([verb, "--json"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let events = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["diagnostic"]["code"], "W_IMPLICIT_UNINFERABLE");
        assert_eq!(events[1]["status"], "ok");
        if verb == "run" {
            assert_eq!(events[1]["value"], "42");
        }
    }
}
