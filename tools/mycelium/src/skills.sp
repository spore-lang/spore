## Skill validation workflow: frontmatter, markdown links/anchors, ```spore blocks, and spore_check.sh.

import frontmatter;
import markdown;
import mycelium;
import text;

pub type Options {
    pub field metadata_only: Bool;
    pub field spore_bin: Str;
}

type DocCacheEntry {
    pub field path: Str;
    pub field doc: markdown.Document;
}

fn push_error(errors: Ref[List[Str]], msg: Str) ~> Unit {
    Ref.set(errors, text.push[Str](msg, Ref.get(errors)))
}

fn for_each[A: Type](xs: List[A], f: A ~> Unit) ~> Unit {
    match xs {
        List.Empty {} => (),
        List.Item { value: let x, rest: let rest } => {
            f(x);
            for_each[A](rest, f)
        },
    }
}

fn lookup_doc(cache: List[DocCacheEntry], path: Str) -> Option[markdown.Document] {
    List.fold_left[DocCacheEntry, Option[markdown.Document]](
        (found, entry) => if entry.path == path {
            Option[markdown.Document].Some { value: entry.doc }
        } else {
            found
        },
        Option[markdown.Document].None {},
        cache
    )
}

fn get_doc_for_content(
    cache: Ref[List[DocCacheEntry]],
    rel_path: Str,
    content: Str
) ~> markdown.Document {
    match lookup_doc(Ref.get(cache), rel_path) {
        Option.Some { value: let doc } => doc,
        Option.None {} => {
            let doc = markdown.analyze(content);
            Ref.set(
                cache,
                text.push[DocCacheEntry](DocCacheEntry { path: rel_path, doc: doc }, Ref.get(cache))
            );
            doc
        },
    }
}

fn get_doc_for_file(cache: Ref[List[DocCacheEntry]], rel_path: Str) ~> Option[markdown.Document] {
    match lookup_doc(Ref.get(cache), rel_path) {
        Option.Some { value: let doc } => Option[markdown.Document].Some { value: doc },
        Option.None {} => match mycelium.read_file(rel_path) {
            mycelium.ReadResult.Ok { text: let content } =>
                Option[markdown.Document].Some {
                    value: get_doc_for_content(cache, rel_path, content),
                },
            _ => Option[markdown.Document].None {},
        },
    }
}

fn get_slugs_for_file(cache: Ref[List[DocCacheEntry]], rel_path: Str) ~> List[Str] {
    match get_doc_for_file(cache, rel_path) {
        Option.Some { value: let doc } => doc.slugs,
        Option.None {} => [],
    }
}

fn is_external_url(target: Str) -> Bool {
    if text.starts_with(target, "http://") { true }
    else if text.starts_with(target, "https://") { true }
    else if text.starts_with(target, "mailto:") { true }
    else { false }
}

fn check_link(
    boundary: Str,
    scope: Str,
    rel_md: Str,
    doc: markdown.Document,
    raw_target: Str,
    doc_cache: Ref[List[DocCacheEntry]],
    errors: Ref[List[Str]]
) ~> Unit {
    if is_external_url(raw_target) {
        ()
    } else {
        let pair = match text.split_once_code(raw_target, 35) {
            text.SplitResult.Split { before: let path, after: let anchor } => (path, anchor),
            text.SplitResult.NotFound {} => (raw_target, ""),
        };
        let target_path = pair.0;
        let anchor = pair.1;
        if target_path == "" {
            if text.not(anchor == "") {
                if text.not(text.contains_str(doc.slugs, anchor)) {
                    push_error(errors, text.concat([rel_md, ": broken local anchor #", anchor]))
                } else {
                    ()
                }
            } else {
                ()
            }
        } else if text.starts_with(target_path, "/") {
            push_error(errors, text.concat([rel_md, ": absolute link not allowed: ", raw_target]))
        } else {
            match mycelium.resolve_link(boundary, rel_md, target_path) {
                mycelium.LinkTarget.Escape {} => push_error(
                    errors,
                    text.concat([rel_md, ": relative link '", raw_target, "' escapes ", scope])
                ),
                mycelium.LinkTarget.Missing {} => push_error(
                    errors,
                    text.concat([rel_md, ": broken relative link '", raw_target, "'"])
                ),
                mycelium.LinkTarget.Dir { ... } => (),
                mycelium.LinkTarget.File { rel_path: let resolved } =>
                    if text.both(text.not(anchor == ""), text.ends_with(resolved, ".md")) {
                        let slugs = get_slugs_for_file(doc_cache, resolved);
                        if text.not(text.contains_str(slugs, anchor)) {
                            push_error(
                                errors,
                                text.concat([
                                    rel_md,
                                    ": broken anchor #",
                                    anchor,
                                    " in target '",
                                    target_path,
                                    "'",
                                ])
                            )
                        } else {
                            ()
                        }
                    } else {
                        ()
                    },
            }
        }
    }
}

fn check_skill_dir(
    base_dir: Str,
    dir_name: Str,
    self_contained: Bool,
    doc_cache: Ref[List[DocCacheEntry]],
    errors: Ref[List[Str]]
) ~> Unit {
    let rel_skill = text.cat3(base_dir, "/", dir_name);
    let skill_md = text.cat2(rel_skill, "/SKILL.md");
    match mycelium.read_file(skill_md) {
        mycelium.ReadResult.Missing {} => push_error(errors, text.cat2(rel_skill, ": missing SKILL.md")),
        mycelium.ReadResult.Err { message: let msg } =>
            push_error(errors, text.cat3(skill_md, ": ", msg)),
        mycelium.ReadResult.Ok { text: let content } => match frontmatter.parse(content) {
            frontmatter.ParseResult.Err { reason: let reason } =>
                push_error(errors, text.cat3(skill_md, ": ", reason)),
            frontmatter.ParseResult.Ok { entries: let entries } => {
                let name = frontmatter.lookup(entries, "name");
                let desc = frontmatter.lookup(entries, "description");
                if text.not(name == dir_name) {
                    push_error(
                        errors,
                        text.concat([
                            skill_md,
                            ": frontmatter name '",
                            name,
                            "' != directory '",
                            dir_name,
                            "'",
                        ])
                    );
                } else {
                    ()
                };
                if desc == "" {
                    push_error(errors, text.cat2(skill_md, ": empty frontmatter description"));
                } else {
                    ()
                };
                let boundary = if self_contained { rel_skill } else { "." };
                let scope = if self_contained { text.cat2("skill root ", rel_skill) } else { "repository root" };
                for_each[Str](
                    mycelium.list_md_files(rel_skill),
                    rel_md => match get_doc_for_file(doc_cache, rel_md) {
                        Option.Some { value: let doc } => for_each[Str](
                            doc.links,
                            raw_target => check_link(
                                boundary,
                                scope,
                                rel_md,
                                doc,
                                raw_target,
                                doc_cache,
                                errors
                            )
                        ),
                        Option.None {} =>
                            push_error(errors, text.cat2(rel_md, ": missing or unreadable markdown file")),
                    }
                )
            },
        },
    }
}

fn check_skill_tree(
    base_dir: Str,
    self_contained: Bool,
    doc_cache: Ref[List[DocCacheEntry]],
    errors: Ref[List[Str]]
) ~> Unit {
    match mycelium.list_dirs(base_dir) {
        mycelium.DirList.Missing {} =>
            push_error(errors, text.cat2("missing skills directory: ", base_dir)),
        mycelium.DirList.Ok { dirs: let dirs } =>
            if text.is_empty[Str](dirs) {
                push_error(errors, text.cat2("no skill directories found under ", base_dir))
            } else {
                for_each[Str](
                    dirs,
                    dir_name => check_skill_dir(base_dir, dir_name, self_contained, doc_cache, errors)
                )
            },
    }
}

fn check_spore_block(
    spore_bin: Str,
    rel_md: Str,
    blk: markdown.SporeBlock,
    errors: Ref[List[Str]]
) ~> Unit {
    let idx_str = text.int_to_str(blk.index);
    let stem = text.cat3(text.file_stem(rel_md), "_", idx_str);
    let prefix = text.concat([rel_md, ":", text.int_to_str(blk.line_no), " (block #", idx_str, "): "]);
    match mycelium.run_spore_snippet(spore_bin, "check", stem, blk.code) {
        mycelium.CheckResult.Fail { detail: let detail } =>
            push_error(errors, text.concat([prefix, "spore check failed:\n", detail])),
        mycelium.CheckResult.Missing {} =>
            push_error(errors, text.cat2(prefix, "spore check failed")),
        mycelium.CheckResult.Ok {} => {
            match mycelium.run_spore_snippet(spore_bin, "format", stem, blk.code) {
                mycelium.CheckResult.Ok {} => (),
                mycelium.CheckResult.Missing {} =>
                    push_error(errors, text.cat2(prefix, "spore format --check failed")),
                mycelium.CheckResult.Fail { detail: let detail } =>
                    push_error(errors, text.concat([prefix, "spore format --check failed:\n", detail])),
            };
            if blk.has_test {
                match mycelium.run_spore_snippet(spore_bin, "test", stem, blk.code) {
                    mycelium.CheckResult.Ok {} => (),
                    mycelium.CheckResult.Missing {} =>
                        push_error(errors, text.cat2(prefix, "spore test failed")),
                    mycelium.CheckResult.Fail { detail: let detail } =>
                        push_error(errors, text.concat([prefix, "spore test failed:\n", detail])),
                }
            } else {
                ()
            }
        },
    }
}

fn check_spore_code_blocks(
    spore_bin: Str,
    doc_cache: Ref[List[DocCacheEntry]],
    errors: Ref[List[Str]]
) ~> Unit {
    let block_count = Ref.new(0);
    for_each[Str](
        mycelium.list_md_files("skills"),
        rel_md => match get_doc_for_file(doc_cache, rel_md) {
            Option.Some { value: let doc } => for_each[markdown.SporeBlock](
                doc.spore_blocks,
                blk => {
                    Ref.set(block_count, Ref.get(block_count) + 1);
                    check_spore_block(spore_bin, rel_md, blk, errors)
                }
            ),
            Option.None {} =>
                push_error(errors, text.cat2(rel_md, ": missing or unreadable markdown file")),
        }
    );
    if Ref.get(block_count) == 0 {
        push_error(errors, "no fenced ```spore code blocks found under skills/")
    } else {
        ()
    }
}

type VerifyCase {
    pub field label: Str;
    pub field env_mode: Str;
    pub field args: List[Str];
    pub field expect_rc: Str;
    pub field expect_stdout: List[Str];
    pub field forbid_stdout: List[Str];
    pub field expect_stderr: List[Str];
}

fn run_verify_case(spore_bin: Str, spec: VerifyCase, errors: Ref[List[Str]]) ~> Unit {
    match mycelium.run_verify_script(spore_bin, spec.env_mode, spec.args) {
        mycelium.ScriptRun.Err { message: let msg } =>
            push_error(errors, text.concat(["spore_check.sh [", spec.label, "]: ", msg])),
        mycelium.ScriptRun.Ok { code: let rc, stdout: let out, stderr: let err } =>
            if text.not(rc == spec.expect_rc) {
                push_error(
                    errors,
                    text.concat([
                        "spore_check.sh [",
                        spec.label,
                        "]: expected exit ",
                        spec.expect_rc,
                        ", got ",
                        rc,
                        "\nstdout: ",
                        out,
                        "\nstderr: ",
                        err,
                    ])
                )
            } else {
                for_each[Str](
                    spec.expect_stdout,
                    needle => if text.not(text.contains(out, needle)) {
                        push_error(
                            errors,
                            text.concat([
                                "spore_check.sh [",
                                spec.label,
                                "]: expected '",
                                needle,
                                "' in stdout, got:\n",
                                out,
                            ])
                        )
                    } else {
                        ()
                    }
                );
                for_each[Str](
                    spec.forbid_stdout,
                    needle => if text.contains(out, needle) {
                        push_error(
                            errors,
                            text.concat([
                                "spore_check.sh [",
                                spec.label,
                                "]: unexpected '",
                                needle,
                                "' in stdout, got:\n",
                                out,
                            ])
                        )
                    } else {
                        ()
                    }
                );
                for_each[Str](
                    spec.expect_stderr,
                    needle => if text.not(text.contains(err, needle)) {
                        push_error(
                            errors,
                            text.concat([
                                "spore_check.sh [",
                                spec.label,
                                "]: expected '",
                                needle,
                                "' in stderr, got:\n",
                                err,
                            ])
                        )
                    } else {
                        ()
                    }
                )
            },
    }
}

fn verify_script_cases() -> List[VerifyCase] {
    [
        VerifyCase {
            label: "unavailable",
            env_mode: "unavailable",
            args: ["@valid_test.sp"],
            expect_rc: "2",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: ["CHECK spore UNAVAILABLE"],
        },
        VerifyCase {
            label: "unknown-flag",
            env_mode: "normal",
            args: ["--unknown-flag", "@valid_test.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "missing-file",
            env_mode: "normal",
            args: ["@does-not-exist.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "valid-test",
            env_mode: "normal",
            args: ["@valid_test.sp"],
            expect_rc: "0",
            expect_stdout: ["CHECK spore-check exit=0", "CHECK spore-test exit=0"],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "valid-main-interpret",
            env_mode: "normal",
            args: ["--format", "--interpret", "@valid_main.sp"],
            expect_rc: "0",
            expect_stdout: [
                "CHECK spore-format exit=0",
                "CHECK spore-check exit=0",
                "CHECK spore-interpret exit=0 run_rc=0",
            ],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "unformatted",
            env_mode: "normal",
            args: ["--format", "@unformatted.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "type-error",
            env_mode: "normal",
            args: ["@type_err.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "failing-test",
            env_mode: "normal",
            args: ["@fail_test.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "require-test-missing",
            env_mode: "normal",
            args: ["--require-test", "@no_test.sp"],
            expect_rc: "1",
            expect_stdout: [],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "skip-test",
            env_mode: "normal",
            args: ["--skip-test", "@fail_test.sp"],
            expect_rc: "0",
            expect_stdout: ["CHECK spore-check exit=0"],
            forbid_stdout: ["CHECK spore-test"],
            expect_stderr: [],
        },
        VerifyCase {
            label: "interpret-no-main",
            env_mode: "normal",
            args: ["--interpret", "@no_test.sp"],
            expect_rc: "0",
            expect_stdout: ["CHECK spore-interpret skipped"],
            forbid_stdout: [],
            expect_stderr: [],
        },
        VerifyCase {
            label: "interpret-cache-report",
            env_mode: "cache_report",
            args: ["--interpret", "@valid_main.sp"],
            expect_rc: "0",
            expect_stdout: ["CHECK spore-interpret exit=0 run_rc=0"],
            forbid_stdout: [],
            expect_stderr: [],
        },
    ]
}

fn check_spore_verify_script(spore_bin: Str, errors: Ref[List[Str]]) ~> Unit {
    let script_rel = "skills/spore-verify/scripts/spore_check.sh";
    match mycelium.check_bash_syntax(script_rel) {
        mycelium.CheckResult.Missing {} =>
            push_error(errors, text.cat2("missing helper script: ", script_rel)),
        mycelium.CheckResult.Fail { detail: let detail } =>
            push_error(errors, text.concat(["bash -n failed on ", script_rel, ":\n", detail])),
        mycelium.CheckResult.Ok {} =>
            for_each[VerifyCase](verify_script_cases(), spec => run_verify_case(spore_bin, spec, errors)),
    }
}

pub fn run(opts: Options) ~> mycelium.Exit {
    let doc_cache = Ref.new[List[DocCacheEntry]]([]);
    let errors = Ref.new[List[Str]]([]);

    check_skill_tree("skills", true, doc_cache, errors);
    check_skill_tree(".agents/skills", true, doc_cache, errors);

    if text.not(opts.metadata_only) {
        match mycelium.resolve_spore(opts.spore_bin) {
            mycelium.SporeBinResult.Err { message: let msg } => push_error(errors, msg),
            mycelium.SporeBinResult.Ok { path: let spore_bin } => {
                check_spore_code_blocks(spore_bin, doc_cache, errors);
                check_spore_verify_script(spore_bin, errors)
            },
        }
    } else {
        ()
    };

    let collected = text.reverse[Str](Ref.get(errors));
    if text.is_empty[Str](collected) {
        mycelium.println_out("All user and maintainer skill checks passed.");
        mycelium.Exit.Success {}
    } else {
        for_each[Str](collected, err => mycelium.println_err(text.cat2("ERROR: ", err)));
        let count_str = text.int_to_str(text.length[Str](collected));
        mycelium.println_err(text.concat(["\nSkill validation failed with ", count_str, " error(s)."]));
        mycelium.Exit.Failure {}
    }
}
