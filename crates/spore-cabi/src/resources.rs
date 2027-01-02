use crate::{
    SporeError, SporeHandle, SporeStatus, drop_raw, ffi_status, require_mut, require_out_ptr,
    require_ref,
};
use sporec_driver::platform::{Closing, Lease, Resources};
use std::{ffi::c_void, ptr, task::Poll};

pub type SporeResourceDropFn = unsafe extern "C" fn(*mut c_void);

struct CResource {
    ptr: *mut c_void,
    drop_fn: Option<SporeResourceDropFn>,
}

impl Drop for CResource {
    fn drop(&mut self) {
        if let Some(drop_fn) = self.drop_fn {
            // SAFETY: host supplied `drop_fn` and yielded ownership of `self.ptr` on insert.
            unsafe { drop_fn(self.ptr) };
        }
    }
}

pub struct SporeResourceTable(Resources<CResource>);

pub struct SporeLease(Lease<CResource>);

pub struct SporeClosing(Closing);

#[unsafe(no_mangle)]
pub extern "C" fn spore_resources_new() -> *mut SporeResourceTable {
    Box::into_raw(Box::new(SporeResourceTable(Resources::default())))
}

/// # Safety
/// `table` must be NULL or a valid `const SporeResourceTable *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_len(table: *const SporeResourceTable) -> usize {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match unsafe { table.as_ref() } {
        Some(table) => table.0.len(),
        None => 0,
    }
}

/// # Safety
/// `table` must be NULL or an owned `SporeResourceTable *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_free(table: *mut SporeResourceTable) {
    // SAFETY: caller yields ownership of `table`.
    unsafe { drop_raw(table) };
}

/// # Safety
/// `table` and `out_handle` must be valid writable pointers; `resource` must
/// remain valid until `drop_fn` runs (if non-NULL).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_insert(
    table: *mut SporeResourceTable,
    resource: *mut c_void,
    drop_fn: Option<SporeResourceDropFn>,
    out_handle: *mut *mut SporeHandle,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let table = require_mut(table, "resource table")?;
            let out = require_out_ptr(out_handle, "out_handle")?;
            ptr::write(out, ptr::null_mut());
            let handle = table.0.insert(CResource {
                ptr: resource,
                drop_fn,
            });
            ptr::write(out, Box::into_raw(Box::new(SporeHandle(handle))));
            Ok(())
        })
    }
}

/// # Safety
/// `table`, `handle`, and `out_lease` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_acquire(
    table: *mut SporeResourceTable,
    handle: *const SporeHandle,
    out_lease: *mut *mut SporeLease,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let table = require_mut(table, "resource table")?;
            let handle = require_ref(handle, "handle")?;
            let out = require_out_ptr(out_lease, "out_lease")?;
            ptr::write(out, ptr::null_mut());
            let lease = table
                .0
                .acquire(&handle.0)
                .map_err(|_| (SporeStatus::ErrStaleHandle, "stale host handle".into()))?;
            ptr::write(out, Box::into_raw(Box::new(SporeLease(lease))));
            Ok(())
        })
    }
}

/// # Safety
/// `lease` must be NULL or a valid `const SporeLease *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_lease_data(lease: *const SporeLease) -> *mut c_void {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match unsafe { lease.as_ref() } {
        Some(lease) => lease.0.ptr,
        None => ptr::null_mut(),
    }
}

/// # Safety
/// `lease` must be NULL or an owned `SporeLease *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_lease_free(lease: *mut SporeLease) {
    // SAFETY: caller yields ownership of `lease`.
    unsafe { drop_raw(lease) };
}

/// # Safety
/// `table` and `handle` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_try_close(
    table: *mut SporeResourceTable,
    handle: *const SporeHandle,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let table = require_mut(table, "resource table")?;
            let handle = require_ref(handle, "handle")?;
            match table.0.try_close(&handle.0) {
                Ok(Poll::Ready(())) => Ok(()),
                Ok(Poll::Pending) => Err((
                    SporeStatus::ErrPending,
                    "resource still has active leases".into(),
                )),
                Err(_) => Err((SporeStatus::ErrStaleHandle, "stale host handle".into())),
            }
        })
    }
}

/// # Safety
/// `table`, `handle`, and `out_closing` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_begin_close(
    table: *mut SporeResourceTable,
    handle: *const SporeHandle,
    out_closing: *mut *mut SporeClosing,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let table = require_mut(table, "resource table")?;
            let handle = require_ref(handle, "handle")?;
            let out = require_out_ptr(out_closing, "out_closing")?;
            ptr::write(out, ptr::null_mut());
            let closing = table
                .0
                .begin_close(&handle.0)
                .map_err(|_| (SporeStatus::ErrStaleHandle, "stale host handle".into()))?;
            ptr::write(out, Box::into_raw(Box::new(SporeClosing(closing))));
            Ok(())
        })
    }
}

/// # Safety
/// `table` and `closing` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_resources_finish_close(
    table: *mut SporeResourceTable,
    closing: *const SporeClosing,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let table = require_mut(table, "resource table")?;
            let closing = require_ref(closing, "closing")?;
            match table.0.finish_close(&closing.0) {
                Ok(Poll::Ready(())) => Ok(()),
                Ok(Poll::Pending) => Err((
                    SporeStatus::ErrPending,
                    "resource still has active leases".into(),
                )),
                Err(_) => Err((SporeStatus::ErrStaleHandle, "stale closing token".into())),
            }
        })
    }
}

/// # Safety
/// `closing` must be NULL or an owned `SporeClosing *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_closing_free(closing: *mut SporeClosing) {
    // SAFETY: caller yields ownership of `closing`.
    unsafe { drop_raw(closing) };
}
