use crate::{
    FfiResult, SporeChecked, SporeError, SporeStatus, cstring_no_nul, ffi_status, invalid_arg,
    opt_out, require_cstr, require_out, require_ref,
};
use sporec_driver::platform::{Checked, cabi};
use std::{
    ffi::{CString, c_char},
    ptr,
};

pub fn emit_c_header(checked: &Checked, prefix: &str) -> FfiResult<String> {
    cabi::emit_c_header(
        checked.origin(),
        checked.operations(),
        checked.exports(),
        prefix,
    )
    .map_err(invalid_arg)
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
            let out = require_out(out_header, "out_header")?;
            out.write(ptr::null_mut());
            let mut out_len = opt_out(out_len);
            if let Some(slot) = out_len.as_deref_mut() {
                slot.write(0);
            }
            let header = emit_c_header(&checked.inner, prefix)?;
            let cstr = cstring_no_nul(&header, "generated C header")?;
            let bytes_len = cstr.as_bytes().len();
            out.write(cstr.into_raw());
            if let Some(slot) = out_len {
                slot.write(bytes_len);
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
