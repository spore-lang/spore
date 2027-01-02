use crate::{
    FfiResult, SporeError, SporeStatus, bytes_from_ptr_len, cstring_no_nul, drop_raw, ffi_ptr,
    ffi_status, invalid_arg, require_cstr, require_mut, require_ref, utf8_from_ptr_len,
    write_cstr_view,
};
use sporec_driver::platform::{Abi, BigInt, DataValue, Handle};
use std::{
    ffi::{CString, c_char, c_int},
    ptr, slice,
    sync::OnceLock,
};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SporeAbiKind {
    Invalid = -1,
    Unit = 0,
    Bool = 1,
    Int = 2,
    Str = 3,
    Strings = 4,
    Bytes = 5,
    Handle = 6,
    HandleResult = 7,
}

pub struct SporeAbiType {
    pub(crate) inner: Abi,
    ok_cache: OnceLock<Box<SporeAbiType>>,
}

impl SporeAbiType {
    fn new(inner: Abi) -> Self {
        Self {
            inner,
            ok_cache: OnceLock::new(),
        }
    }

    pub(crate) fn kind(&self) -> SporeAbiKind {
        match &self.inner {
            Abi::Unit => SporeAbiKind::Unit,
            Abi::Bool => SporeAbiKind::Bool,
            Abi::Int => SporeAbiKind::Int,
            Abi::Str => SporeAbiKind::Str,
            Abi::Strings => SporeAbiKind::Strings,
            Abi::Bytes => SporeAbiKind::Bytes,
            Abi::Handle => SporeAbiKind::Handle,
            Abi::HandleResult(_) => SporeAbiKind::HandleResult,
        }
    }
}

pub struct SporeHandle(pub(crate) Handle);

pub struct SporeValue {
    pub(crate) inner: DataValue,
    text_cache: OnceLock<CString>,
    strings_cache: OnceLock<Vec<CString>>,
    ok_cache: OnceLock<Box<SporeValue>>,
}

impl SporeValue {
    pub(crate) fn new(inner: DataValue) -> Self {
        Self {
            inner,
            text_cache: OnceLock::new(),
            strings_cache: OnceLock::new(),
            ok_cache: OnceLock::new(),
        }
    }

    pub(crate) fn kind(&self) -> SporeAbiKind {
        match &self.inner {
            DataValue::Unit => SporeAbiKind::Unit,
            DataValue::Bool(_) => SporeAbiKind::Bool,
            DataValue::Int(_) => SporeAbiKind::Int,
            DataValue::Str(_) => SporeAbiKind::Str,
            DataValue::Strings(_) => SporeAbiKind::Strings,
            DataValue::Bytes(_) => SporeAbiKind::Bytes,
            DataValue::Handle(_) => SporeAbiKind::Handle,
            DataValue::HandleOk(_) | DataValue::StaleHandle(_) => SporeAbiKind::HandleResult,
        }
    }

    fn text_cached<'a>(&'a self, text: &str, name: &str) -> FfiResult<&'a CString> {
        if let Some(cached) = self.text_cache.get() {
            return Ok(cached);
        }
        let owned = cstring_no_nul(text, name)?;
        Ok(self.text_cache.get_or_init(|| owned))
    }

    fn strings_cached<'a>(&'a self, items: &[String]) -> FfiResult<&'a [CString]> {
        if let Some(cached) = self.strings_cache.get() {
            return Ok(cached.as_slice());
        }
        let owned = items
            .iter()
            .map(|s| cstring_no_nul(s, "Strings item"))
            .collect::<FfiResult<Vec<_>>>()?;
        Ok(self.strings_cache.get_or_init(|| owned).as_slice())
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_abi_primitive(kind: c_int) -> *mut SporeAbiType {
    let abi = match kind {
        0 => Abi::Unit,
        1 => Abi::Bool,
        2 => Abi::Int,
        3 => Abi::Str,
        4 => Abi::Strings,
        5 => Abi::Bytes,
        6 => Abi::Handle,
        _ => return ptr::null_mut(),
    };
    Box::into_raw(Box::new(SporeAbiType::new(abi)))
}

/// # Safety
/// `ok_type` must be a valid `const SporeAbiType *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_abi_handle_result(
    ok_type: *const SporeAbiType,
) -> *mut SporeAbiType {
    // SAFETY: caller guarantees `ok_type` is valid if non-NULL.
    let Some(ok) = (unsafe { ok_type.as_ref() }) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(SporeAbiType::new(Abi::HandleResult(Box::new(
        ok.inner.clone(),
    )))))
}

/// # Safety
/// `ty` must be NULL or a valid `const SporeAbiType *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_abi_kind(ty: *const SporeAbiType) -> SporeAbiKind {
    // SAFETY: caller guarantees `ty` is valid if non-NULL.
    match unsafe { ty.as_ref() } {
        Some(ty) => ty.kind(),
        None => SporeAbiKind::Invalid,
    }
}

/// # Safety
/// `ty` must be NULL or a valid `const SporeAbiType *`. The returned pointer is
/// borrowed from `ty`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_abi_handle_result_ok(
    ty: *const SporeAbiType,
) -> *const SporeAbiType {
    // SAFETY: caller guarantees `ty` is valid if non-NULL.
    let Some(ty) = (unsafe { ty.as_ref() }) else {
        return ptr::null();
    };
    let Abi::HandleResult(inner) = &ty.inner else {
        return ptr::null();
    };
    let cached = ty
        .ok_cache
        .get_or_init(|| Box::new(SporeAbiType::new((**inner).clone())));
    cached.as_ref()
}

/// # Safety
/// `ty` must be NULL or an owned `SporeAbiType *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_abi_free(ty: *mut SporeAbiType) {
    // SAFETY: caller yields ownership of `ty`.
    unsafe { drop_raw(ty) };
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_unit() -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Unit)))
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_bool(value: bool) -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Bool(value))))
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_i64(value: i64) -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Int(value.into()))))
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_u64(value: u64) -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Int(value.into()))))
}

/// # Safety
/// `digits` must be readable for `len` bytes when `len > 0`; `out_err` may be
/// NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_int_decimal(
    digits: *const c_char,
    len: usize,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let text = utf8_from_ptr_len(digits, len, "digits")?;
            let parsed = text
                .parse::<BigInt>()
                .map_err(|e| invalid_arg(format!("invalid decimal integer: {e}")))?;
            Ok(SporeValue::new(DataValue::Int(parsed)))
        })
    }
}

/// # Safety
/// `utf8` must be readable for `len` bytes when `len > 0`; `out_err` may be
/// NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_str(
    utf8: *const c_char,
    len: usize,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let text = utf8_from_ptr_len(utf8, len, "str")?;
            Ok(SporeValue::new(DataValue::Str(text.to_owned())))
        })
    }
}

/// # Safety
/// When `count > 0`, `items` must point to `count` strings; if `lengths` is
/// non-NULL it must point to `count` byte lengths, otherwise each string must
/// be NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_strings(
    items: *const *const c_char,
    lengths: *const usize,
    count: usize,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            if count == 0 {
                return Ok(SporeValue::new(DataValue::Strings(Vec::new())));
            }
            if items.is_null() {
                return Err(invalid_arg("null items array with nonzero count"));
            }
            let ptrs = slice::from_raw_parts(items, count);
            let lens = (!lengths.is_null()).then(|| slice::from_raw_parts(lengths, count));
            let mut out = Vec::with_capacity(count);
            for (idx, &ptr) in ptrs.iter().enumerate() {
                let s = match lens {
                    Some(lens) => utf8_from_ptr_len(ptr, lens[idx], "strings item")?,
                    None => require_cstr(ptr, "strings item")?,
                };
                out.push(s.to_owned());
            }
            Ok(SporeValue::new(DataValue::Strings(out)))
        })
    }
}

/// # Safety
/// `bytes` must be readable for `len` bytes when `len > 0`; `out_err` may be
/// NULL or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_bytes(
    bytes: *const u8,
    len: usize,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let slice = bytes_from_ptr_len(bytes, len, "bytes")?;
            Ok(SporeValue::new(DataValue::Bytes(slice.to_vec())))
        })
    }
}

/// # Safety
/// `handle` must be a valid `const SporeHandle *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_handle(
    handle: *const SporeHandle,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let handle = require_ref(handle, "handle")?;
            Ok(SporeValue::new(DataValue::Handle(handle.0.clone())))
        })
    }
}

/// # Safety
/// `ok_value` must be a valid `const SporeValue *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_handle_ok(
    ok_value: *const SporeValue,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let inner = require_ref(ok_value, "ok_value")?;
            Ok(SporeValue::new(DataValue::HandleOk(Box::new(
                inner.inner.clone(),
            ))))
        })
    }
}

/// # Safety
/// `ok_type` must be a valid `const SporeAbiType *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_stale_handle(
    ok_type: *const SporeAbiType,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let ty = require_ref(ok_type, "ok_type")?;
            Ok(SporeValue::new(DataValue::StaleHandle(ty.inner.clone())))
        })
    }
}

/// # Safety
/// `value` must be NULL or a valid `const SporeValue *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_clone(value: *const SporeValue) -> *mut SporeValue {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(value) = (unsafe { value.as_ref() }) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(SporeValue::new(value.inner.clone())))
}

/// # Safety
/// `value` must be NULL or an owned `SporeValue *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_free(value: *mut SporeValue) {
    // SAFETY: caller yields ownership of `value`.
    unsafe { drop_raw(value) };
}

/// # Safety
/// `value` must be NULL or a valid `const SporeValue *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_kind(value: *const SporeValue) -> SporeAbiKind {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match unsafe { value.as_ref() } {
        Some(value) => value.kind(),
        None => SporeAbiKind::Invalid,
    }
}

/// # Safety
/// `value` and `out_value` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_bool(
    value: *const SporeValue,
    out_value: *mut bool,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_value, "out_value")?;
            let DataValue::Bool(b) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Bool"));
            };
            *out = *b;
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_value` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_i64(
    value: *const SporeValue,
    out_value: *mut i64,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_value, "out_value")?;
            let DataValue::Int(n) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Int"));
            };
            *out = i64::try_from(n).map_err(|_| invalid_arg("Int overflows i64"))?;
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_digits` must be valid pointers; `out_len` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_int_decimal(
    value: *const SporeValue,
    out_digits: *mut *const c_char,
    out_len: *mut usize,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let DataValue::Int(n) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Int"));
            };
            let cstr = value.text_cached(&n.to_string(), "Int decimal")?;
            write_cstr_view(cstr, out_digits, out_len)
        })
    }
}

/// # Safety
/// `value` and `out_utf8` must be valid pointers; `out_len` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_str(
    value: *const SporeValue,
    out_utf8: *mut *const c_char,
    out_len: *mut usize,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let DataValue::Str(text) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Str"));
            };
            let cstr = value.text_cached(text, "Str")?;
            write_cstr_view(cstr, out_utf8, out_len)
        })
    }
}

/// # Safety
/// `value` and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_strings_len(
    value: *const SporeValue,
    out_len: *mut usize,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_len, "out_len")?;
            let DataValue::Strings(items) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Strings"));
            };
            *out = items.len();
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_utf8` must be valid pointers; `out_len` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_strings_get(
    value: *const SporeValue,
    index: usize,
    out_utf8: *mut *const c_char,
    out_len: *mut usize,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let DataValue::Strings(items) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Strings"));
            };
            let cached = value.strings_cached(items)?;
            let item = cached
                .get(index)
                .ok_or_else(|| invalid_arg("Strings index out of bounds"))?;
            write_cstr_view(item, out_utf8, out_len)
        })
    }
}

/// # Safety
/// `value` and `out_bytes` must be valid pointers; `out_len` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_bytes(
    value: *const SporeValue,
    out_bytes: *mut *const u8,
    out_len: *mut usize,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out_ptr = require_mut(out_bytes, "out_bytes")?;
            let out_n = require_mut(out_len, "out_len")?;
            let DataValue::Bytes(bytes) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Bytes"));
            };
            *out_ptr = bytes.as_ptr();
            *out_n = bytes.len();
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_handle` must be valid pointers. Caller frees `*out_handle`
/// with `spore_handle_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_handle(
    value: *const SporeValue,
    out_handle: *mut *mut SporeHandle,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_handle, "out_handle")?;
            let DataValue::Handle(handle) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Handle"));
            };
            *out = Box::into_raw(Box::new(SporeHandle(handle.clone())));
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_is_ok` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_handle_result_is_ok(
    value: *const SporeValue,
    out_is_ok: *mut bool,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_is_ok, "out_is_ok")?;
            *out = match &value.inner {
                DataValue::HandleOk(_) => true,
                DataValue::StaleHandle(_) => false,
                _ => return Err(invalid_arg("SporeValue is not HandleResult")),
            };
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_ok_value` must be valid pointers. Returns
/// `SPORE_ERR_STALE_HANDLE` if `value` is `StaleHandle`. The borrowed
/// `*out_ok_value` stays valid while `value` lives.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_handle_result_ok(
    value: *const SporeValue,
    out_ok_value: *mut *const SporeValue,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_mut(out_ok_value, "out_ok_value")?;
            match &value.inner {
                DataValue::HandleOk(inner) => {
                    let cached = value
                        .ok_cache
                        .get_or_init(|| Box::new(SporeValue::new((**inner).clone())));
                    *out = cached.as_ref();
                    Ok(())
                }
                DataValue::StaleHandle(_) => Err((
                    SporeStatus::ErrStaleHandle,
                    "handle result is StaleHandle".into(),
                )),
                _ => Err(invalid_arg("SporeValue is not HandleResult")),
            }
        })
    }
}

/// # Safety
/// `handle` must be NULL or a valid `const SporeHandle *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_handle_clone(handle: *const SporeHandle) -> *mut SporeHandle {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(handle) = (unsafe { handle.as_ref() }) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(SporeHandle(handle.0.clone())))
}

/// # Safety
/// `a` and `b` must be NULL or valid `const SporeHandle *` pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_handle_eq(a: *const SporeHandle, b: *const SporeHandle) -> bool {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match (unsafe { a.as_ref() }, unsafe { b.as_ref() }) {
        (Some(a), Some(b)) => a.0 == b.0,
        _ => false,
    }
}

/// # Safety
/// `handle` must be NULL or an owned `SporeHandle *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_handle_free(handle: *mut SporeHandle) {
    // SAFETY: caller yields ownership of `handle`.
    unsafe { drop_raw(handle) };
}
