//! Statically link one checked Spore evaluator, independent of all guest inputs.
use spore_rt::aot::text;
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    assert_eq!(env::var("HOST"), env::var("TARGET"), "host-only observer");
    let modules = [
        "import core; import eval; static main: (Array[core.Term], Nat) -> (: Str, : Int) = eval.interpret;",
        include_str!("src/core.sp"),
        include_str!("src/eval.sp"),
    ]
    .map(|source| sporec_parser::parse(source).expect("parse bootstrap interpreter"));
    let names = ["main", "core", "eval"].map(str::to_owned);
    let report =
        sporec_typeck::check_package(&names, &modules).expect("check bootstrap interpreter");
    let program =
        sporec_codegen::aot::standalone(&report.image, "main.main", sporec_exec::Host::Pure)
            .expect("lower bootstrap interpreter");
    let (code, data) = program.compile().expect("compile bootstrap interpreter");
    let mut image = vec![0; text::HEADER + code.len() + data.len()];
    text::install(&mut image, &code, &data).unwrap();

    // The normal application reserves space to be filled later. Here the bytes
    // are known at link time; emit only the occupied part, without path literals.
    let mut asm = format!(
        "const TEXT_SIZE: usize = {};\ncore::arch::global_asm!(r#\"\n.text\n.p2align 6\n.globl spore_text\n.globl _spore_text\nspore_text:\n_spore_text:\n",
        image.len()
    );
    for row in image.chunks(32) {
        write!(&mut asm, ".byte {}", row[0]).unwrap();
        for byte in &row[1..] {
            write!(&mut asm, ",{byte}").unwrap();
        }
        asm.push('\n');
    }
    asm.push_str("\"#);\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("interpreter.rs"), asm).unwrap();
}
