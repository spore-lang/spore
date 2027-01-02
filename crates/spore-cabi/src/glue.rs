use crate::{
    FfiResult, SporeChecked, SporeError, SporeStatus, cstring_no_nul, ffi_status, invalid_arg,
    require_cstr, require_mut, require_ref,
};
use sporec_driver::platform::{Abi, Checked, Signature};
use std::{
    ffi::{CString, c_char},
    fmt::Write as _,
};

fn is_c_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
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
        Abi::Str => "Str".into(),
        Abi::Strings => "List[Str]".into(),
        Abi::Bytes => "List[Byte]".into(),
        Abi::Handle => "HostHandle".into(),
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
        Abi::Str => "SPORE_ABI_STR",
        Abi::Strings => "SPORE_ABI_STRINGS",
        Abi::Bytes => "SPORE_ABI_BYTES",
        Abi::Handle => "SPORE_ABI_HANDLE",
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

pub fn emit_c_header(checked: &Checked, prefix: &str) -> FfiResult<String> {
    if !is_c_ident(prefix) {
        return Err(invalid_arg(format!(
            "invalid C header prefix '{prefix}', expected [A-Za-z_][A-Za-z0-9_]*"
        )));
    }
    for name in checked.operations().keys().chain(checked.exports().keys()) {
        if !is_c_ident(name) {
            return Err(invalid_arg(format!(
                "platform symbol '{name}' is not a valid C identifier"
            )));
        }
    }

    let upper = prefix.to_ascii_uppercase();
    let guard = format!("SPORE_GENERATED_{upper}_H");
    let struct_name = format!("{}HostOps", to_pascal_case(prefix));
    let origin = checked.origin();

    let mut out = String::new();
    let _ = writeln!(out, "#ifndef {guard}");
    let _ = writeln!(out, "#define {guard}");
    let _ = writeln!(out);
    let _ = writeln!(out, "#include \"spore.h\"");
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
    if checked.operations().is_empty() {
        let _ = writeln!(out, "  int _unused;");
    } else {
        for (name, sig) in checked.operations() {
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
    if checked.operations().is_empty() {
        let _ = writeln!(out, "  (void)ops;");
    }
    let _ = writeln!(out, "  SporeStatus _status = SPORE_OK;");

    let mut temps = Vec::new();
    let mut counter = 0usize;
    let mut body = String::new();

    for (index, (name, sig)) in checked.operations().iter().enumerate() {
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

    for (index, (name, sig)) in checked.exports().iter().enumerate() {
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
    let _ = writeln!(out, "#endif");
    Ok(out)
}

/// # Safety
/// `checked`, `prefix`, and `out_header` must be valid pointers; `out_len` may
/// be NULL. Free `*out_header` with `spore_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_emit_c_header(
    checked: *const SporeChecked,
    prefix: *const c_char,
    out_header: *mut *mut c_char,
    out_len: *mut usize,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let checked = require_ref(checked, "checked")?;
            let prefix = require_cstr(prefix, "prefix")?;
            let out = require_mut(out_header, "out_header")?;
            *out = std::ptr::null_mut();
            if !out_len.is_null() {
                *out_len = 0;
            }
            let header = emit_c_header(&checked.inner, prefix)?;
            let cstr = cstring_no_nul(&header, "generated C header")?;
            let bytes_len = cstr.as_bytes().len();
            *out = cstr.into_raw();
            if !out_len.is_null() {
                *out_len = bytes_len;
            }
            Ok(())
        })
    }
}

/// # Safety
/// `str` must be NULL or a `char *` returned by `spore_checked_emit_c_header`
/// and not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_string_free(str: *mut c_char) {
    if !str.is_null() {
        // SAFETY: `str` was allocated via `CString::into_raw`.
        unsafe { drop(CString::from_raw(str)) };
    }
}
