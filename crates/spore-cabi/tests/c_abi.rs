use spore_cabi::*;
use std::{
    ffi::{CStr, CString, c_void},
    fs,
    path::{Path, PathBuf},
    process::Command,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};

static DROP_COUNT: AtomicUsize = AtomicUsize::new(0);
static OP_CTX_DROPS: AtomicUsize = AtomicUsize::new(0);
static ENV_DROPS: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn count_resource_drop(ptr: *mut c_void) {
    DROP_COUNT.fetch_add(1, Ordering::SeqCst);
    assert!(!ptr.is_null());
}

unsafe extern "C" fn count_op_ctx_drop(_ptr: *mut c_void) {
    OP_CTX_DROPS.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn count_env_drop(_ptr: *mut c_void) {
    ENV_DROPS.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn noop_op(
    _env: *mut c_void,
    _op_ctx: *mut c_void,
    _args: *const *const SporeValue,
    _argc: usize,
    _wake: *const SporeWake,
) -> SporePollResult {
    SporePollResult {
        kind: SporePollKind::Ready as i32,
        value: spore_value_unit(),
        error_message: ptr::null(),
        error_len: 0,
    }
}

unsafe extern "C" fn bad_poll_op(
    _env: *mut c_void,
    op_ctx: *mut c_void,
    _args: *const *const SporeValue,
    _argc: usize,
    _wake: *const SporeWake,
) -> SporePollResult {
    let mode = op_ctx as usize;
    match mode {
        1 => SporePollResult {
            kind: SporePollKind::Ready as i32,
            value: ptr::null_mut(),
            error_message: ptr::null(),
            error_len: 0,
        },
        2 => SporePollResult {
            kind: SporePollKind::Pending as i32,
            value: spore_value_unit(),
            error_message: ptr::null(),
            error_len: 0,
        },
        3 => SporePollResult {
            kind: 99,
            value: spore_value_unit(),
            error_message: ptr::null(),
            error_len: 0,
        },
        _ => SporePollResult {
            kind: SporePollKind::Error as i32,
            value: spore_value_unit(),
            error_message: c"explicit host failure".as_ptr(),
            error_len: 0,
        },
    }
}

#[test]
fn version_and_abi_descriptors_round_trip() {
    assert_eq!(spore_cabi_version(), SPORE_CABI_VERSION);
    unsafe {
        assert_eq!(spore_abi_kind(ptr::null()), SporeAbiKind::Invalid);
        assert!(spore_abi_handle_result_ok(ptr::null()).is_null());
        assert!(spore_abi_handle_result(ptr::null()).is_null());
        assert!(spore_abi_primitive(7).is_null());
        assert!(spore_abi_primitive(99).is_null());

        let bytes = spore_abi_primitive(SporeAbiKind::Bytes as i32);
        assert!(!bytes.is_null());
        assert_eq!(spore_abi_kind(bytes), SporeAbiKind::Bytes);
        assert!(spore_abi_handle_result_ok(bytes).is_null());

        let res = spore_abi_handle_result(bytes);
        assert!(!res.is_null());
        assert_eq!(spore_abi_kind(res), SporeAbiKind::HandleResult);
        let inner = spore_abi_handle_result_ok(res);
        assert_eq!(spore_abi_kind(inner), SporeAbiKind::Bytes);

        for kind in [0, 1, 2, 3, 4, 5, 6] {
            let ty = spore_abi_primitive(kind);
            assert!(!ty.is_null());
            assert_eq!(spore_abi_kind(ty) as i32, kind);
            spore_abi_free(ty);
        }

        spore_abi_free(res);
        spore_abi_free(bytes);
        spore_abi_free(ptr::null_mut());
    }
}

#[test]
fn errors_and_values_handle_all_closed_variants_and_rejections() {
    unsafe {
        let mut null_len = 99usize;
        assert!(spore_error_message(ptr::null(), &raw mut null_len).is_null());
        assert_eq!(null_len, 0);
        spore_error_free(ptr::null_mut());

        assert_eq!(spore_value_kind(ptr::null()), SporeAbiKind::Invalid);
        assert!(spore_value_clone(ptr::null()).is_null());
        spore_value_free(ptr::null_mut());

        let unit = spore_value_unit();
        assert_eq!(spore_value_kind(unit), SporeAbiKind::Unit);
        let mut b = false;
        assert_eq!(
            spore_value_as_bool(unit, &raw mut b),
            SporeStatus::ErrInvalidArg
        );
        spore_value_free(unit);

        let bv = spore_value_bool(true);
        assert_eq!(spore_value_kind(bv), SporeAbiKind::Bool);
        assert_eq!(spore_value_as_bool(bv, &raw mut b), SporeStatus::Ok);
        assert!(b);
        spore_value_free(bv);

        let iv = spore_value_i64(-42);
        let mut i64_out = 0i64;
        assert_eq!(spore_value_as_i64(iv, &raw mut i64_out), SporeStatus::Ok);
        assert_eq!(i64_out, -42);
        let mut digits_ptr = ptr::null();
        let mut digits_len = 0usize;
        assert_eq!(
            spore_value_as_int_decimal(iv, &raw mut digits_ptr, &raw mut digits_len),
            SporeStatus::Ok
        );
        assert_eq!(digits_len, 3);
        assert_eq!(CStr::from_ptr(digits_ptr).to_str().unwrap(), "-42");
        spore_value_free(iv);

        let big_u = spore_value_u64(u64::MAX);
        assert_eq!(
            spore_value_as_i64(big_u, &raw mut i64_out),
            SporeStatus::ErrInvalidArg
        );
        assert_eq!(
            spore_value_as_int_decimal(big_u, &raw mut digits_ptr, &raw mut digits_len),
            SporeStatus::Ok
        );
        assert_eq!(
            CStr::from_ptr(digits_ptr).to_str().unwrap(),
            u64::MAX.to_string()
        );
        spore_value_free(big_u);

        let mut err = ptr::null_mut();
        let big_text = "123456789012345678901234567890";
        let dec = spore_value_int_decimal(big_text.as_ptr().cast(), big_text.len(), &raw mut err);
        assert!(!dec.is_null());
        assert!(err.is_null());
        let cloned = spore_value_clone(dec);
        assert_eq!(
            spore_value_as_int_decimal(cloned, &raw mut digits_ptr, &raw mut digits_len),
            SporeStatus::Ok
        );
        assert_eq!(CStr::from_ptr(digits_ptr).to_str().unwrap(), big_text);
        spore_value_free(cloned);
        spore_value_free(dec);

        assert!(spore_value_int_decimal(c"bad".as_ptr(), 3, &raw mut err).is_null());
        assert!(!spore_error_message(err, ptr::null_mut()).is_null());
        spore_error_free(err);

        let sv = spore_value_str(ptr::null(), 0, &raw mut err);
        assert!(!sv.is_null());
        let mut s_ptr = ptr::null();
        let mut s_len = 99usize;
        assert_eq!(
            spore_value_as_str(sv, &raw mut s_ptr, &raw mut s_len),
            SporeStatus::Ok
        );
        assert_eq!(s_len, 0);
        spore_value_free(sv);

        let bad_utf8 = [0xffu8, 0xfeu8];
        assert!(spore_value_str(bad_utf8.as_ptr().cast(), 2, &raw mut err).is_null());
        spore_error_free(err);

        let nul_str = b"a\0b";
        let sv_nul = spore_value_str(nul_str.as_ptr().cast(), 3, &raw mut err);
        assert!(!sv_nul.is_null());
        assert_eq!(
            spore_value_as_str(sv_nul, &raw mut s_ptr, &raw mut s_len),
            SporeStatus::ErrInvalidArg
        );
        spore_value_free(sv_nul);

        let items = [c"alpha".as_ptr(), c"beta".as_ptr()];
        let lens = [5usize, 4usize];
        let slist_len = spore_value_strings(items.as_ptr(), lens.as_ptr(), 2, &raw mut err);
        assert!(!slist_len.is_null());
        spore_value_free(slist_len);

        let slist = spore_value_strings(items.as_ptr(), ptr::null(), 2, &raw mut err);
        assert!(!slist.is_null());
        let mut slen = 0usize;
        assert_eq!(
            spore_value_strings_len(slist, &raw mut slen),
            SporeStatus::Ok
        );
        assert_eq!(slen, 2);
        assert_eq!(
            spore_value_strings_get(slist, 1, &raw mut s_ptr, &raw mut s_len),
            SporeStatus::Ok
        );
        assert_eq!(CStr::from_ptr(s_ptr).to_str().unwrap(), "beta");
        assert_eq!(
            spore_value_strings_get(slist, 9, &raw mut s_ptr, ptr::null_mut()),
            SporeStatus::ErrInvalidArg
        );
        spore_value_free(slist);

        let empty_list = spore_value_strings(ptr::null(), ptr::null(), 0, &raw mut err);
        assert!(!empty_list.is_null());
        spore_value_free(empty_list);

        let empty_bytes = spore_value_bytes(ptr::null(), 0, &raw mut err);
        assert!(!empty_bytes.is_null());
        let mut b_ptr = ptr::null();
        let mut b_len = 5usize;
        assert_eq!(
            spore_value_as_bytes(empty_bytes, &raw mut b_ptr, &raw mut b_len),
            SporeStatus::Ok
        );
        assert_eq!(b_len, 0);
        spore_value_free(empty_bytes);

        let bytes_ty = spore_abi_primitive(SporeAbiKind::Bytes as i32);
        let stale = spore_value_stale_handle(bytes_ty, &raw mut err);
        assert!(!stale.is_null());
        let mut is_ok = true;
        assert_eq!(
            spore_value_handle_result_is_ok(stale, &raw mut is_ok),
            SporeStatus::Ok
        );
        assert!(!is_ok);
        let mut ok_borrowed = ptr::null();
        assert_eq!(
            spore_value_handle_result_ok(stale, &raw mut ok_borrowed),
            SporeStatus::ErrStaleHandle
        );
        spore_value_free(stale);
        spore_abi_free(bytes_ty);

        let inner_v = spore_value_i64(7);
        let ok_res = spore_value_handle_ok(inner_v, &raw mut err);
        spore_value_free(inner_v);
        assert_eq!(
            spore_value_handle_result_is_ok(ok_res, &raw mut is_ok),
            SporeStatus::Ok
        );
        assert!(is_ok);
        assert_eq!(
            spore_value_handle_result_ok(ok_res, &raw mut ok_borrowed),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_value_as_i64(ok_borrowed, &raw mut i64_out),
            SporeStatus::Ok
        );
        assert_eq!(i64_out, 7);
        spore_value_free(ok_res);
    }
}

#[test]
fn resource_table_enforces_leases_generations_and_destructors() {
    DROP_COUNT.store(0, Ordering::SeqCst);
    unsafe {
        let table = spore_resources_new();
        let other = spore_resources_new();
        let mut err = ptr::null_mut();
        let mut h1 = ptr::null_mut();
        let mut res_val = 123u64;
        assert_eq!(
            spore_resources_insert(
                table,
                (&raw mut res_val).cast(),
                Some(count_resource_drop),
                &raw mut h1,
                &raw mut err,
            ),
            SporeStatus::Ok
        );

        let h1_clone = spore_handle_clone(h1);
        assert!(spore_handle_eq(h1, h1_clone));
        assert!(!spore_handle_eq(h1, ptr::null()));
        assert!(spore_handle_clone(ptr::null()).is_null());

        let hv = spore_value_handle(h1, &raw mut err);
        let mut extracted = ptr::null_mut();
        assert_eq!(
            spore_value_as_handle(hv, &raw mut extracted),
            SporeStatus::Ok
        );
        assert!(spore_handle_eq(h1, extracted));
        spore_handle_free(extracted);
        spore_value_free(hv);

        let mut lease = ptr::null_mut();
        assert_eq!(
            spore_resources_acquire(other, h1, &raw mut lease, &raw mut err),
            SporeStatus::ErrStaleHandle
        );
        spore_error_free(err);

        assert_eq!(
            spore_resources_acquire(table, h1, &raw mut lease, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(spore_lease_data(lease), (&raw mut res_val).cast());
        assert!(spore_lease_data(ptr::null()).is_null());

        let mut closing = ptr::null_mut();
        assert_eq!(
            spore_resources_begin_close(table, h1, &raw mut closing, &raw mut err),
            SporeStatus::Ok
        );
        let mut denied = ptr::null_mut();
        assert_eq!(
            spore_resources_acquire(table, h1_clone, &raw mut denied, &raw mut err),
            SporeStatus::ErrStaleHandle
        );
        spore_error_free(err);

        assert_eq!(
            spore_resources_finish_close(table, closing, &raw mut err),
            SporeStatus::ErrPending
        );
        spore_error_free(err);
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 0);

        spore_lease_free(lease);
        assert_eq!(
            spore_resources_finish_close(table, closing, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 1);

        let mut h2 = ptr::null_mut();
        assert_eq!(
            spore_resources_insert(
                table,
                (&raw mut res_val).cast(),
                None,
                &raw mut h2,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        assert!(!spore_handle_eq(h1, h2));
        assert_eq!(
            spore_resources_finish_close(table, closing, &raw mut err),
            SporeStatus::ErrStaleHandle
        );
        spore_error_free(err);
        assert_eq!(
            spore_resources_acquire(table, h1, &raw mut denied, &raw mut err),
            SporeStatus::ErrStaleHandle
        );
        spore_error_free(err);

        spore_closing_free(closing);
        spore_handle_free(h2);
        spore_handle_free(h1_clone);
        spore_handle_free(h1);
        spore_resources_free(other);
        spore_resources_free(table);
    }
}

#[test]
fn checked_link_and_instance_errors_are_mapped_without_leaks() {
    OP_CTX_DROPS.store(0, Ordering::SeqCst);
    ENV_DROPS.store(0, Ordering::SeqCst);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let events_root = repo.join("examples/events");
    let provider_root = events_root.join("mailbox").canonicalize().unwrap();
    let services_root = repo.join("examples/services");
    let services_provider = services_root.join("memory").canonicalize().unwrap();

    unsafe {
        let mut err = ptr::null_mut();
        let mut checked = ptr::null_mut();

        let bad_dir = tempfile::tempdir().unwrap();
        let bad_c = CString::new(bad_dir.path().to_str().unwrap()).unwrap();
        assert_eq!(
            spore_checked_load(bad_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::ErrLoad
        );
        assert!(checked.is_null());
        spore_error_free(err);

        let syntax_err_dir = tempfile::tempdir().unwrap();
        fs::write(
            syntax_err_dir.path().join("spore.toml"),
            "[package]\nname = \"bad\"\nversion = \"0.1\"\ntype = \"application\"\n[project]\nplatform = \"mailbox\"\ndefault-entry = \"app\"\n[entries.app]\npath = \"main.sp\"\nbinding = \"main\"\n[dependencies]\nmailbox = { path = \"mailbox\" }\n",
        )
        .unwrap();
        fs::create_dir_all(syntax_err_dir.path().join("src")).unwrap();
        fs::write(syntax_err_dir.path().join("src/main.sp"), "fn broken(").unwrap();
        fs::create_dir_all(syntax_err_dir.path().join("mailbox/src")).unwrap();
        for f in [
            "spore.toml",
            "src/bridge.sp",
            "src/messages.sp",
            "src/queue.sp",
        ] {
            fs::copy(
                events_root.join("mailbox").join(f),
                syntax_err_dir.path().join("mailbox").join(f),
            )
            .unwrap();
        }
        let syntax_c = CString::new(syntax_err_dir.path().to_str().unwrap()).unwrap();
        assert_eq!(
            spore_checked_load(syntax_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::ErrTypecheck
        );
        spore_error_free(err);

        let events_c = CString::new(events_root.to_str().unwrap()).unwrap();
        assert_eq!(
            spore_checked_load(events_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );
        let mut name_len = 0usize;
        assert!(!spore_checked_name(checked, &raw mut name_len).is_null());
        assert!(name_len > 0);
        assert!(spore_checked_name(ptr::null(), ptr::null_mut()).is_null());
        let mut origin_out = SporeOrigin {
            root: ptr::null(),
            package: ptr::null(),
            version: ptr::null(),
            module: ptr::null(),
            target: ptr::null(),
        };
        assert_eq!(
            spore_checked_origin(checked, &raw mut origin_out, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(
            CStr::from_ptr(origin_out.package).to_str().unwrap(),
            "mailbox"
        );
        spore_string_free(ptr::null_mut());

        let mut header_ptr = ptr::null_mut();
        assert_eq!(
            spore_checked_emit_c_header(
                checked,
                c"bad-prefix".as_ptr(),
                &raw mut header_ptr,
                ptr::null_mut(),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);

        let mut bindings = spore_bindings_new();
        let unit_ty = spore_abi_primitive(SporeAbiKind::Unit as i32);
        assert_eq!(
            spore_bindings_add_operation(
                bindings,
                c"post".as_ptr(),
                ptr::null(),
                0,
                unit_ty,
                None,
                ptr::null_mut(),
                Some(count_op_ctx_drop),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        assert_eq!(OP_CTX_DROPS.load(Ordering::SeqCst), 1);
        spore_error_free(err);

        assert_eq!(
            spore_bindings_add_operation(
                bindings,
                c"post".as_ptr(),
                ptr::null(),
                0,
                unit_ty,
                Some(noop_op),
                ptr::null_mut(),
                Some(count_op_ctx_drop),
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let provider_c = CString::new(provider_root.to_str().unwrap()).unwrap();
        let wrong_origin = SporeOrigin {
            root: provider_c.as_ptr(),
            package: c"wrong".as_ptr(),
            version: c"0.0.1-alpha.1".as_ptr(),
            module: c"queue".as_ptr(),
            target: c"event-loop-v1".as_ptr(),
        };
        let mut prog = ptr::null_mut();
        assert_eq!(
            spore_checked_link(
                &raw mut checked,
                &raw const wrong_origin,
                &raw mut bindings,
                &raw mut prog,
                &raw mut err,
            ),
            SporeStatus::ErrOriginMismatch
        );
        assert!(checked.is_null());
        assert!(bindings.is_null());
        assert_eq!(OP_CTX_DROPS.load(Ordering::SeqCst), 2);
        spore_error_free(err);

        // Link failure due to missing/mismatched bindings.
        assert_eq!(
            spore_checked_load(events_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );
        let mut empty_bindings = spore_bindings_new();
        let ok_origin = SporeOrigin {
            root: provider_c.as_ptr(),
            package: c"mailbox".as_ptr(),
            version: c"0.0.1-alpha.1".as_ptr(),
            module: c"queue".as_ptr(),
            target: c"event-loop-v1".as_ptr(),
        };
        assert_eq!(
            spore_checked_link(
                &raw mut checked,
                &raw const ok_origin,
                &raw mut empty_bindings,
                &raw mut prog,
                &raw mut err,
            ),
            SporeStatus::ErrLink
        );
        spore_error_free(err);

        // Test bad poll kinds and wrong ABI version on instantiate.
        let services_c = CString::new(services_root.to_str().unwrap()).unwrap();
        let services_prov_c = CString::new(services_provider.to_str().unwrap()).unwrap();
        for mode in [1usize, 2, 3, 4] {
            let mut s_checked = ptr::null_mut();
            assert_eq!(
                spore_checked_load(services_c.as_ptr(), &raw mut s_checked, &raw mut err),
                SporeStatus::Ok
            );
            let mut b = spore_bindings_new();
            let int_ty = spore_abi_primitive(SporeAbiKind::Int as i32);
            let bytes_ty = spore_abi_primitive(SporeAbiKind::Bytes as i32);
            let handle_ty = spore_abi_primitive(SporeAbiKind::Handle as i32);
            let hr_bytes = spore_abi_handle_result(bytes_ty);
            let hr_unit = spore_abi_handle_result(unit_ty);
            assert_eq!(
                spore_bindings_add_export(b, c"run".as_ptr(), ptr::null(), 0, int_ty, &raw mut err),
                SporeStatus::Ok
            );
            assert_eq!(
                spore_bindings_add_operation(
                    b,
                    c"open".as_ptr(),
                    [bytes_ty as *const SporeAbiType].as_ptr(),
                    1,
                    handle_ty,
                    Some(bad_poll_op),
                    mode as *mut c_void,
                    None,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );
            assert_eq!(
                spore_bindings_add_operation(
                    b,
                    c"read".as_ptr(),
                    [handle_ty as *const SporeAbiType].as_ptr(),
                    1,
                    hr_bytes,
                    Some(noop_op),
                    ptr::null_mut(),
                    None,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );
            assert_eq!(
                spore_bindings_add_operation(
                    b,
                    c"close".as_ptr(),
                    [handle_ty as *const SporeAbiType].as_ptr(),
                    1,
                    hr_unit,
                    Some(noop_op),
                    ptr::null_mut(),
                    None,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );
            assert_eq!(
                spore_bindings_add_operation(
                    b,
                    c"tick".as_ptr(),
                    ptr::null(),
                    0,
                    int_ty,
                    Some(bad_poll_op),
                    mode as *mut c_void,
                    None,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );
            let s_origin = SporeOrigin {
                root: services_prov_c.as_ptr(),
                package: c"memory".as_ptr(),
                version: c"0.0.1-alpha.1".as_ptr(),
                module: c"native".as_ptr(),
                target: c"memory-v1".as_ptr(),
            };
            let mut s_prog = ptr::null_mut();
            assert_eq!(
                spore_checked_link(
                    &raw mut s_checked,
                    &raw const s_origin,
                    &raw mut b,
                    &raw mut s_prog,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );

            let mut inst = ptr::null_mut();
            if mode == 1 {
                let bad_ops = SporeOps {
                    abi_version: 0xFFFF_0000,
                    env: ptr::null_mut(),
                    drop_env: None,
                };
                assert_eq!(
                    spore_program_instantiate(
                        s_prog,
                        &raw const bad_ops,
                        &raw mut inst,
                        &raw mut err,
                    ),
                    SporeStatus::ErrInvalidArg
                );
                spore_error_free(err);
            }
            let ok_ops = SporeOps {
                abi_version: SPORE_CABI_VERSION,
                env: ptr::null_mut(),
                drop_env: Some(count_env_drop),
            };
            assert_eq!(
                spore_program_instantiate(s_prog, &raw const ok_ops, &raw mut inst, &raw mut err),
                SporeStatus::Ok
            );
            let mut progress = SporeProgress {
                kind: SporeProgressKind::Returned,
                value: ptr::null_mut(),
                wake: ptr::null_mut(),
            };
            let st = spore_instance_start(
                inst,
                c"run".as_ptr(),
                ptr::null(),
                0,
                &raw mut progress,
                &raw mut err,
            );
            if mode == 2 {
                assert_eq!(st, SporeStatus::ErrRuntime);
            } else {
                // `examples/services` calls `open` or `tick` synchronously and propagates the error.
                assert_eq!(st, SporeStatus::ErrRuntime);
            }
            spore_error_free(err);
            spore_instance_free(inst);
            spore_program_free(s_prog);
            spore_abi_free(int_ty);
            spore_abi_free(bytes_ty);
            spore_abi_free(handle_ty);
            spore_abi_free(hr_bytes);
            spore_abi_free(hr_unit);
        }
        assert_eq!(ENV_DROPS.load(Ordering::SeqCst), 4);
        assert!(spore_instance_env(ptr::null()).is_null());
        assert!(spore_instance_pending_wake(ptr::null()).is_null());
        assert!(spore_wake_clone(ptr::null()).is_null());
        assert!(!spore_wake_eq(ptr::null(), ptr::null()));
        spore_wake_free(ptr::null_mut());
        spore_abi_free(unit_ty);
    }
}

#[cfg(unix)]
fn find_spore_cabi_lib_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let deps_dir = exe.parent().unwrap();
    let target_dir = deps_dir.parent().unwrap();
    let lib_name = if cfg!(target_os = "macos") {
        "libspore_cabi.dylib"
    } else {
        "libspore_cabi.so"
    };
    for candidate in [target_dir, deps_dir] {
        if candidate.join(lib_name).exists() {
            return candidate.to_path_buf();
        }
    }
    panic!(
        "could not find {lib_name} in {} or {}",
        target_dir.display(),
        deps_dir.display()
    );
}

#[cfg(unix)]
fn compile_c_host(source: &Path, extra_include: Option<&Path>, out_bin: &Path) {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let include_dir = crate_root.join("include");
    let lib_dir = find_spore_cabi_lib_dir();
    let rpath_arg = format!("-Wl,-rpath,{}", lib_dir.display());
    let mut cmd = Command::new("cc");
    cmd.args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic"])
        .arg("-I")
        .arg(&include_dir);
    if let Some(extra) = extra_include {
        cmd.arg("-I").arg(extra);
    }
    let output = cmd
        .arg(source)
        .arg("-L")
        .arg(&lib_dir)
        .arg(&rpath_arg)
        .arg("-lspore_cabi")
        .arg("-o")
        .arg(out_bin)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cc failed for {}:\nstdout: {}\nstderr: {}",
        source.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn c11_events_host_drives_concurrent_wakes() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = crate_root.join("../..");
    let events_root = repo_root.join("examples/events");
    let provider_root = events_root.join("mailbox").canonicalize().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("events_host");
    compile_c_host(&crate_root.join("tests/c_hosts/events_host.c"), None, &bin);
    let out = Command::new(&bin)
        .arg(&events_root)
        .arg(&provider_root)
        .args(["1", "2", "3"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "events_host failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "[[\"1\",\"3\"],[\"2\"]]\n"
    );
}

#[cfg(unix)]
#[test]
fn c11_resources_host_uses_generated_header_and_generational_handles() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = crate_root.join("../..");
    let services_root = repo_root.join("examples/services");
    let provider_root = services_root.join("memory").canonicalize().unwrap();
    let temp = tempfile::tempdir().unwrap();

    unsafe {
        let mut checked = ptr::null_mut();
        let mut err = ptr::null_mut();
        let s_c = CString::new(services_root.to_str().unwrap()).unwrap();
        assert_eq!(
            spore_checked_load(s_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );
        let mut header_ptr = ptr::null_mut();
        let mut header_len = 0usize;
        assert_eq!(
            spore_checked_emit_c_header(
                checked,
                c"memory".as_ptr(),
                &raw mut header_ptr,
                &raw mut header_len,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let header = CStr::from_ptr(header_ptr).to_str().unwrap().to_owned();
        assert_eq!(header.len(), header_len);
        spore_string_free(header_ptr);
        spore_checked_free(checked);
        fs::write(temp.path().join("generated_memory.h"), header).unwrap();
    }

    let bin = temp.path().join("resources_host");
    compile_c_host(
        &crate_root.join("tests/c_hosts/resources_host.c"),
        Some(temp.path()),
        &bin,
    );
    let out = Command::new(&bin)
        .arg(&services_root)
        .arg(&provider_root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "resources_host failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "320\topen,close,stale,open,stale,tick,read,close\t20,0,255\t2:2\n"
    );

    if Command::new("c++").arg("--version").output().is_ok() {
        let probe = temp.path().join("cpp_check.cpp");
        fs::write(
            &probe,
            "#include \"spore.h\"\n#include \"generated_memory.h\"\nint main() { return 0; }\n",
        )
        .unwrap();
        let cpp = Command::new("c++")
            .args(["-std=c++17", "-Wall", "-Wextra", "-Werror", "-fsyntax-only"])
            .arg("-I")
            .arg(crate_root.join("include"))
            .arg("-I")
            .arg(temp.path())
            .arg(&probe)
            .output()
            .unwrap();
        assert!(
            cpp.status.success(),
            "C++ header syntax check failed: {}",
            String::from_utf8_lossy(&cpp.stderr)
        );
    }
}

#[test]
fn standalone_platform_emits_header_with_abi_guard_and_rejects_link() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let memory_root = crate_root
        .join("../../examples/services/memory")
        .canonicalize()
        .unwrap();
    let memory_c = CString::new(memory_root.to_str().unwrap()).unwrap();

    unsafe {
        let mut checked = ptr::null_mut();
        let mut err = ptr::null_mut();
        assert_eq!(
            spore_checked_load(memory_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );
        assert!(err.is_null());

        let mut header_ptr = ptr::null_mut();
        let mut header_len = 0usize;
        assert_eq!(
            spore_checked_emit_c_header(
                checked,
                c"memory".as_ptr(),
                &raw mut header_ptr,
                &raw mut header_len,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let header = CStr::from_ptr(header_ptr).to_str().unwrap().to_owned();
        assert_eq!(header.len(), header_len);
        assert!(header.contains("SPORE_CABI_VERSION_MAJOR != 0u"));
        assert!(header.contains("typedef struct MemoryHostOps"));
        spore_string_free(header_ptr);

        let mut origin = SporeOrigin {
            root: ptr::null(),
            package: ptr::null(),
            version: ptr::null(),
            module: ptr::null(),
            target: ptr::null(),
        };
        assert_eq!(
            spore_checked_origin(checked, &raw mut origin, &raw mut err),
            SporeStatus::Ok
        );
        let mut bindings = spore_bindings_new();
        let mut prog = ptr::null_mut();
        assert_eq!(
            spore_checked_link(
                &raw mut checked,
                &raw const origin,
                &raw mut bindings,
                &raw mut prog,
                &raw mut err,
            ),
            SporeStatus::ErrLink
        );
        assert!(checked.is_null());
        assert!(bindings.is_null());
        assert!(prog.is_null());
        spore_error_free(err);
    }
}
