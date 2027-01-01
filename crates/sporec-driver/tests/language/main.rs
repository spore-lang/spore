use sporec_driver::{CheckFailure, CheckedFiles, source_file};

mod arithmetic;
mod control;
mod dimensions;
mod erasure;
mod evidence;
mod examples;
mod implicit;
mod indexed;
mod lexical;
mod lists;
mod modules;
mod operators;
mod products;
mod purity;
mod task;
mod termination;
mod universe;
mod views;

fn check(source: &str) -> CheckedFiles {
    CheckedFiles::from_sources(vec![source_file("example.sp", source)])
        .unwrap_or_else(|e| panic!("{source}\n{e}"))
}

fn reject(source: &str, code: &str) {
    let Err(CheckFailure::Diagnostics { diagnostics, .. }) =
        CheckedFiles::from_sources(vec![source_file("example.sp", source)])
    else {
        panic!("expected {code} for {source}")
    };
    assert_eq!(diagnostics[0].code, code, "{source}\n{diagnostics:?}");
}

fn run(source: &str) -> String {
    check(source)
        .run()
        .unwrap_or_else(|e| panic!("{source}\n{e}"))
}
