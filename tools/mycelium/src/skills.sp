## Skill validation workflow: frontmatter, markdown links/anchors, ```spore blocks, and spore_check.sh.

import frontmatter;
import markdown;
import mycelium;
import result;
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
            mycelium.TextReply.Ok { value: let content } =>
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
        mycelium.TextReply.Missing {} => push_error(errors, text.cat2(rel_skill, ": missing SKILL.md")),
        mycelium.TextReply.Err { message: let msg } =>
            push_error(errors, text.cat3(skill_md, ": ", msg)),
        mycelium.TextReply.Ok { value: let content } => match frontmatter.parse(content) {
            result.Result.Err { error: let reason } =>
                push_error(errors, text.cat3(skill_md, ": ", reason)),
            result.Result.Ok { value: let entries } => {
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
        mycelium.ListReply.Ok { items: let dirs } =>
            if text.is_empty[Str](dirs) {
                push_error(errors, text.cat2("no skill directories found under ", base_dir))
            } else {
                for_each[Str](
                    dirs,
                    dir_name => check_skill_dir(base_dir, dir_name, self_contained, doc_cache, errors)
                )
            },
        _ => push_error(errors, text.cat2("missing skills directory: ", base_dir)),
    }
}

fn strip_word_prefix(s: Str, word: Str) -> Option[Str] {
    match text.strip_prefix(s, word) {
        Option.Some { value: let rest } => match Str.scalars(rest) {
            List.Item { value: let c, ... } =>
                if text.is_space(c) { Option[Str].Some { value: text.trim_start(rest) } }
            else { Option[Str].None {} },
            List.Empty {} => Option[Str].None {},
        },
        Option.None {} => Option[Str].None {},
    }
}

fn line_has_test_fn(line: Str) -> Bool {
    let s = text.trim_start(line);
    let after_pub = match strip_word_prefix(s, "pub") {
        Option.Some { value: let rest } => rest,
        Option.None {} => s,
    };
    match strip_word_prefix(after_pub, "fn") {
        Option.Some { value: let rest } => text.starts_with(rest, "test_"),
        Option.None {} => false,
    }
}

fn code_has_test_fn(code: Str) -> Bool {
    text.any[Str](text.split_lines_preserve(code), line_has_test_fn)
}

fn check_spore_block(
    spore_bin: Str,
    rel_md: Str,
    spore_index: Int,
    blk: markdown.CodeBlock,
    errors: Ref[List[Str]]
) ~> Unit {
    let idx_str = text.int_to_str(spore_index);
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
            if code_has_test_fn(blk.code) {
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
            Option.Some { value: let doc } => {
                let file_idx = Ref.new(0);
                for_each[markdown.CodeBlock](
                    text.filter[markdown.CodeBlock](doc.blocks, blk => blk.lang == "spore"),
                    blk => {
                        let next_idx = Ref.get(file_idx) + 1;
                        Ref.set(file_idx, next_idx);
                        Ref.set(block_count, Ref.get(block_count) + 1);
                        check_spore_block(spore_bin, rel_md, next_idx, blk, errors)
                    }
                )
            },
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
    let check_needles = (
        stream_name: Str,
        content: Str,
        needles: List[Str],
        must_contain: Bool
    ) => for_each[Str](
        needles,
        needle => {
            let hit = text.contains(content, needle);
            if must_contain {
                if text.not(hit) {
                    push_error(
                        errors,
                        text.concat([
                            "spore_check.sh [",
                            spec.label,
                            "]: expected '",
                            needle,
                            "' in ",
                            stream_name,
                            ", got:\n",
                            content,
                        ])
                    )
                } else {
                    ()
                }
            } else if hit {
                push_error(
                    errors,
                    text.concat([
                        "spore_check.sh [",
                        spec.label,
                        "]: unexpected '",
                        needle,
                        "' in ",
                        stream_name,
                        ", got:\n",
                        content,
                    ])
                )
            } else {
                ()
            }
        }
    );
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
                check_needles("stdout", out, spec.expect_stdout, true);
                check_needles("stdout", out, spec.forbid_stdout, false);
                check_needles("stderr", err, spec.expect_stderr, true)
            },
    }
}

fn verify_case(
    label: Str,
    env_mode: Str,
    args: List[Str],
    expect_rc: Str,
    expect_stdout: List[Str],
    forbid_stdout: List[Str],
    expect_stderr: List[Str]
) -> VerifyCase {
    VerifyCase {
        label: label,
        env_mode: env_mode,
        args: args,
        expect_rc: expect_rc,
        expect_stdout: expect_stdout,
        forbid_stdout: forbid_stdout,
        expect_stderr: expect_stderr,
    }
}

fn fail_case(label: Str, args: List[Str]) -> VerifyCase {
    verify_case(label, "normal", args, "1", [], [], [])
}

fn verify_script_cases() -> List[VerifyCase] {
    [
        verify_case("unavailable", "unavailable", ["@valid_test.sp"], "2", [], [], ["CHECK spore UNAVAILABLE"]),
        fail_case("unknown-flag", ["--unknown-flag", "@valid_test.sp"]),
        fail_case("missing-file", ["@does-not-exist.sp"]),
        verify_case(
            "valid-test",
            "normal",
            ["@valid_test.sp"],
            "0",
            ["CHECK spore-check exit=0", "CHECK spore-test exit=0"],
            [],
            []
        ),
        verify_case(
            "valid-main-interpret",
            "normal",
            ["--format", "--interpret", "@valid_main.sp"],
            "0",
            [
                "CHECK spore-format exit=0",
                "CHECK spore-check exit=0",
                "CHECK spore-interpret exit=0 run_rc=0",
            ],
            [],
            []
        ),
        fail_case("unformatted", ["--format", "@unformatted.sp"]),
        fail_case("type-error", ["@type_err.sp"]),
        fail_case("failing-test", ["@fail_test.sp"]),
        fail_case("require-test-missing", ["--require-test", "@no_test.sp"]),
        verify_case(
            "skip-test",
            "normal",
            ["--skip-test", "@fail_test.sp"],
            "0",
            ["CHECK spore-check exit=0"],
            ["CHECK spore-test"],
            []
        ),
        verify_case(
            "interpret-no-main",
            "normal",
            ["--interpret", "@no_test.sp"],
            "0",
            ["CHECK spore-interpret skipped"],
            [],
            []
        ),
        verify_case(
            "interpret-cache-report",
            "cache_report",
            ["--interpret", "@valid_main.sp"],
            "0",
            ["CHECK spore-interpret exit=0 run_rc=0"],
            [],
            []
        ),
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
            mycelium.TextReply.Ok { value: let spore_bin } => {
                check_spore_code_blocks(spore_bin, doc_cache, errors);
                check_spore_verify_script(spore_bin, errors)
            },
            mycelium.TextReply.Err { message: let msg } => push_error(errors, msg),
            mycelium.TextReply.Missing {} => push_error(errors, "spore binary not found"),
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
