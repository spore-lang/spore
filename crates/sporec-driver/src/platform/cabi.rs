//! Deterministic C ABI header, pkg-config, and manifest generation.
use super::{Abi, Checked, Origin, Signature};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const C_ABI_VERSION_MAJOR: u32 = 0;
pub const C_ABI_VERSION_MINOR: u32 = 1;
pub const C_ABI_VERSION: &str = "0.1";
pub const DEFAULT_OUT_DIR: &str = "target/cabi";
pub const SPORE_H: &str = include_str!("../../../spore-cabi/include/spore.h");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CAbiBuild {
    pub project_root: PathBuf,
    pub out_dir: PathBuf,
    pub prefix: String,
    pub header: String,
    pub sdk_header: bool,
    pub pkg_config: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CAbiArtifacts {
    pub out_dir: PathBuf,
    pub files: Vec<PathBuf>,
}

fn is_c_or_cpp_keyword(s: &str) -> bool {
    matches!(
        s,
        "alignas"
            | "alignof"
            | "and"
            | "and_eq"
            | "asm"
            | "auto"
            | "bitand"
            | "bitor"
            | "bool"
            | "break"
            | "case"
            | "catch"
            | "char"
            | "char8_t"
            | "char16_t"
            | "char32_t"
            | "class"
            | "compl"
            | "concept"
            | "const"
            | "consteval"
            | "constexpr"
            | "constinit"
            | "const_cast"
            | "continue"
            | "co_await"
            | "co_return"
            | "co_yield"
            | "decltype"
            | "default"
            | "delete"
            | "do"
            | "double"
            | "dynamic_cast"
            | "else"
            | "enum"
            | "explicit"
            | "export"
            | "extern"
            | "false"
            | "float"
            | "for"
            | "friend"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "mutable"
            | "namespace"
            | "new"
            | "noexcept"
            | "not"
            | "not_eq"
            | "nullptr"
            | "operator"
            | "or"
            | "or_eq"
            | "private"
            | "protected"
            | "public"
            | "register"
            | "reinterpret_cast"
            | "requires"
            | "restrict"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "static_assert"
            | "static_cast"
            | "struct"
            | "switch"
            | "template"
            | "this"
            | "thread_local"
            | "throw"
            | "true"
            | "try"
            | "typedef"
            | "typeid"
            | "typename"
            | "union"
            | "unsigned"
            | "using"
            | "virtual"
            | "void"
            | "volatile"
            | "wchar_t"
            | "while"
            | "xor"
            | "xor_eq"
            | "_Alignas"
            | "_Alignof"
            | "_Atomic"
            | "_Bool"
            | "_Complex"
            | "_Generic"
            | "_Imaginary"
            | "_Noreturn"
            | "_Static_assert"
            | "_Thread_local"
    )
}

pub fn is_c_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !is_c_or_cpp_keyword(s)
}

pub fn default_prefix_for(package: &str) -> Result<String, String> {
    let candidate = package.replace('-', "_");
    if is_c_ident(&candidate) {
        return Ok(candidate);
    }
    Err(format!(
        "cannot derive a C identifier prefix from platform '{package}'; set `[platform.c-abi] prefix = \"...\"`"
    ))
}

pub fn validate_header_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.starts_with(['.', '-'])
        || name.contains(['/', '\\'])
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(format!(
            "invalid C ABI header filename '{name}': expected a single relative filename starting with [A-Za-z0-9_] and using [A-Za-z0-9._-]"
        ));
    }
    if matches!(name, "spore.h" | "spore-cabi.pc" | "cabi-manifest.json") {
        return Err(format!(
            "C ABI header filename '{name}' conflicts with a reserved artifact name"
        ));
    }
    Ok(())
}

pub fn validate_relative_out_dir(path: &Path) -> Result<(), String> {
    let mut empty = true;
    for component in path.components() {
        empty = false;
        if !matches!(component, Component::Normal(_)) {
            return Err(format!(
                "invalid C ABI out-dir '{}': expected a relative path inside the project without '.' or '..'",
                path.display()
            ));
        }
    }
    if empty {
        return Err("C ABI out-dir cannot be empty".into());
    }
    Ok(())
}

fn to_pascal_case(prefix: &str) -> String {
    let mut out = String::new();
    for part in prefix.split('_').filter(|p| !p.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        out.push_str(prefix);
    }
    out
}

fn format_abi_doc(abi: &Abi) -> String {
    match abi {
        Abi::Unit => "Unit".into(),
        Abi::Bool => "Bool".into(),
        Abi::Int => "Int".into(),
        Abi::Float => "Float".into(),
        Abi::Str => "Str".into(),
        Abi::Strings => "List[Str]".into(),
        Abi::Bytes => "List[Byte]".into(),
        Abi::Handle => "HostHandle".into(),
        Abi::Option(inner) => format!("Option[{}]", format_abi_doc(inner)),
        Abi::HandleResult(inner) => format!("HandleResult[{}]", format_abi_doc(inner)),
    }
}

fn format_sig_doc(sig: &Signature) -> String {
    let inputs = sig
        .inputs
        .iter()
        .map(format_abi_doc)
        .collect::<Vec<_>>()
        .join(", ");
    format!("({inputs}) ~> {}", format_abi_doc(&sig.result))
}

fn c_abi_primitive_name(abi: &Abi) -> &'static str {
    match abi {
        Abi::Unit => "SPORE_ABI_UNIT",
        Abi::Bool => "SPORE_ABI_BOOL",
        Abi::Int => "SPORE_ABI_INT",
        Abi::Float => "SPORE_ABI_FLOAT",
        Abi::Str => "SPORE_ABI_STR",
        Abi::Strings => "SPORE_ABI_STRINGS",
        Abi::Bytes => "SPORE_ABI_BYTES",
        Abi::Handle => "SPORE_ABI_HANDLE",
        Abi::Option(_) => "SPORE_ABI_OPTION",
        Abi::HandleResult(_) => "SPORE_ABI_HANDLE_RESULT",
    }
}

fn emit_abi_expr(
    abi: &Abi,
    out: &mut String,
    temps: &mut Vec<String>,
    counter: &mut usize,
) -> String {
    let var = format!("_abi_{counter}");
    *counter += 1;
    match abi {
        Abi::Option(inner) => {
            let inner_var = emit_abi_expr(inner, out, temps, counter);
            let _ = writeln!(
                out,
                "  SporeAbiType *{var} = spore_abi_option({inner_var});"
            );
            let _ = writeln!(
                out,
                "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
            );
        }
        Abi::HandleResult(inner) => {
            let inner_var = emit_abi_expr(inner, out, temps, counter);
            let _ = writeln!(
                out,
                "  SporeAbiType *{var} = spore_abi_handle_result({inner_var});"
            );
            let _ = writeln!(
                out,
                "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
            );
        }
        other => {
            let _ = writeln!(
                out,
                "  SporeAbiType *{var} = spore_abi_primitive({});",
                c_abi_primitive_name(other)
            );
            let _ = writeln!(
                out,
                "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
            );
        }
    }
    temps.push(var.clone());
    var
}

fn escape_c_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn emit_signature_call(
    prefix_arr: &str,
    index: usize,
    sig: &Signature,
    register_call: impl FnOnce(&str, usize, &str) -> String,
    out: &mut String,
    temps: &mut Vec<String>,
    counter: &mut usize,
) {
    let mut arg_vars = Vec::with_capacity(sig.inputs.len());
    for input in &sig.inputs {
        arg_vars.push(emit_abi_expr(input, out, temps, counter));
    }
    let res_var = emit_abi_expr(&sig.result, out, temps, counter);
    let _ = writeln!(out, "  {{");
    let (arr_ref, argc) = if arg_vars.is_empty() {
        ("NULL".to_owned(), 0usize)
    } else {
        let arr_name = format!("{prefix_arr}_{index}");
        let _ = writeln!(
            out,
            "    const SporeAbiType *{arr_name}[] = {{ {} }};",
            arg_vars.join(", ")
        );
        (arr_name, arg_vars.len())
    };
    let stmt = register_call(&arr_ref, argc, &res_var);
    let _ = writeln!(out, "    {stmt}");
    let _ = writeln!(out, "  }}");
    let _ = writeln!(out, "  if (_status != SPORE_OK) goto cleanup;");
}

pub fn emit_c_header(
    origin: &Origin,
    operations: &BTreeMap<String, Signature>,
    exports: &BTreeMap<String, Signature>,
    prefix: &str,
) -> Result<String, String> {
    if !is_c_ident(prefix) {
        return Err(format!(
            "invalid C header prefix '{prefix}', expected [A-Za-z_][A-Za-z0-9_]*"
        ));
    }
    for name in operations.keys().chain(exports.keys()) {
        if !is_c_ident(name) {
            return Err(format!(
                "platform symbol '{name}' is not a valid C identifier"
            ));
        }
    }
    let mut struct_fields = BTreeSet::new();
    for name in operations.keys() {
        for field in [name.clone(), format!("{name}_ctx"), format!("{name}_drop")] {
            if !struct_fields.insert(field.clone()) {
                return Err(format!(
                    "platform operation '{name}' collides with generated host struct member '{field}'"
                ));
            }
        }
    }

    let upper = prefix.to_ascii_uppercase();
    let guard = format!("SPORE_GENERATED_{upper}_H");
    let struct_name = format!("{}HostOps", to_pascal_case(prefix));

    let mut out = String::new();
    let _ = writeln!(
        out,
        "/* Generated by Spore C ABI builder. Do not edit manually. */"
    );
    let _ = writeln!(out, "#ifndef {guard}");
    let _ = writeln!(out, "#define {guard}");
    let _ = writeln!(out);
    let _ = writeln!(out, "#include \"spore.h\"");
    let _ = writeln!(
        out,
        "#if !defined(SPORE_CABI_VERSION_MAJOR) || !defined(SPORE_CABI_VERSION_MINOR) || \\"
    );
    let _ = writeln!(
        out,
        "    SPORE_CABI_VERSION_MAJOR != {C_ABI_VERSION_MAJOR}u || SPORE_CABI_VERSION_MINOR != {C_ABI_VERSION_MINOR}u"
    );
    let _ = writeln!(
        out,
        "#error \"{prefix} generated header requires Spore C ABI {C_ABI_VERSION}; regenerate with `spore build`\""
    );
    let _ = writeln!(out, "#endif");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "#define {upper}_PLATFORM_PACKAGE \"{}\"",
        escape_c_str(&origin.package)
    );
    let _ = writeln!(
        out,
        "#define {upper}_PLATFORM_VERSION \"{}\"",
        escape_c_str(&origin.version)
    );
    let _ = writeln!(
        out,
        "#define {upper}_PLATFORM_MODULE \"{}\"",
        escape_c_str(&origin.module)
    );
    let _ = writeln!(
        out,
        "#define {upper}_PLATFORM_TARGET \"{}\"",
        escape_c_str(&origin.target)
    );
    let _ = writeln!(out);

    let _ = writeln!(out, "typedef struct {struct_name} {{");
    if operations.is_empty() {
        let _ = writeln!(out, "  int _unused;");
    } else {
        for (name, sig) in operations {
            let _ = writeln!(out, "  /* {}: {} */", name, format_sig_doc(sig));
            let _ = writeln!(out, "  SporeOperationFn {name};");
            let _ = writeln!(out, "  void *{name}_ctx;");
            let _ = writeln!(out, "  void (*{name}_drop)(void *);");
        }
    }
    let _ = writeln!(out, "}} {struct_name};");
    let _ = writeln!(out);

    let _ = writeln!(out, "static inline SporeStatus {prefix}_register_bindings(");
    let _ = writeln!(out, "    SporeBindings *bindings,");
    let _ = writeln!(out, "    const {struct_name} *ops,");
    let _ = writeln!(out, "    SporeError **out_err) {{");
    let _ = writeln!(out, "  if (out_err) *out_err = NULL;");
    let _ = writeln!(
        out,
        "  if (!bindings || !ops) return SPORE_ERR_INVALID_ARG;"
    );
    if operations.is_empty() {
        let _ = writeln!(out, "  (void)ops;");
    }
    let _ = writeln!(out, "  SporeStatus _status = SPORE_OK;");

    let mut temps = Vec::new();
    let mut counter = 0usize;
    let mut body = String::new();

    for (index, (name, sig)) in operations.iter().enumerate() {
        emit_signature_call(
            "_op_args",
            index,
            sig,
            |arr_ref, argc, res_var| {
                format!(
                    "_status = spore_bindings_add_operation(bindings, \"{name}\", {arr_ref}, {argc}, {res_var}, ops->{name}, ops->{name}_ctx, ops->{name}_drop, out_err);"
                )
            },
            &mut body,
            &mut temps,
            &mut counter,
        );
    }

    for (index, (name, sig)) in exports.iter().enumerate() {
        emit_signature_call(
            "_exp_args",
            index,
            sig,
            |arr_ref, argc, res_var| {
                format!(
                    "_status = spore_bindings_add_export(bindings, \"{name}\", {arr_ref}, {argc}, {res_var}, out_err);"
                )
            },
            &mut body,
            &mut temps,
            &mut counter,
        );
    }

    for temp in &temps {
        let _ = writeln!(out, "  SporeAbiType *{temp} = NULL;");
    }
    let body = body.replace("  SporeAbiType *", "  ");
    out.push_str(&body);
    if !temps.is_empty() {
        let _ = writeln!(out, "cleanup:");
        for temp in temps.iter().rev() {
            let _ = writeln!(out, "  spore_abi_free({temp});");
        }
    }
    let _ = writeln!(out, "  return _status;");
    let _ = writeln!(out, "}}");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "static inline SporeOrigin {prefix}_expected_origin(const char *root_or_null) {{"
    );
    let _ = writeln!(out, "  SporeOrigin origin = {{");
    let _ = writeln!(out, "    root_or_null,");
    let _ = writeln!(out, "    {upper}_PLATFORM_PACKAGE,");
    let _ = writeln!(out, "    {upper}_PLATFORM_VERSION,");
    let _ = writeln!(out, "    {upper}_PLATFORM_MODULE,");
    let _ = writeln!(out, "    {upper}_PLATFORM_TARGET");
    let _ = writeln!(out, "  }};");
    let _ = writeln!(out, "  return origin;");
    let _ = writeln!(out, "}}");
    for (name, sig) in exports {
        emit_export_wrapper(&mut out, prefix, name, sig);
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "#endif");
    Ok(out)
}

fn emit_export_wrapper(out: &mut String, prefix: &str, name: &str, sig: &Signature) {
    let mut params = vec!["SporeInstance *instance".to_owned()];
    let mut borrowed_checks = Vec::new();
    let mut owned_vals = Vec::new();
    let mut arg_exprs = Vec::with_capacity(sig.inputs.len());
    let mut init_stmts = Vec::new();

    for (i, input) in sig.inputs.iter().enumerate() {
        let param = format!("arg{i}");
        match input {
            Abi::Unit => {
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!("  {var} = spore_value_unit();"));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_RUNTIME; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Bool => {
                params.push(format!("bool {param}"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!("  {var} = spore_value_bool({param});"));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_RUNTIME; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Int => {
                params.push(format!("int64_t {param}"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!("  {var} = spore_value_i64({param});"));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_RUNTIME; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Float => {
                params.push(format!("double {param}"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!("  {var} = spore_value_f64({param});"));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_RUNTIME; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Str => {
                params.push(format!("const char *{param}"));
                params.push(format!("size_t {param}_len"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!(
                    "  {var} = spore_value_str({param}, {param}_len, out_err);"
                ));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Bytes => {
                params.push(format!("const uint8_t *{param}"));
                params.push(format!("size_t {param}_len"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!(
                    "  {var} = spore_value_bytes({param}, {param}_len, out_err);"
                ));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Handle => {
                params.push(format!("const SporeHandle *{param}"));
                let var = format!("_val_{i}");
                owned_vals.push(var.clone());
                init_stmts.push(format!("  {var} = spore_value_handle({param}, out_err);"));
                init_stmts.push(format!(
                    "  if (!{var}) {{ _status = SPORE_ERR_INVALID_ARG; goto cleanup; }}"
                ));
                arg_exprs.push(var);
            }
            Abi::Strings | Abi::Option(_) | Abi::HandleResult(_) => {
                params.push(format!("const SporeValue *{param}"));
                borrowed_checks.push(param.clone());
                arg_exprs.push(param);
            }
        }
    }
    params.push("SporeProgress *out_progress".into());
    params.push("SporeError **out_err".into());

    let _ = writeln!(out);
    let _ = writeln!(out, "/* {name}: {} */", format_sig_doc(sig));
    let _ = writeln!(out, "static inline SporeStatus {prefix}_start_{name}(");
    for (idx, param) in params.iter().enumerate() {
        let suffix = if idx + 1 == params.len() { ") {" } else { "," };
        let _ = writeln!(out, "    {param}{suffix}");
    }
    let _ = writeln!(out, "  if (out_err) *out_err = NULL;");
    let _ = writeln!(
        out,
        "  if (!instance || !out_progress) return SPORE_ERR_INVALID_ARG;"
    );
    for param in &borrowed_checks {
        let _ = writeln!(out, "  if (!{param}) return SPORE_ERR_INVALID_ARG;");
    }
    if arg_exprs.is_empty() {
        let _ = writeln!(
            out,
            "  return spore_instance_start(instance, \"{name}\", NULL, 0, out_progress, out_err);"
        );
        let _ = writeln!(out, "}}");
        return;
    }
    let _ = writeln!(out, "  SporeStatus _status = SPORE_OK;");
    for var in &owned_vals {
        let _ = writeln!(out, "  SporeValue *{var} = NULL;");
    }
    for stmt in &init_stmts {
        let _ = writeln!(out, "{stmt}");
    }
    let _ = writeln!(out, "  {{");
    let _ = writeln!(
        out,
        "    const SporeValue *_args[] = {{ {} }};",
        arg_exprs.join(", ")
    );
    let _ = writeln!(
        out,
        "    _status = spore_instance_start(instance, \"{name}\", _args, {}, out_progress, out_err);",
        arg_exprs.len()
    );
    let _ = writeln!(out, "  }}");
    if !owned_vals.is_empty() {
        let _ = writeln!(out, "cleanup:");
        for var in owned_vals.iter().rev() {
            let _ = writeln!(out, "  spore_value_free({var});");
        }
    }
    let _ = writeln!(out, "  return _status;");
    let _ = writeln!(out, "}}");
}

fn has_dynamic_cabi_lib(dir: &Path) -> bool {
    dir.join("libspore_cabi.dylib").is_file() || dir.join("libspore_cabi.so").is_file()
}

fn has_any_cabi_lib(dir: &Path) -> bool {
    dir.join("libspore_cabi.a").is_file()
        || has_dynamic_cabi_lib(dir)
        || dir.join("spore_cabi.lib").is_file()
        || dir.join("spore_cabi.dll").is_file()
}

pub(crate) fn discover_sdk_lib_dir() -> (Option<PathBuf>, bool) {
    if let Some(dir) = std::env::var_os("SPORE_CABI_LIB_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            let resolved = path.canonicalize().unwrap_or(path);
            let dynamic = has_dynamic_cabi_lib(&resolved);
            return (Some(resolved), dynamic);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe
            .parent()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()))
    {
        let mut candidates = Vec::new();
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("sdk").join("lib"));
        }
        candidates.push(exe_dir.clone());
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.to_path_buf());
        }
        for candidate in candidates {
            if candidate.is_dir() && has_any_cabi_lib(&candidate) {
                let resolved = candidate.canonicalize().unwrap_or(candidate);
                let dynamic = has_dynamic_cabi_lib(&resolved);
                return (Some(resolved), dynamic);
            }
        }
    }
    (None, false)
}

fn fallback_sdk_lib_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .and_then(Path::parent)
            .map(|p| p.join("sdk").join("lib"))
    })
}

fn escape_pc_path(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('$', "$$")
        .replace(' ', "\\ ")
}

pub fn format_pkg_config(
    out_dir_abs: &Path,
    lib_dir: Option<&Path>,
    has_dynamic_lib: bool,
    origin: &Origin,
) -> String {
    let includedir = escape_pc_path(out_dir_abs);
    let libdir_value = match lib_dir {
        Some(dir) => escape_pc_path(dir),
        None => fallback_sdk_lib_dir()
            .map(|dir| escape_pc_path(&dir))
            .unwrap_or_else(|| "${includedir}".into()),
    };
    let libs = if has_dynamic_lib {
        "-L${libdir} -Wl,-rpath,${libdir} -lspore_cabi"
    } else {
        "-L${libdir} -lspore_cabi"
    };
    #[cfg(target_os = "macos")]
    let private_libs = "-liconv -lSystem -lc -lm";
    #[cfg(target_os = "linux")]
    let private_libs = "-lpthread -ldl -lm";
    #[cfg(target_os = "windows")]
    let private_libs = "-lws2_32 -luserenv -lbcrypt -lntdll";
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let private_libs = "-lm";
    format!(
        "# Generated by Spore C ABI builder. Do not edit manually.\n\
         includedir={includedir}\n\
         libdir={libdir_value}\n\
         \n\
         Name: spore-cabi\n\
         Description: Spore C ABI host SDK ({C_ABI_VERSION}) for {} ({})\n\
         Version: {C_ABI_VERSION}\n\
         Cflags: -I${{includedir}}\n\
         Libs: {libs}\n\
         Libs.private: {private_libs}\n",
        origin.package, origin.target
    )
}

fn format_manifest_json(
    checked: &Checked,
    spec: &CAbiBuild,
    out_dir_abs: &Path,
    lib_dir: Option<&Path>,
) -> Result<String, String> {
    let origin = checked.origin();
    let kind = if checked.is_platform_only() {
        "platform"
    } else {
        "application"
    };
    let value = serde_json::json!({
        "schema_version": 1,
        "c_abi_version": C_ABI_VERSION,
        "spore_version": env!("CARGO_PKG_VERSION"),
        "kind": kind,
        "package": checked.name(),
        "platform": {
            "package": origin.package,
            "version": origin.version,
            "module": origin.module,
            "target": origin.target,
        },
        "prefix": spec.prefix,
        "files": {
            "header": spec.header,
            "sdk_header": spec.sdk_header.then_some("spore.h"),
            "pkg_config": spec.pkg_config.then_some("spore-cabi.pc"),
            "manifest": "cabi-manifest.json",
        },
        "include_dir": out_dir_abs.display().to_string(),
        "library_dir": lib_dir.map(|p| p.display().to_string()),
        "operations": checked.operations(),
        "exports": checked.exports(),
    });
    let mut json = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    json.push('\n');
    Ok(json)
}

fn prepare_project_out_dir(project_root: &Path, rel_out_dir: &Path) -> Result<PathBuf, String> {
    let canonical_root = project_root.canonicalize().map_err(|e| {
        format!(
            "cannot resolve project root '{}': {e}",
            project_root.display()
        )
    })?;
    validate_relative_out_dir(rel_out_dir)?;
    let mut cursor = canonical_root.clone();
    for component in rel_out_dir.components() {
        let Component::Normal(seg) = component else {
            unreachable!("validated relative C ABI out-dir");
        };
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if !meta.is_dir() {
                    return Err(format!(
                        "refusing to write C ABI artifacts through non-directory '{}'",
                        cursor.display()
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cursor).map_err(|err| {
                    format!("cannot create directory '{}': {err}", cursor.display())
                })?;
            }
            Err(e) => {
                return Err(format!("cannot inspect '{}': {e}", cursor.display()));
            }
        }
    }
    let out_dir = cursor.canonicalize().map_err(|e| {
        format!(
            "cannot resolve output directory '{}': {e}",
            cursor.display()
        )
    })?;
    if !out_dir.starts_with(&canonical_root) {
        return Err(format!(
            "C ABI output directory '{}' escapes project root '{}'",
            out_dir.display(),
            canonical_root.display()
        ));
    }
    Ok(out_dir)
}

fn prepare_override_out_dir(dir: &Path) -> Result<PathBuf, String> {
    if dir.as_os_str().is_empty() {
        return Err("C ABI output directory cannot be empty".into());
    }
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(format!(
                    "refusing to overwrite non-directory '{}'",
                    dir.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir)
                .map_err(|err| format!("cannot create directory '{}': {err}", dir.display()))?;
        }
        Err(e) => {
            return Err(format!("cannot inspect '{}': {e}", dir.display()));
        }
    }
    dir.canonicalize()
        .map_err(|e| format!("cannot resolve output directory '{}': {e}", dir.display()))
}

fn write_atomic(dir: &Path, name: &str, content: &str) -> Result<PathBuf, String> {
    let dest = dir.join(name);
    match fs::symlink_metadata(&dest) {
        Ok(meta) => {
            if !meta.is_file() {
                return Err(format!(
                    "refusing to overwrite non-file '{}'",
                    dest.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot inspect '{}': {e}", dest.display())),
    }
    let mut tmp = NamedTempFile::new_in(dir)
        .map_err(|e| format!("cannot stage '{}': {e}", dest.display()))?;
    tmp.write_all(content.as_bytes())
        .and_then(|()| tmp.flush())
        .map_err(|e| format!("cannot write '{}': {e}", dest.display()))?;
    tmp.persist(&dest)
        .map_err(|e| format!("cannot write '{}': {}", dest.display(), e.error))?;
    Ok(dest)
}

pub fn write_artifacts(
    checked: &Checked,
    spec: &CAbiBuild,
    override_out_dir: Option<&Path>,
) -> Result<CAbiArtifacts, String> {
    validate_header_name(&spec.header)?;
    let out_dir = match override_out_dir {
        Some(dir) => prepare_override_out_dir(dir)?,
        None => prepare_project_out_dir(&spec.project_root, &spec.out_dir)?,
    };
    let (lib_dir, has_dynamic_lib) = discover_sdk_lib_dir();

    let mut files = Vec::new();
    if spec.sdk_header {
        files.push(write_atomic(&out_dir, "spore.h", SPORE_H)?);
    }
    let header_src = emit_c_header(
        checked.origin(),
        checked.operations(),
        checked.exports(),
        &spec.prefix,
    )?;
    files.push(write_atomic(&out_dir, &spec.header, &header_src)?);
    if spec.pkg_config {
        let pc = format_pkg_config(
            &out_dir,
            lib_dir.as_deref(),
            has_dynamic_lib,
            checked.origin(),
        );
        files.push(write_atomic(&out_dir, "spore-cabi.pc", &pc)?);
    }
    let manifest_json = format_manifest_json(checked, spec, &out_dir, lib_dir.as_deref())?;
    files.push(write_atomic(
        &out_dir,
        "cabi-manifest.json",
        &manifest_json,
    )?);

    Ok(CAbiArtifacts { out_dir, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_spore_h_matches_cabi_version_constants() {
        assert!(SPORE_H.contains(&format!(
            "#define SPORE_CABI_VERSION_MAJOR {C_ABI_VERSION_MAJOR}u"
        )));
        assert!(SPORE_H.contains(&format!(
            "#define SPORE_CABI_VERSION_MINOR {C_ABI_VERSION_MINOR}u"
        )));
    }

    #[test]
    fn validates_c_identifiers_headers_and_relative_out_dirs() {
        for valid in ["memory", "_priv", "game_engine_2"] {
            assert!(is_c_ident(valid), "{valid}");
        }
        for invalid in [
            "",
            "0abc",
            "my-pkg",
            "a.b",
            "with space",
            "return",
            "class",
            "nullptr",
            "_Bool",
        ] {
            assert!(!is_c_ident(invalid), "{invalid}");
        }

        assert_eq!(default_prefix_for("my-platform").unwrap(), "my_platform");
        let err = default_prefix_for("9bad-name").unwrap_err();
        assert!(err.contains("[platform.c-abi]"), "{err}");

        validate_header_name("memory_host.h").unwrap();
        validate_header_name("api-v1.hpp").unwrap();
        for bad in [
            "",
            ".hidden.h",
            "-leading-dash.h",
            "dir/host.h",
            "dir\\host.h",
            "bad$name.h",
            "spore.h",
            "spore-cabi.pc",
            "cabi-manifest.json",
        ] {
            assert!(validate_header_name(bad).is_err(), "{bad}");
        }

        validate_relative_out_dir(Path::new("target/cabi")).unwrap();
        validate_relative_out_dir(Path::new("out")).unwrap();
        for bad in ["", ".", "..", "./target", "target/../out", "/tmp/cabi"] {
            assert!(validate_relative_out_dir(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn emit_c_header_includes_abi_guard_and_rejects_bad_symbols() {
        let origin = Origin {
            root: PathBuf::from("/tmp/platform"),
            package: "svc".into(),
            version: "0.1.0".into(),
            module: "native".into(),
            target: "svc-v1".into(),
        };
        assert!(emit_c_header(&origin, &BTreeMap::new(), &BTreeMap::new(), "bad-name").is_err());

        let mut bad_ops = BTreeMap::new();
        bad_ops.insert("not-c-ident".into(), Signature::runtime([], Abi::Unit));
        assert!(emit_c_header(&origin, &bad_ops, &BTreeMap::new(), "svc").is_err());

        let mut kw_ops = BTreeMap::new();
        kw_ops.insert("class".into(), Signature::runtime([], Abi::Unit));
        assert!(emit_c_header(&origin, &kw_ops, &BTreeMap::new(), "svc").is_err());

        let mut colliding_ops = BTreeMap::new();
        colliding_ops.insert("send".into(), Signature::runtime([], Abi::Unit));
        colliding_ops.insert("send_ctx".into(), Signature::runtime([], Abi::Unit));
        assert!(emit_c_header(&origin, &colliding_ops, &BTreeMap::new(), "svc").is_err());

        let mut colliding_drop = BTreeMap::new();
        colliding_drop.insert("send".into(), Signature::runtime([], Abi::Unit));
        colliding_drop.insert("send_drop".into(), Signature::runtime([], Abi::Unit));
        assert!(emit_c_header(&origin, &colliding_drop, &BTreeMap::new(), "svc").is_err());

        let empty_header =
            emit_c_header(&origin, &BTreeMap::new(), &BTreeMap::new(), "svc").unwrap();
        assert!(empty_header.contains("SPORE_CABI_VERSION_MAJOR != 0u"));
        assert!(empty_header.contains("SPORE_CABI_VERSION_MINOR != 1u"));
        assert!(empty_header.contains("int _unused;"));
        assert!(empty_header.contains("(void)ops;"));

        let mut ops = BTreeMap::new();
        ops.insert(
            "send".into(),
            Signature::runtime(
                [
                    Abi::Handle,
                    Abi::Bool,
                    Abi::Int,
                    Abi::Float,
                    Abi::Str,
                    Abi::Strings,
                    Abi::Bytes,
                    Abi::Option(Box::new(Abi::Str)),
                ],
                Abi::HandleResult(Box::new(Abi::Unit)),
            ),
        );
        let mut exports = BTreeMap::new();
        exports.insert(
            "tick".into(),
            Signature::runtime(
                [
                    Abi::Unit,
                    Abi::Bool,
                    Abi::Int,
                    Abi::Float,
                    Abi::Str,
                    Abi::Bytes,
                    Abi::Handle,
                    Abi::Strings,
                    Abi::Option(Box::new(Abi::Int)),
                ],
                Abi::Int,
            ),
        );
        let header = emit_c_header(&origin, &ops, &exports, "svc_ext").unwrap();
        assert!(header.contains("typedef struct SvcExtHostOps"));
        assert!(header.contains("svc_ext_register_bindings"));
        assert!(header.contains("svc_ext_expected_origin"));
        assert!(header.contains("svc_ext_start_tick"));
        assert!(header.contains("HandleResult[Unit]"));
        assert!(header.contains("Option[Str]"));
        assert!(header.contains("SPORE_ABI_FLOAT"));
        assert!(header.contains("spore_abi_option("));
        assert!(header.contains("SPORE_ABI_STRINGS"));
    }

    #[test]
    fn format_pkg_config_escapes_paths_and_toggles_rpath() {
        let origin = Origin {
            root: PathBuf::from("/tmp/p"),
            package: "mem".into(),
            version: "0.1.0".into(),
            module: "native".into(),
            target: "mem-v1".into(),
        };
        let out = Path::new("/opt/my dir/with$dollar/cabi");
        let lib = Path::new("/opt/lib dir/$sdk");
        let dynamic_pc = format_pkg_config(out, Some(lib), true, &origin);
        assert!(dynamic_pc.contains("includedir=/opt/my\\ dir/with$$dollar/cabi\n"));
        assert!(dynamic_pc.contains("libdir=/opt/lib\\ dir/$$sdk\n"));
        assert!(dynamic_pc.contains("Libs: -L${libdir} -Wl,-rpath,${libdir} -lspore_cabi\n"));
        assert!(dynamic_pc.contains("Libs.private: "));

        let static_pc = format_pkg_config(out, Some(lib), false, &origin);
        assert!(static_pc.contains("Libs: -L${libdir} -lspore_cabi\n"));
        assert!(!static_pc.contains("-Wl,-rpath"));

        let fallback_pc = format_pkg_config(out, None, false, &origin);
        assert!(fallback_pc.contains("libdir="));
        assert!(fallback_pc.contains("Name: spore-cabi"));
    }
}
