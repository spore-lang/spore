import native;

pub type Exit {
    cases {
        Success;
        Failure;
        Usage;
    }
}

pub type DirList {
    cases {
        Missing;
        Ok { pub field dirs: List[Str]; }
    }
}

pub type ReadResult {
    cases {
        Missing;
        Ok { pub field text: Str; }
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

pub type SporeBinResult {
    cases {
        Ok { pub field path: Str; }
        Err { pub field message: Str; }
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

pub fn list_dirs(rel_dir: Str) ~> DirList {
    match native.list_dirs(rel_dir) {
        List.Item { value: let tag, rest: let items } => if tag == "ok" {
            DirList.Ok { dirs: items }
        } else {
            DirList.Missing {}
        },
        _ => DirList.Missing {},
    }
}

pub fn list_md_files(rel_dir: Str) ~> List[Str] {
    native.list_md_files(rel_dir)
}

pub fn read_file(rel_path: Str) ~> ReadResult {
    match native.read_file(rel_path) {
        List.Item { value: let tag, rest: List.Item { value: let payload, ... } } => if tag == "ok" {
            ReadResult.Ok { text: payload }
        } else {
            ReadResult.Err { message: payload }
        },
        List.Item { value: let tag, ... } => if tag == "missing" {
            ReadResult.Missing {}
        } else {
            ReadResult.Err { message: "unexpected host reply" }
        },
        _ => ReadResult.Err { message: "unexpected host reply" },
    }
}

pub fn resolve_link(boundary_rel: Str, from_md_rel: Str, target: Str) ~> LinkTarget {
    match native.resolve_link(boundary_rel, from_md_rel, target) {
        List.Item { value: let tag, rest: let tail } => if tag == "escape" {
            LinkTarget.Escape {}
        } else if tag == "missing" {
            LinkTarget.Missing {}
        } else if tag == "file" {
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

pub fn resolve_spore(explicit: Str) ~> SporeBinResult {
    match native.resolve_spore(explicit) {
        List.Item { value: let tag, rest: List.Item { value: let payload, ... } } => if tag == "ok" {
            SporeBinResult.Ok { path: payload }
        } else {
            SporeBinResult.Err { message: payload }
        },
        _ => SporeBinResult.Err { message: "unexpected host reply resolving spore binary" },
    }
}

pub fn run_spore_snippet(spore_bin: Str, mode: Str, stem: Str, code: Str) ~> CheckResult {
    match native.run_spore_snippet(spore_bin, mode, stem, code) {
        List.Item { value: let tag, rest: let tail } => if tag == "ok" {
            CheckResult.Ok {}
        } else {
            match tail {
                List.Item { value: let detail, ... } => CheckResult.Fail { detail: detail },
                _ => CheckResult.Fail { detail: "command failed" },
            }
        },
        _ => CheckResult.Fail { detail: "unexpected host reply" },
    }
}

pub fn check_bash_syntax(rel_path: Str) ~> CheckResult {
    match native.check_bash_syntax(rel_path) {
        List.Item { value: let tag, rest: let tail } => if tag == "ok" {
            CheckResult.Ok {}
        } else if tag == "missing" {
            CheckResult.Missing {}
        } else {
            match tail {
                List.Item { value: let detail, ... } => CheckResult.Fail { detail: detail },
                _ => CheckResult.Fail { detail: "bash -n failed" },
            }
        },
        _ => CheckResult.Fail { detail: "unexpected host reply" },
    }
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
