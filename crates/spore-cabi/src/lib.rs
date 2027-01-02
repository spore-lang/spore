//! C ABI host SDK for embedding checked Spore platform applications.

pub mod glue;
pub mod host;
pub mod resources;
pub mod value;

pub use glue::{spore_checked_emit_c_header, spore_string_free};
pub use host::{
    SporeBindings, SporeChecked, SporeInstance, SporeInstanceState, SporeOperationFn,
    SporeOperationOutFn, SporeOps, SporeOrigin, SporePollKind, SporePollResult, SporeProgram,
    SporeProgress, SporeProgressKind, SporeWake, spore_bindings_add_export,
    spore_bindings_add_operation, spore_bindings_add_operation_out, spore_bindings_free,
    spore_bindings_new, spore_checked_free, spore_checked_link, spore_checked_load,
    spore_checked_name, spore_checked_origin, spore_instance_call_sync, spore_instance_close,
    spore_instance_env, spore_instance_free, spore_instance_pending_wake, spore_instance_resume,
    spore_instance_start, spore_instance_state, spore_program_free, spore_program_instantiate,
    spore_progress_free, spore_wake_clone, spore_wake_eq, spore_wake_free, spore_wake_id,
};
pub use resources::{
    SporeClosing, SporeLease, SporeResourceDropFn, SporeResourceTable, spore_closing_free,
    spore_lease_data, spore_lease_free, spore_resources_acquire, spore_resources_begin_close,
    spore_resources_finish_close, spore_resources_free, spore_resources_insert,
    spore_resources_len, spore_resources_new, spore_resources_try_close,
};
pub use value::{
    SporeAbiKind, SporeAbiType, SporeHandle, SporeValue, spore_abi_free, spore_abi_handle_result,
    spore_abi_handle_result_ok, spore_abi_kind, spore_abi_option, spore_abi_option_some,
    spore_abi_primitive, spore_handle_clone, spore_handle_eq, spore_handle_free,
    spore_value_as_bool, spore_value_as_bytes, spore_value_as_f64, spore_value_as_f64_bits,
    spore_value_as_handle, spore_value_as_i64, spore_value_as_int_decimal, spore_value_as_str,
    spore_value_as_u64, spore_value_bool, spore_value_bytes, spore_value_clone, spore_value_f64,
    spore_value_f64_bits, spore_value_free, spore_value_handle, spore_value_handle_ok,
    spore_value_handle_result_is_ok, spore_value_handle_result_ok, spore_value_i64,
    spore_value_int_decimal, spore_value_kind, spore_value_none, spore_value_option_is_some,
    spore_value_option_some, spore_value_some, spore_value_stale_handle, spore_value_str,
    spore_value_strings, spore_value_strings_get, spore_value_strings_len, spore_value_u64,
    spore_value_unit,
};

use std::{
    ffi::{CStr, CString, c_char},
    mem::MaybeUninit,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

pub const SPORE_CABI_VERSION_MAJOR: u32 = 0;
pub const SPORE_CABI_VERSION_MINOR: u32 = 1;
pub const SPORE_CABI_VERSION: u32 = (SPORE_CABI_VERSION_MAJOR << 16) | SPORE_CABI_VERSION_MINOR;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SporeStatus {
    Ok = 0,
    ErrInvalidArg = 1,
    ErrLoad = 2,
    ErrTypecheck = 3,
    ErrOriginMismatch = 4,
    ErrLink = 5,
    ErrRuntime = 6,
    ErrStaleHandle = 7,
    ErrPending = 8,
    ErrPanic = 9,
}

pub struct SporeError {
    message: CString,
}

impl SporeError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        let sanitized = message.into().replace('\0', "\u{FFFD}");
        // Replacing every NUL byte guarantees `CString::new` succeeds.
        let message = CString::new(sanitized).unwrap_or_else(|_| c"error".to_owned());
        Self { message }
    }
}

pub(crate) type FfiResult<T> = std::result::Result<T, (SporeStatus, String)>;

pub(crate) fn invalid_arg(message: impl Into<String>) -> (SporeStatus, String) {
    (SporeStatus::ErrInvalidArg, message.into())
}

pub(crate) unsafe fn clear_error(out_err: *mut *mut SporeError) {
    if !out_err.is_null() {
        // SAFETY: caller guarantees `out_err` is writable when non-NULL.
        unsafe { *out_err = ptr::null_mut() };
    }
}

pub(crate) unsafe fn write_error(out_err: *mut *mut SporeError, message: impl Into<String>) {
    if !out_err.is_null() {
        let boxed = Box::into_raw(Box::new(SporeError::new(message)));
        // SAFETY: caller guarantees `out_err` is writable when non-NULL.
        unsafe { *out_err = boxed };
    }
}

pub(crate) unsafe fn ffi_status(
    out_err: *mut *mut SporeError,
    f: impl FnOnce() -> FfiResult<()>,
) -> SporeStatus {
    // SAFETY: delegated to caller's `out_err` contract.
    unsafe { clear_error(out_err) };
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => SporeStatus::Ok,
        Ok(Err((status, msg))) => {
            // SAFETY: delegated to caller's `out_err` contract.
            unsafe { write_error(out_err, msg) };
            status
        }
        Err(_) => {
            // SAFETY: delegated to caller's `out_err` contract.
            unsafe { write_error(out_err, "panic across Spore C ABI boundary") };
            SporeStatus::ErrPanic
        }
    }
}

pub(crate) unsafe fn ffi_ptr<T>(
    out_err: *mut *mut SporeError,
    f: impl FnOnce() -> FfiResult<T>,
) -> *mut T {
    // SAFETY: delegated to caller's `out_err` contract.
    unsafe { clear_error(out_err) };
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => Box::into_raw(Box::new(value)),
        Ok(Err((_, msg))) => {
            // SAFETY: delegated to caller's `out_err` contract.
            unsafe { write_error(out_err, msg) };
            ptr::null_mut()
        }
        Err(_) => {
            // SAFETY: delegated to caller's `out_err` contract.
            unsafe { write_error(out_err, "panic across Spore C ABI boundary") };
            ptr::null_mut()
        }
    }
}

pub(crate) unsafe fn require_ref<'a, T>(ptr: *const T, name: &str) -> FfiResult<&'a T> {
    // SAFETY: caller guarantees pointer validity if non-NULL.
    unsafe { ptr.as_ref() }.ok_or_else(|| invalid_arg(format!("null {name}")))
}

pub(crate) unsafe fn require_mut<'a, T>(ptr: *mut T, name: &str) -> FfiResult<&'a mut T> {
    // SAFETY: caller guarantees exclusive pointer validity if non-NULL.
    unsafe { ptr.as_mut() }.ok_or_else(|| invalid_arg(format!("null {name}")))
}

/// # Safety
/// When `ptr` is non-NULL, caller guarantees it points to aligned, writable storage
/// for `T` valid for `'a` and unaliased for the lifetime of the returned reference.
pub(crate) unsafe fn opt_out<'a, T>(ptr: *mut T) -> Option<&'a mut MaybeUninit<T>> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: caller guarantees `ptr` is aligned, writable, and unaliased.
        Some(unsafe { &mut *ptr.cast::<MaybeUninit<T>>() })
    }
}

/// # Safety
/// When `ptr` is non-NULL, caller guarantees it points to aligned, writable storage
/// for `T` valid for `'a` and unaliased for the lifetime of the returned reference.
pub(crate) unsafe fn require_out<'a, T>(
    ptr: *mut T,
    name: &str,
) -> FfiResult<&'a mut MaybeUninit<T>> {
    // SAFETY: caller guarantees pointer contract when non-NULL.
    unsafe { opt_out(ptr) }.ok_or_else(|| invalid_arg(format!("null {name}")))
}

pub(crate) unsafe fn require_cstr<'a>(ptr: *const c_char, name: &str) -> FfiResult<&'a str> {
    if ptr.is_null() {
        return Err(invalid_arg(format!("null {name}")));
    }
    // SAFETY: caller guarantees NUL-terminated string when non-NULL.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str()
        .map_err(|_| invalid_arg(format!("invalid UTF-8 in {name}")))
}

pub(crate) unsafe fn utf8_from_ptr_len<'a>(
    ptr: *const c_char,
    len: usize,
    name: &str,
) -> FfiResult<&'a str> {
    let bytes = unsafe { bytes_from_ptr_len(ptr.cast(), len, name)? };
    std::str::from_utf8(bytes).map_err(|_| invalid_arg(format!("invalid UTF-8 in {name}")))
}

pub(crate) unsafe fn bytes_from_ptr_len<'a>(
    ptr: *const u8,
    len: usize,
    name: &str,
) -> FfiResult<&'a [u8]> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(invalid_arg(format!(
            "null {name} with nonzero length {len}"
        )));
    }
    // SAFETY: caller guarantees `ptr` is readable for `len` bytes.
    Ok(unsafe { slice::from_raw_parts(ptr, len) })
}

pub(crate) fn cstring_no_nul(text: &str, name: &str) -> FfiResult<CString> {
    CString::new(text).map_err(|_| invalid_arg(format!("{name} contains an interior NUL byte")))
}

pub(crate) unsafe fn write_cstr_bytes_view(
    bytes_with_nul: &[u8],
    out_ptr: *mut *const c_char,
    out_len: *mut usize,
) -> FfiResult<()> {
    // SAFETY: caller guarantees `out_ptr` (and optional `out_len`) are writable.
    unsafe {
        let out_ptr = require_out(out_ptr, "out string pointer")?;
        out_ptr.write(bytes_with_nul.as_ptr().cast());
        if let Some(out_len) = opt_out(out_len) {
            out_len.write(bytes_with_nul.len().saturating_sub(1));
        }
    }
    Ok(())
}

pub(crate) unsafe fn drop_raw<T>(ptr: *mut T) {
    if !ptr.is_null() {
        // SAFETY: `ptr` was allocated with `Box::into_raw` and has not yet been freed.
        unsafe { drop(Box::from_raw(ptr)) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_cabi_version() -> u32 {
    SPORE_CABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_status_name(status: i32) -> *const c_char {
    match status {
        0 => c"SPORE_OK".as_ptr(),
        1 => c"SPORE_ERR_INVALID_ARG".as_ptr(),
        2 => c"SPORE_ERR_LOAD".as_ptr(),
        3 => c"SPORE_ERR_TYPECHECK".as_ptr(),
        4 => c"SPORE_ERR_ORIGIN_MISMATCH".as_ptr(),
        5 => c"SPORE_ERR_LINK".as_ptr(),
        6 => c"SPORE_ERR_RUNTIME".as_ptr(),
        7 => c"SPORE_ERR_STALE_HANDLE".as_ptr(),
        8 => c"SPORE_ERR_PENDING".as_ptr(),
        9 => c"SPORE_ERR_PANIC".as_ptr(),
        _ => c"SPORE_STATUS_UNKNOWN".as_ptr(),
    }
}

/// # Safety
/// `err` may be NULL or a valid `SporeError *`; `out_len` may be NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_error_message(
    err: *const SporeError,
    out_len: *mut usize,
) -> *const c_char {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(err) = (unsafe { err.as_ref() }) else {
        if !out_len.is_null() {
            // SAFETY: caller guarantees `out_len` is writable when non-NULL.
            unsafe { *out_len = 0 };
        }
        return ptr::null();
    };
    if !out_len.is_null() {
        // SAFETY: caller guarantees `out_len` is writable when non-NULL.
        unsafe { *out_len = err.message.as_bytes().len() };
    }
    err.message.as_ptr()
}

/// # Safety
/// `err` must be NULL or an owned `SporeError *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_error_free(err: *mut SporeError) {
    // SAFETY: caller yields ownership of `err`.
    unsafe { drop_raw(err) };
}
