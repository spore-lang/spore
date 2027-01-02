use crate::{
    FfiResult, SPORE_CABI_VERSION, SporeAbiType, SporeError, SporeStatus, SporeValue, drop_raw,
    ffi_status, invalid_arg, require_cstr, require_mut, require_out_ptr, require_ref,
    utf8_from_ptr_len,
};
use sporec_driver::{
    CheckFailure,
    platform::{
        Bindings, Checked, Instance, InstanceState, Origin, Program, Progress, Signature, Wake,
    },
};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_void},
    mem::ManuallyDrop,
    path::{Path, PathBuf},
    ptr,
    rc::Rc,
    slice,
    task::Poll,
};

#[repr(C)]
pub struct SporeOrigin {
    pub root: *const c_char,
    pub package: *const c_char,
    pub version: *const c_char,
    pub module: *const c_char,
    pub target: *const c_char,
}

#[repr(C)]
pub struct SporeOps {
    pub abi_version: u32,
    pub env: *mut c_void,
    pub drop_env: Option<unsafe extern "C" fn(*mut c_void)>,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SporePollKind {
    Ready = 0,
    Pending = 1,
    Error = 2,
}

#[repr(C)]
pub struct SporePollResult {
    pub kind: i32,
    pub value: *mut SporeValue,
    pub error_message: *const c_char,
    pub error_len: usize,
}

pub type SporeOperationFn = unsafe extern "C" fn(
    env: *mut c_void,
    op_ctx: *mut c_void,
    args: *const *const SporeValue,
    argc: usize,
    wake: *const SporeWake,
) -> SporePollResult;

pub type SporeOperationOutFn = unsafe extern "C" fn(
    env: *mut c_void,
    op_ctx: *mut c_void,
    args: *const *const SporeValue,
    argc: usize,
    wake: *const SporeWake,
    out_result: *mut SporePollResult,
);

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SporeProgressKind {
    Returned = 0,
    Waiting = 1,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SporeInstanceState {
    Invalid = -1,
    Idle = 0,
    Waiting = 1,
    Closed = 2,
    Failed = 3,
}

#[repr(C)]
pub struct SporeProgress {
    pub kind: SporeProgressKind,
    pub value: *mut SporeValue,
    pub wake: *mut SporeWake,
}

pub struct CHost {
    env: *mut c_void,
    drop_env: Option<unsafe extern "C" fn(*mut c_void)>,
}

impl Drop for CHost {
    fn drop(&mut self) {
        if let Some(drop_fn) = self.drop_env {
            // SAFETY: caller supplied `drop_env` and yielded responsibility to clean `env`.
            unsafe { drop_fn(self.env) };
        }
    }
}

struct OpContext {
    ptr: *mut c_void,
    drop_fn: Option<unsafe extern "C" fn(*mut c_void)>,
}

impl Drop for OpContext {
    fn drop(&mut self) {
        if let Some(drop_fn) = self.drop_fn {
            // SAFETY: caller supplied `drop_op_ctx` when registering the operation.
            unsafe { drop_fn(self.ptr) };
        }
    }
}

pub struct SporeChecked {
    pub(crate) inner: Checked,
    name_cstr: CString,
    origin_root: CString,
    origin_package: CString,
    origin_version: CString,
    origin_module: CString,
    origin_target: CString,
}

impl SporeChecked {
    fn from_checked(checked: Checked) -> FfiResult<Self> {
        let name_cstr = CString::new(checked.name())
            .map_err(|_| (SporeStatus::ErrLoad, "project name contains NUL".into()))?;
        let origin = checked.origin();
        let to_c = |s: &str, label: &str| {
            CString::new(s).map_err(|_| (SporeStatus::ErrLoad, format!("{label} contains NUL")))
        };
        let origin_root = to_c(&origin.root.to_string_lossy(), "origin root")?;
        let origin_package = to_c(&origin.package, "origin package")?;
        let origin_version = to_c(&origin.version, "origin version")?;
        let origin_module = to_c(&origin.module, "origin module")?;
        let origin_target = to_c(&origin.target, "origin target")?;
        Ok(Self {
            inner: checked,
            name_cstr,
            origin_root,
            origin_package,
            origin_version,
            origin_module,
            origin_target,
        })
    }
}

pub struct SporeBindings(Bindings<CHost>);

pub struct SporeProgram(Rc<Program<CHost>>);

pub struct SporeInstance {
    instance: ManuallyDrop<RefCell<Instance<'static, CHost>>>,
    env: *mut c_void,
    // Dropped automatically after `instance` in `Drop`.
    _program: Rc<Program<CHost>>,
}

impl Drop for SporeInstance {
    fn drop(&mut self) {
        // SAFETY: `self.instance` borrows `self._program` via a heap-pinned `Rc`;
        // dropping `self.instance` first ensures the borrow ends before `self._program` drops.
        unsafe { ManuallyDrop::drop(&mut self.instance) };
    }
}

pub struct SporeWake(Wake);

fn map_check_failure(err: CheckFailure) -> (SporeStatus, String) {
    let status = match &err {
        CheckFailure::Message(_) => SporeStatus::ErrLoad,
        CheckFailure::Diagnostics { .. } => SporeStatus::ErrTypecheck,
    };
    (status, err.to_string())
}

struct ParsedOrigin {
    root: Option<PathBuf>,
    package: String,
    version: String,
    module: String,
    target: String,
}

unsafe fn parse_origin(origin: *const SporeOrigin) -> FfiResult<ParsedOrigin> {
    // SAFETY: caller ensures `origin` and its string fields are valid.
    let origin = unsafe { require_ref(origin, "origin")? };
    // SAFETY: fields are borrowed NUL-terminated strings per `SporeOrigin` contract.
    unsafe {
        let root = if origin.root.is_null() {
            None
        } else {
            Some(PathBuf::from(require_cstr(origin.root, "origin.root")?))
        };
        let package = require_cstr(origin.package, "origin.package")?;
        let version = require_cstr(origin.version, "origin.version")?;
        let module = require_cstr(origin.module, "origin.module")?;
        let target = require_cstr(origin.target, "origin.target")?;
        Ok(ParsedOrigin {
            root,
            package: package.to_owned(),
            version: version.to_owned(),
            module: module.to_owned(),
            target: target.to_owned(),
        })
    }
}

unsafe fn collect_value_args(
    args: *const *const SporeValue,
    argc: usize,
) -> FfiResult<Vec<sporec_driver::platform::DataValue>> {
    let mut inputs = Vec::with_capacity(argc);
    if argc > 0 {
        if args.is_null() {
            return Err(invalid_arg("null args array with nonzero argc"));
        }
        // SAFETY: caller guarantees `args` has `argc` readable entries.
        let slice = unsafe { slice::from_raw_parts(args, argc) };
        for &ptr in slice {
            // SAFETY: caller guarantees each entry points to a valid `SporeValue`.
            let v = unsafe { require_ref(ptr, "argument SporeValue")? };
            inputs.push(v.inner.clone());
        }
    }
    Ok(inputs)
}

unsafe fn build_signature(
    inputs: *const *const SporeAbiType,
    input_count: usize,
    result: *const SporeAbiType,
) -> FfiResult<Signature> {
    let mut abi_inputs = Vec::with_capacity(input_count);
    if input_count > 0 {
        if inputs.is_null() {
            return Err(invalid_arg("null inputs array with nonzero input_count"));
        }
        // SAFETY: caller guarantees `inputs` has `input_count` readable entries.
        let slice = unsafe { slice::from_raw_parts(inputs, input_count) };
        for &ptr in slice {
            // SAFETY: caller guarantees each element points to a valid `SporeAbiType`.
            let ty = unsafe { require_ref(ptr, "input AbiType")? };
            abi_inputs.push(ty.inner.clone());
        }
    }
    // SAFETY: caller guarantees `result` points to a valid `SporeAbiType`.
    let res_ty = unsafe { require_ref(result, "result AbiType")? };
    Ok(Signature::runtime(abi_inputs, res_ty.inner.clone()))
}

unsafe fn poll_error_message(ptr: *const c_char, len: usize) -> String {
    if ptr.is_null() {
        return "host operation returned SPORE_POLL_ERROR".into();
    }
    if len > 0 {
        // SAFETY: caller guarantees `ptr` has `len` readable bytes.
        return match unsafe { utf8_from_ptr_len(ptr, len, "error_message") } {
            Ok(s) => s.to_owned(),
            Err((_, msg)) => msg,
        };
    }
    // SAFETY: when `len == 0` and `ptr != NULL`, `SporePollResult` supplies a NUL-terminated string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_string_lossy().into_owned()
}

unsafe fn write_progress(out: *mut SporeProgress, progress: Progress) {
    let value = match progress {
        Progress::Returned(value) => SporeProgress {
            kind: SporeProgressKind::Returned,
            value: Box::into_raw(Box::new(SporeValue::new(value))),
            wake: ptr::null_mut(),
        },
        Progress::Waiting(wake) => SporeProgress {
            kind: SporeProgressKind::Waiting,
            value: ptr::null_mut(),
            wake: Box::into_raw(Box::new(SporeWake(wake))),
        },
    };
    // SAFETY: `out` was validated as non-NULL writable out-storage via `require_out_ptr`.
    unsafe { ptr::write(out, value) };
}

/// # Safety
/// `project_root` must be a valid NUL-terminated UTF-8 path; `out_checked` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_load(
    project_root: *const c_char,
    out_checked: *mut *mut SporeChecked,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let root = require_cstr(project_root, "project_root")?;
            let out = require_out_ptr(out_checked, "out_checked")?;
            ptr::write(out, ptr::null_mut());
            let checked = Checked::load(Path::new(root)).map_err(map_check_failure)?;
            let wrapped = SporeChecked::from_checked(checked)?;
            ptr::write(out, Box::into_raw(Box::new(wrapped)));
            Ok(())
        })
    }
}

/// # Safety
/// `checked` must be NULL or a valid `const SporeChecked *`; `out_len` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_name(
    checked: *const SporeChecked,
    out_len: *mut usize,
) -> *const c_char {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(checked) = (unsafe { checked.as_ref() }) else {
        if !out_len.is_null() {
            // SAFETY: caller guarantees `out_len` is writable when non-NULL.
            unsafe { *out_len = 0 };
        }
        return ptr::null();
    };
    if !out_len.is_null() {
        // SAFETY: caller guarantees `out_len` is writable when non-NULL.
        unsafe { *out_len = checked.name_cstr.as_bytes().len() };
    }
    checked.name_cstr.as_ptr()
}

/// # Safety
/// `checked` and `out_origin` must be valid pointers. Borrowed fields in
/// `out_origin` remain valid while `checked` is alive.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_origin(
    checked: *const SporeChecked,
    out_origin: *mut SporeOrigin,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let checked = require_ref(checked, "checked")?;
            let out = require_out_ptr(out_origin, "out_origin")?;
            ptr::write(
                out,
                SporeOrigin {
                    root: checked.origin_root.as_ptr(),
                    package: checked.origin_package.as_ptr(),
                    version: checked.origin_version.as_ptr(),
                    module: checked.origin_module.as_ptr(),
                    target: checked.origin_target.as_ptr(),
                },
            );
            Ok(())
        })
    }
}

/// # Safety
/// `checked` must be NULL or an owned `SporeChecked *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_free(checked: *mut SporeChecked) {
    // SAFETY: caller yields ownership of `checked`.
    unsafe { drop_raw(checked) };
}

#[unsafe(no_mangle)]
pub extern "C" fn spore_bindings_new() -> *mut SporeBindings {
    Box::into_raw(Box::new(SporeBindings(Bindings::new())))
}

/// # Safety
/// `bindings`, `name`, `result`, and any `inputs` entries must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_bindings_add_export(
    bindings: *mut SporeBindings,
    name: *const c_char,
    inputs: *const *const SporeAbiType,
    input_count: usize,
    result: *const SporeAbiType,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let bindings = require_mut(bindings, "bindings")?;
            let name = require_cstr(name, "export name")?;
            let sig = build_signature(inputs, input_count, result)?;
            bindings
                .0
                .export(name, sig)
                .map_err(|msg| (SporeStatus::ErrLink, msg))
        })
    }
}

#[derive(Clone, Copy)]
enum OpCallback {
    Direct(SporeOperationFn),
    Out(SporeOperationOutFn),
}

struct OpSpec {
    callback: Option<OpCallback>,
    op_ctx: *mut c_void,
    drop_op_ctx: Option<unsafe extern "C" fn(*mut c_void)>,
}

unsafe fn consume_poll_result(
    op_name: &str,
    poll: SporePollResult,
) -> Result<Poll<sporec_driver::platform::DataValue>, String> {
    // SAFETY: caller ensures `poll` obeys `SporePollResult` ownership rules.
    unsafe {
        match poll.kind {
            0 => {
                if poll.value.is_null() {
                    return Err(format!(
                        "operation '{op_name}' returned SPORE_POLL_READY with null value"
                    ));
                }
                let val = Box::from_raw(poll.value);
                Ok(Poll::Ready(val.inner))
            }
            1 => {
                if !poll.value.is_null() {
                    drop(Box::from_raw(poll.value));
                    return Err(format!(
                        "operation '{op_name}' returned non-null value with SPORE_POLL_PENDING"
                    ));
                }
                Ok(Poll::Pending)
            }
            2 => {
                if !poll.value.is_null() {
                    drop(Box::from_raw(poll.value));
                }
                Err(poll_error_message(poll.error_message, poll.error_len))
            }
            other => {
                if !poll.value.is_null() {
                    drop(Box::from_raw(poll.value));
                }
                Err(format!(
                    "operation '{op_name}' returned invalid SporePollKind {other}"
                ))
            }
        }
    }
}

unsafe fn register_operation(
    bindings: *mut SporeBindings,
    name: *const c_char,
    inputs: *const *const SporeAbiType,
    input_count: usize,
    result: *const SporeAbiType,
    spec: OpSpec,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let ctx = Rc::new(OpContext {
                ptr: spec.op_ctx,
                drop_fn: spec.drop_op_ctx,
            });
            let bindings = require_mut(bindings, "bindings")?;
            let name = require_cstr(name, "operation name")?;
            let sig = build_signature(inputs, input_count, result)?;
            let Some(callback) = spec.callback else {
                return Err(invalid_arg(format!("null callback for operation '{name}'")));
            };
            let op_name = name.to_owned();
            bindings
                .0
                .operation_closure(name, sig, move |host, args, wake| {
                    let values: Vec<SporeValue> = args.into_iter().map(SporeValue::new).collect();
                    let ptrs: Vec<*const SporeValue> = values.iter().map(ptr::from_ref).collect();
                    let ptrs_ptr = if ptrs.is_empty() {
                        ptr::null()
                    } else {
                        ptrs.as_ptr()
                    };
                    let wake_wrapper = SporeWake(wake);
                    let poll = match callback {
                        OpCallback::Direct(f) => f(
                            host.env,
                            ctx.ptr,
                            ptrs_ptr,
                            ptrs.len(),
                            &raw const wake_wrapper,
                        ),
                        OpCallback::Out(f) => {
                            let mut poll = SporePollResult {
                                kind: SporePollKind::Error as i32,
                                value: ptr::null_mut(),
                                error_message: ptr::null(),
                                error_len: 0,
                            };
                            f(
                                host.env,
                                ctx.ptr,
                                ptrs_ptr,
                                ptrs.len(),
                                &raw const wake_wrapper,
                                &raw mut poll,
                            );
                            poll
                        }
                    };
                    consume_poll_result(&op_name, poll)
                })
                .map_err(|msg| (SporeStatus::ErrLink, msg))
        })
    }
}

/// # Safety
/// `bindings`, `name`, `result`, and `inputs` entries must be valid pointers;
/// `callback` must be valid to call for the lifetime of the linked program.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_bindings_add_operation(
    bindings: *mut SporeBindings,
    name: *const c_char,
    inputs: *const *const SporeAbiType,
    input_count: usize,
    result: *const SporeAbiType,
    callback: Option<SporeOperationFn>,
    op_ctx: *mut c_void,
    drop_op_ctx: Option<unsafe extern "C" fn(*mut c_void)>,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: forwarded to shared registration helper with identical pointer contracts.
    unsafe {
        register_operation(
            bindings,
            name,
            inputs,
            input_count,
            result,
            OpSpec {
                callback: callback.map(OpCallback::Direct),
                op_ctx,
                drop_op_ctx,
            },
            out_err,
        )
    }
}

/// # Safety
/// Same pointer and lifetime contracts as [`spore_bindings_add_operation`], except
/// `callback` writes its result into `out_result` instead of returning by value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_bindings_add_operation_out(
    bindings: *mut SporeBindings,
    name: *const c_char,
    inputs: *const *const SporeAbiType,
    input_count: usize,
    result: *const SporeAbiType,
    callback: Option<SporeOperationOutFn>,
    op_ctx: *mut c_void,
    drop_op_ctx: Option<unsafe extern "C" fn(*mut c_void)>,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: forwarded to shared registration helper with identical pointer contracts.
    unsafe {
        register_operation(
            bindings,
            name,
            inputs,
            input_count,
            result,
            OpSpec {
                callback: callback.map(OpCallback::Out),
                op_ctx,
                drop_op_ctx,
            },
            out_err,
        )
    }
}

/// # Safety
/// `bindings` must be NULL or an owned `SporeBindings *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_bindings_free(bindings: *mut SporeBindings) {
    // SAFETY: caller yields ownership of `bindings`.
    unsafe { drop_raw(bindings) };
}

/// # Safety
/// `checked_slot`, `bindings_slot`, `origin`, and `out_program` must be valid
/// pointers. On call, `*checked_slot` and `*bindings_slot` are unconditionally
/// consumed and reset to NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_checked_link(
    checked_slot: *mut *mut SporeChecked,
    origin: *const SporeOrigin,
    bindings_slot: *mut *mut SporeBindings,
    out_program: *mut *mut SporeProgram,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees slot and output pointers are valid.
    unsafe {
        ffi_status(out_err, || {
            let checked_raw = if checked_slot.is_null() {
                ptr::null_mut()
            } else {
                ptr::replace(checked_slot, ptr::null_mut())
            };
            let bindings_raw = if bindings_slot.is_null() {
                ptr::null_mut()
            } else {
                ptr::replace(bindings_slot, ptr::null_mut())
            };
            let checked_box = (!checked_raw.is_null()).then(|| Box::from_raw(checked_raw));
            let bindings_box = (!bindings_raw.is_null()).then(|| Box::from_raw(bindings_raw));

            let out = require_out_ptr(out_program, "out_program")?;
            ptr::write(out, ptr::null_mut());
            let checked = checked_box.ok_or_else(|| invalid_arg("null checked"))?;
            let bindings = bindings_box.ok_or_else(|| invalid_arg("null bindings"))?;
            let origin = parse_origin(origin)?;
            let expected = Origin {
                root: origin
                    .root
                    .unwrap_or_else(|| checked.inner.origin().root.clone()),
                package: origin.package,
                version: origin.version,
                module: origin.module,
                target: origin.target,
            };
            if &expected != checked.inner.origin() {
                return Err((
                    SporeStatus::ErrOriginMismatch,
                    format!(
                        "wrong platform source or target, expected {:?}, found {expected:?}",
                        checked.inner.origin()
                    ),
                ));
            }
            let linked = checked
                .inner
                .link(&expected, bindings.0)
                .map_err(|e| (SporeStatus::ErrLink, e.to_string()))?;
            ptr::write(out, Box::into_raw(Box::new(SporeProgram(Rc::new(linked)))));
            Ok(())
        })
    }
}

/// # Safety
/// `program`, `ops`, and `out_instance` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_program_instantiate(
    program: *const SporeProgram,
    ops: *const SporeOps,
    out_instance: *mut *mut SporeInstance,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let ops_ref = require_ref(ops, "ops")?;
            let host = CHost {
                env: ops_ref.env,
                drop_env: ops_ref.drop_env,
            };
            let out = require_out_ptr(out_instance, "out_instance")?;
            ptr::write(out, ptr::null_mut());
            let program = require_ref(program, "program")?;
            if ops_ref.abi_version != SPORE_CABI_VERSION {
                return Err(invalid_arg(format!(
                    "unsupported SporeOps abi_version {:#x}, expected {SPORE_CABI_VERSION:#x}",
                    ops_ref.abi_version
                )));
            }
            let rc = Rc::clone(&program.0);
            // SAFETY: `rc` points to a heap-pinned `Program<CHost>` kept alive in
            // `SporeInstance._program`, and `SporeInstance::drop` drops `instance` first.
            let prog_ref: &'static Program<CHost> = &*Rc::as_ptr(&rc);
            let instance = prog_ref
                .instantiate(host)
                .map_err(|msg| (SporeStatus::ErrRuntime, msg))?;
            ptr::write(
                out,
                Box::into_raw(Box::new(SporeInstance {
                    instance: ManuallyDrop::new(RefCell::new(instance)),
                    env: ops_ref.env,
                    _program: rc,
                })),
            );
            Ok(())
        })
    }
}

/// # Safety
/// `program` must be NULL or an owned `SporeProgram *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_program_free(program: *mut SporeProgram) {
    // SAFETY: caller yields ownership of `program`.
    unsafe { drop_raw(program) };
}

/// # Safety
/// `instance`, `export_name`, `out_progress`, and `args` entries (when
/// `argc > 0`) must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_start(
    instance: *mut SporeInstance,
    export_name: *const c_char,
    args: *const *const SporeValue,
    argc: usize,
    out_progress: *mut SporeProgress,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let inst = require_ref(instance, "instance")?;
            let mut inner = inst
                .instance
                .try_borrow_mut()
                .map_err(|_| invalid_arg("re-entrant call into SporeInstance"))?;
            let name = require_cstr(export_name, "export_name")?;
            let out = require_out_ptr(out_progress, "out_progress")?;
            let inputs = collect_value_args(args, argc)?;
            let progress = inner
                .start(name, inputs)
                .map_err(|msg| (SporeStatus::ErrRuntime, msg))?;
            write_progress(out, progress);
            Ok(())
        })
    }
}

/// # Safety
/// `instance`, `export_name`, `out_value`, and `args` entries (when `argc > 0`)
/// must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_call_sync(
    instance: *mut SporeInstance,
    export_name: *const c_char,
    args: *const *const SporeValue,
    argc: usize,
    out_value: *mut *mut SporeValue,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let out = require_out_ptr(out_value, "out_value")?;
            ptr::write(out, ptr::null_mut());
            let inst = require_ref(instance, "instance")?;
            let mut inner = inst
                .instance
                .try_borrow_mut()
                .map_err(|_| invalid_arg("re-entrant call into SporeInstance"))?;
            let name = require_cstr(export_name, "export_name")?;
            let inputs = collect_value_args(args, argc)?;
            match inner
                .start(name, inputs)
                .map_err(|msg| (SporeStatus::ErrRuntime, msg))?
            {
                Progress::Returned(value) => {
                    ptr::write(out, Box::into_raw(Box::new(SporeValue::new(value))));
                    Ok(())
                }
                Progress::Waiting(_) => Err((
                    SporeStatus::ErrPending,
                    "instance suspended on pending host operation".into(),
                )),
            }
        })
    }
}

/// # Safety
/// `instance`, `wake`, `reply`, and `out_progress` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_resume(
    instance: *mut SporeInstance,
    wake: *const SporeWake,
    reply: *const SporeValue,
    out_progress: *mut SporeProgress,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let inst = require_ref(instance, "instance")?;
            let mut inner = inst
                .instance
                .try_borrow_mut()
                .map_err(|_| invalid_arg("re-entrant call into SporeInstance"))?;
            let wake = require_ref(wake, "wake")?;
            let reply = require_ref(reply, "reply")?;
            let out = require_out_ptr(out_progress, "out_progress")?;
            let progress = inner
                .resume(&wake.0, reply.inner.clone())
                .map_err(|msg| (SporeStatus::ErrRuntime, msg))?;
            write_progress(out, progress);
            Ok(())
        })
    }
}

/// # Safety
/// `progress` may be NULL or a valid `SporeProgress *` whose `value`/`wake`
/// fields have not already been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_progress_free(progress: *mut SporeProgress) {
    // SAFETY: caller owns fields stored inside `progress`.
    let Some(progress) = (unsafe { progress.as_mut() }) else {
        return;
    };
    // SAFETY: `value` and `wake` are owned if non-NULL.
    unsafe {
        drop_raw(progress.value);
        drop_raw(progress.wake);
    }
    progress.value = ptr::null_mut();
    progress.wake = ptr::null_mut();
}

/// # Safety
/// `instance` must be NULL or a valid `const SporeInstance *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_state(
    instance: *const SporeInstance,
) -> SporeInstanceState {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(inst) = (unsafe { instance.as_ref() }) else {
        return SporeInstanceState::Invalid;
    };
    let Ok(inner) = inst.instance.try_borrow() else {
        return SporeInstanceState::Invalid;
    };
    match inner.status() {
        InstanceState::Idle => SporeInstanceState::Idle,
        InstanceState::Waiting => SporeInstanceState::Waiting,
        InstanceState::Closed => SporeInstanceState::Closed,
        InstanceState::Failed => SporeInstanceState::Failed,
    }
}

/// # Safety
/// `instance` must be NULL or a valid `const SporeInstance *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_env(instance: *const SporeInstance) -> *mut c_void {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match unsafe { instance.as_ref() } {
        Some(inst) => inst.env,
        None => ptr::null_mut(),
    }
}

/// # Safety
/// `instance` must be NULL or a valid `const SporeInstance *`. Caller frees a
/// non-NULL return value with `spore_wake_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_pending_wake(
    instance: *const SporeInstance,
) -> *mut SporeWake {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(inst) = (unsafe { instance.as_ref() }) else {
        return ptr::null_mut();
    };
    let Ok(inner) = inst.instance.try_borrow() else {
        return ptr::null_mut();
    };
    match inner.pending_wake() {
        Some(wake) => Box::into_raw(Box::new(SporeWake(wake.clone()))),
        None => ptr::null_mut(),
    }
}

/// # Safety
/// `instance` must be a valid `SporeInstance *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_close(
    instance: *mut SporeInstance,
    out_err: *mut *mut SporeError,
) -> SporeStatus {
    // SAFETY: caller guarantees pointer contracts.
    unsafe {
        ffi_status(out_err, || {
            let inst = require_ref(instance, "instance")?;
            let mut inner = inst
                .instance
                .try_borrow_mut()
                .map_err(|_| invalid_arg("re-entrant call into SporeInstance"))?;
            inner.close().map_err(|msg| (SporeStatus::ErrRuntime, msg))
        })
    }
}

/// # Safety
/// `instance` must be NULL or an owned `SporeInstance *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_instance_free(instance: *mut SporeInstance) {
    // SAFETY: caller yields ownership of `instance`.
    unsafe { drop_raw(instance) };
}

/// # Safety
/// `wake` must be NULL or a valid `const SporeWake *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_wake_clone(wake: *const SporeWake) -> *mut SporeWake {
    // SAFETY: caller ensures pointer validity when non-NULL.
    let Some(wake) = (unsafe { wake.as_ref() }) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(SporeWake(wake.0.clone())))
}

/// # Safety
/// `wake` must be NULL or a valid `const SporeWake *`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_wake_id(wake: *const SporeWake) -> u64 {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match unsafe { wake.as_ref() } {
        Some(wake) => wake.0.id(),
        None => 0,
    }
}

/// # Safety
/// `a` and `b` must be NULL or valid `const SporeWake *` pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_wake_eq(a: *const SporeWake, b: *const SporeWake) -> bool {
    // SAFETY: caller ensures pointer validity when non-NULL.
    match (unsafe { a.as_ref() }, unsafe { b.as_ref() }) {
        (Some(a), Some(b)) => a.0 == b.0,
        _ => false,
    }
}

/// # Safety
/// `wake` must be NULL or an owned `SporeWake *` not freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spore_wake_free(wake: *mut SporeWake) {
    // SAFETY: caller yields ownership of `wake`.
    unsafe { drop_raw(wake) };
}
