import native;

pub type Exit {
    cases {
        Success;
        Failure;
        Usage;
    }
}

pub type ListReply {
    cases {
        Missing;
        Ok { pub field items: List[Str]; }
        Err { pub field message: Str; }
    }
}

pub type TextReply {
    cases {
        Missing;
        Ok { pub field value: Str; }
        Err { pub field message: Str; }
    }
}

pub type LinkTarget {
    cases {
        Escape;
        Missing;
        File { pub field rel_path: Str; }
        Dir { pub field rel_path: Str; }
    }
}

pub type CheckResult {
    cases {
        Ok;
        Missing;
        Fail { pub field detail: Str; }
    }
}

pub type ScriptRun {
    cases {
        Ok {
            pub field code: Str;
            pub field stdout: Str;
            pub field stderr: Str;
        }
        Err { pub field message: Str; }
    }
}

pub open static App = List[Str] ~> Exit;

pub fn println_out(text: Str) ~> Unit {
    native.println_out(text)
}

pub fn println_err(text: Str) ~> Unit {
    native.println_err(text)
}

fn decode_list(raw: List[Str], fallback: Str) -> ListReply {
    match raw {
        List.Item { value: let tag, rest: let items } =>
            if tag == "ok" { ListReply.Ok { items: items } }
        else if tag == "missing" { ListReply.Missing {} }
        else {
            match items {
                List.Item { value: let msg, ... } => ListReply.Err { message: msg },
                _ => ListReply.Err { message: fallback },
            }
        },
        _ => ListReply.Err { message: fallback },
    }
}

fn decode_text(raw: List[Str], fallback: Str) -> TextReply {
    match raw {
        List.Item { value: let tag, rest: List.Item { value: let payload, ... } } =>
            if tag == "ok" { TextReply.Ok { value: payload } }
        else { TextReply.Err { message: payload } },
        List.Item { value: let tag, ... } =>
            if tag == "missing" { TextReply.Missing {} }
        else { TextReply.Err { message: fallback } },
        _ => TextReply.Err { message: fallback },
    }
}

fn decode_check(raw: List[Str], fallback: Str) -> CheckResult {
    match raw {
        List.Item { value: let tag, rest: let tail } =>
            if tag == "ok" { CheckResult.Ok {} }
        else if tag == "missing" { CheckResult.Missing {} }
        else {
            match tail {
                List.Item { value: let detail, ... } => CheckResult.Fail { detail: detail },
                _ => CheckResult.Fail { detail: fallback },
            }
        },
        _ => CheckResult.Fail { detail: fallback },
    }
}

pub fn list_dirs(rel_dir: Str) ~> ListReply {
    decode_list(native.list_dirs(rel_dir), "failed to list directory")
}

pub fn list_md_files(rel_dir: Str) ~> List[Str] {
    native.list_md_files(rel_dir)
}

pub fn read_file(rel_path: Str) ~> TextReply {
    decode_text(native.read_file(rel_path), "unexpected host reply reading file")
}

pub fn resolve_link(boundary_rel: Str, from_md_rel: Str, target: Str) ~> LinkTarget {
    match native.resolve_link(boundary_rel, from_md_rel, target) {
        List.Item { value: let tag, rest: let tail } =>
            if tag == "escape" { LinkTarget.Escape {} }
        else if tag == "file" {
            match tail {
                List.Item { value: let rel, ... } => LinkTarget.File { rel_path: rel },
                _ => LinkTarget.Missing {},
            }
        } else if tag == "dir" {
            match tail {
                List.Item { value: let rel, ... } => LinkTarget.Dir { rel_path: rel },
                _ => LinkTarget.Missing {},
            }
        } else {
            LinkTarget.Missing {}
        },
        _ => LinkTarget.Missing {},
    }
}

pub fn resolve_spore(explicit: Str) ~> TextReply {
    decode_text(native.resolve_spore(explicit), "unexpected host reply resolving spore binary")
}

pub fn run_spore_snippet(spore_bin: Str, mode: Str, stem: Str, code: Str) ~> CheckResult {
    decode_check(native.run_spore_snippet(spore_bin, mode, stem, code), "command failed")
}

pub fn check_bash_syntax(rel_path: Str) ~> CheckResult {
    decode_check(native.check_bash_syntax(rel_path), "bash -n failed")
}

pub fn run_verify_script(spore_bin: Str, env_mode: Str, args: List[Str]) ~> ScriptRun {
    match native.run_verify_script(spore_bin, env_mode, args) {
        List.Item {
            value: let tag,
            rest: List.Item {
                value: let code,
                rest: List.Item {
                    value: let stdout,
                    rest: List.Item { value: let stderr, ... },
                },
            },
        } => if tag == "ok" {
            ScriptRun.Ok { code: code, stdout: stdout, stderr: stderr }
        } else {
            ScriptRun.Err { message: code }
        },
        List.Item { value: _, rest: List.Item { value: let msg, ... } } =>
            ScriptRun.Err { message: msg },
        _ => ScriptRun.Err { message: "unexpected host reply running verify script" },
    }
}
