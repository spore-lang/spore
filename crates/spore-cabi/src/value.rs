use crate::{
    SporeError, SporeStatus, bytes_from_ptr_len, drop_raw, ffi_ptr, ffi_status, invalid_arg,
    require_cstr, require_out_ptr, require_ref, utf8_from_ptr_len, write_cstr_bytes_view,
};
use sporec_driver::platform::{Abi, BigInt, DataValue, Handle};
use std::{ffi::c_char, ptr, slice, sync::OnceLock};

#[repr(i32)]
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
    Float = 8,
    Option = 9,
}

pub struct SporeAbiType {
    pub(crate) inner: Abi,
    inner_cache: OnceLock<Box<SporeAbiType>>,
}

impl SporeAbiType {
    fn new(inner: Abi) -> Self {
        Self {
            inner,
            inner_cache: OnceLock::new(),
        }
    }

    pub(crate) fn kind(&self) -> SporeAbiKind {
        match &self.inner {
            Abi::Unit => SporeAbiKind::Unit,
            Abi::Bool => SporeAbiKind::Bool,
            Abi::Int => SporeAbiKind::Int,
            Abi::Float => SporeAbiKind::Float,
            Abi::Str => SporeAbiKind::Str,
            Abi::Strings => SporeAbiKind::Strings,
            Abi::Bytes => SporeAbiKind::Bytes,
            Abi::Handle => SporeAbiKind::Handle,
            Abi::Option(_) => SporeAbiKind::Option,
            Abi::HandleResult(_) => SporeAbiKind::HandleResult,
        }
    }
}

pub struct SporeHandle(pub(crate) Handle);

pub struct SporeValue {
    pub(crate) inner: DataValue,
    text_cache: OnceLock<Vec<u8>>,
    strings_cache: OnceLock<Vec<Vec<u8>>>,
    inner_cache: OnceLock<Box<SporeValue>>,
}

fn c_bytes_with_nul(text: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(text.len() + 1);
    buf.extend_from_slice(text.as_bytes());
    buf.push(0);
    buf
}

impl SporeValue {
    pub(crate) fn new(inner: DataValue) -> Self {
        Self {
            inner,
            text_cache: OnceLock::new(),
            strings_cache: OnceLock::new(),
            inner_cache: OnceLock::new(),
        }
    }

    pub(crate) fn kind(&self) -> SporeAbiKind {
        match &self.inner {
            DataValue::Unit => SporeAbiKind::Unit,
            DataValue::Bool(_) => SporeAbiKind::Bool,
            DataValue::Int(_) => SporeAbiKind::Int,
            DataValue::Float(_) => SporeAbiKind::Float,
            DataValue::Str(_) => SporeAbiKind::Str,
            DataValue::Strings(_) => SporeAbiKind::Strings,
            DataValue::Bytes(_) => SporeAbiKind::Bytes,
            DataValue::Handle(_) => SporeAbiKind::Handle,
            DataValue::Some(_) | DataValue::None(_) => SporeAbiKind::Option,
            DataValue::HandleOk(_) | DataValue::StaleHandle(_) => SporeAbiKind::HandleResult,
        }
    }

    fn text_cached(&self, text: &str) -> &[u8] {
        self.text_cache
            .get_or_init(|| c_bytes_with_nul(text))
            .as_slice()
    }

    fn strings_cached(&self, items: &[String]) -> &[Vec<u8>] {
        self.strings_cache
            .get_or_init(|| items.iter().map(|s| c_bytes_with_nul(s)).collect())
            .as_slice()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_abi_primitive(kind: i32) -> *mut SporeAbiType {
    let abi = match kind {
        0 => Abi::Unit,
        1 => Abi::Bool,
        2 => Abi::Int,
        3 => Abi::Str,
        4 => Abi::Strings,
        5 => Abi::Bytes,
        6 => Abi::Handle,
        8 => Abi::Float,
        _ => return ptr::null_mut(),
    };
    Box::into_raw(Box::new(SporeAbiType::new(abi)))
}

/// # Safety
/// `some_type` must be a valid `const SporeAbiType *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_abi_option(some_type: *const SporeAbiType) -> *mut SporeAbiType {
    // SAFETY: caller guarantees `some_type` is valid if non-NULL.
    let Some(inner) = (unsafe { some_type.as_ref() }) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(SporeAbiType::new(Abi::Option(Box::new(
        inner.inner.clone(),
    )))))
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
pub unsafe extern "C" fn spore_abi_option_some(ty: *const SporeAbiType) -> *const SporeAbiType {
    // SAFETY: caller guarantees `ty` is valid if non-NULL.
    let Some(ty) = (unsafe { ty.as_ref() }) else {
        return ptr::null();
    };
    let Abi::Option(inner) = &ty.inner else {
        return ptr::null();
    };
    let cached = ty
        .inner_cache
        .get_or_init(|| Box::new(SporeAbiType::new((**inner).clone())));
    cached.as_ref()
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
        .inner_cache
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

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_f64(value: f64) -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Float(value.to_bits()))))
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_value_f64_bits(bits: u64) -> *mut SporeValue {
    Box::into_raw(Box::new(SporeValue::new(DataValue::Float(bits))))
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
/// `some_value` must be a valid `const SporeValue *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_some(
    some_value: *const SporeValue,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let inner = require_ref(some_value, "some_value")?;
            Ok(SporeValue::new(DataValue::Some(Box::new(
                inner.inner.clone(),
            ))))
        })
    }
}

/// # Safety
/// `some_type` must be a valid `const SporeAbiType *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_none(
    some_type: *const SporeAbiType,
    out_err: *mut *mut SporeError,
) -> *mut SporeValue {
    // SAFETY: delegated to caller's pointer contracts.
    unsafe {
        ffi_ptr(out_err, || {
            let ty = require_ref(some_type, "some_type")?;
            Ok(SporeValue::new(DataValue::None(ty.inner.clone())))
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
            let out = require_out_ptr(out_value, "out_value")?;
            let DataValue::Bool(b) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Bool"));
            };
            ptr::write(out, *b);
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
            let out = require_out_ptr(out_value, "out_value")?;
            let DataValue::Int(n) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Int"));
            };
            ptr::write(
                out,
                i64::try_from(n).map_err(|_| invalid_arg("Int overflows i64"))?,
            );
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_value` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_u64(
    value: *const SporeValue,
    out_value: *mut u64,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_out_ptr(out_value, "out_value")?;
            let DataValue::Int(n) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Int"));
            };
            ptr::write(
                out,
                u64::try_from(n).map_err(|_| invalid_arg("Int outside u64 range"))?,
            );
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_value` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_f64(
    value: *const SporeValue,
    out_value: *mut f64,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_out_ptr(out_value, "out_value")?;
            let DataValue::Float(bits) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Float"));
            };
            ptr::write(out, f64::from_bits(*bits));
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_bits` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_as_f64_bits(
    value: *const SporeValue,
    out_bits: *mut u64,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_out_ptr(out_bits, "out_bits")?;
            let DataValue::Float(bits) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Float"));
            };
            ptr::write(out, *bits);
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
            write_cstr_bytes_view(value.text_cached(&n.to_string()), out_digits, out_len)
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
            write_cstr_bytes_view(value.text_cached(text), out_utf8, out_len)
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
            let out = require_out_ptr(out_len, "out_len")?;
            let DataValue::Strings(items) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Strings"));
            };
            ptr::write(out, items.len());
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
            let item = value
                .strings_cached(items)
                .get(index)
                .ok_or_else(|| invalid_arg("Strings index out of bounds"))?;
            write_cstr_bytes_view(item, out_utf8, out_len)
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
            let out_ptr = require_out_ptr(out_bytes, "out_bytes")?;
            let out_n = require_out_ptr(out_len, "out_len")?;
            let DataValue::Bytes(bytes) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Bytes"));
            };
            ptr::write(out_ptr, bytes.as_ptr());
            ptr::write(out_n, bytes.len());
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
            let out = require_out_ptr(out_handle, "out_handle")?;
            let DataValue::Handle(handle) = &value.inner else {
                return Err(invalid_arg("SporeValue is not Handle"));
            };
            ptr::write(out, Box::into_raw(Box::new(SporeHandle(handle.clone()))));
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_is_some` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_option_is_some(
    value: *const SporeValue,
    out_is_some: *mut bool,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_out_ptr(out_is_some, "out_is_some")?;
            ptr::write(
                out,
                match &value.inner {
                    DataValue::Some(_) => true,
                    DataValue::None(_) => false,
                    _ => return Err(invalid_arg("SporeValue is not Option")),
                },
            );
            Ok(())
        })
    }
}

/// # Safety
/// `value` and `out_some_value` must be valid pointers. Returns
/// `SPORE_ERR_INVALID_ARG` if `value` is `None` or not an `Option`. The borrowed
/// `*out_some_value` stays valid while `value` lives.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_value_option_some(
    value: *const SporeValue,
    out_some_value: *mut *const SporeValue,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer validity.
    unsafe {
        ffi_status(ptr::null_mut(), || {
            let value = require_ref(value, "value")?;
            let out = require_out_ptr(out_some_value, "out_some_value")?;
            match &value.inner {
                DataValue::Some(inner) => {
                    let cached = value
                        .inner_cache
                        .get_or_init(|| Box::new(SporeValue::new((**inner).clone())));
                    ptr::write(out, cached.as_ref());
                    Ok(())
                }
                DataValue::None(_) => Err(invalid_arg("Option is None")),
                _ => Err(invalid_arg("SporeValue is not Option")),
            }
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
            let out = require_out_ptr(out_is_ok, "out_is_ok")?;
            ptr::write(
                out,
                match &value.inner {
                    DataValue::HandleOk(_) => true,
                    DataValue::StaleHandle(_) => false,
                    _ => return Err(invalid_arg("SporeValue is not HandleResult")),
                },
            );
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
            let out = require_out_ptr(out_ok_value, "out_ok_value")?;
            match &value.inner {
                DataValue::HandleOk(inner) => {
                    let cached = value
                        .inner_cache
                        .get_or_init(|| Box::new(SporeValue::new((**inner).clone())));
                    ptr::write(out, cached.as_ref());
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
