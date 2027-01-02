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
        assert_eq!(
            CStr::from_ptr(spore_status_name(SporeStatus::Ok as i32))
                .to_str()
                .unwrap(),
            "SPORE_OK"
        );
        assert_eq!(
            CStr::from_ptr(spore_status_name(SporeStatus::ErrPending as i32))
                .to_str()
                .unwrap(),
            "SPORE_ERR_PENDING"
        );
        assert_eq!(
            CStr::from_ptr(spore_status_name(999)).to_str().unwrap(),
            "SPORE_STATUS_UNKNOWN"
        );

        assert_eq!(spore_abi_kind(ptr::null()), SporeAbiKind::Invalid);
        assert!(spore_abi_handle_result_ok(ptr::null()).is_null());
        assert!(spore_abi_handle_result(ptr::null()).is_null());
        assert!(spore_abi_option_some(ptr::null()).is_null());
        assert!(spore_abi_option(ptr::null()).is_null());
        assert!(spore_abi_primitive(7).is_null());
        assert!(spore_abi_primitive(9).is_null());
        assert!(spore_abi_primitive(99).is_null());

        let bytes = spore_abi_primitive(SporeAbiKind::Bytes as i32);
        assert!(!bytes.is_null());
        assert_eq!(spore_abi_kind(bytes), SporeAbiKind::Bytes);
        assert!(spore_abi_handle_result_ok(bytes).is_null());
        assert!(spore_abi_option_some(bytes).is_null());

        let opt = spore_abi_option(bytes);
        assert!(!opt.is_null());
        assert_eq!(spore_abi_kind(opt), SporeAbiKind::Option);
        let opt_inner = spore_abi_option_some(opt);
        assert_eq!(spore_abi_kind(opt_inner), SporeAbiKind::Bytes);

        let res = spore_abi_handle_result(bytes);
        assert!(!res.is_null());
        assert_eq!(spore_abi_kind(res), SporeAbiKind::HandleResult);
        let inner = spore_abi_handle_result_ok(res);
        assert_eq!(spore_abi_kind(inner), SporeAbiKind::Bytes);

        for kind in [0, 1, 2, 3, 4, 5, 6, 8] {
            let ty = spore_abi_primitive(kind);
            assert!(!ty.is_null());
            assert_eq!(spore_abi_kind(ty) as i32, kind);
            spore_abi_free(ty);
        }

        spore_abi_free(opt);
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
        let mut u64_out = 0u64;
        assert_eq!(spore_value_as_u64(big_u, &raw mut u64_out), SporeStatus::Ok);
        assert_eq!(u64_out, u64::MAX);
        assert_eq!(
            spore_value_as_int_decimal(big_u, &raw mut digits_ptr, &raw mut digits_len),
            SporeStatus::Ok
        );
        assert_eq!(
            CStr::from_ptr(digits_ptr).to_str().unwrap(),
            u64::MAX.to_string()
        );
        spore_value_free(big_u);

        let neg_i = spore_value_i64(-1);
        assert_eq!(
            spore_value_as_u64(neg_i, &raw mut u64_out),
            SporeStatus::ErrInvalidArg
        );
        spore_value_free(neg_i);

        let fv = spore_value_f64(-3.5);
        assert_eq!(spore_value_kind(fv), SporeAbiKind::Float);
        let mut f64_out = 0.0_f64;
        assert_eq!(spore_value_as_f64(fv, &raw mut f64_out), SporeStatus::Ok);
        assert_eq!(f64_out, -3.5);
        let mut f64_bits = 0u64;
        assert_eq!(
            spore_value_as_f64_bits(fv, &raw mut f64_bits),
            SporeStatus::Ok
        );
        assert_eq!(f64_bits, (-3.5_f64).to_bits());
        spore_value_free(fv);

        let nan_bits = 0x7ff8_0000_0000_0042_u64;
        let nan_v = spore_value_f64_bits(nan_bits);
        assert_eq!(
            spore_value_as_f64_bits(nan_v, &raw mut f64_bits),
            SporeStatus::Ok
        );
        assert_eq!(f64_bits, nan_bits);
        spore_value_free(nan_v);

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
            SporeStatus::Ok
        );
        assert_eq!(s_len, 3);
        assert_eq!(
            std::slice::from_raw_parts(s_ptr.cast::<u8>(), s_len),
            b"a\0b"
        );
        assert_eq!(*s_ptr.add(s_len), 0);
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

        let float_ty = spore_abi_primitive(SporeAbiKind::Float as i32);
        let opt_none = spore_value_none(float_ty, &raw mut err);
        assert_eq!(spore_value_kind(opt_none), SporeAbiKind::Option);
        let mut is_some = true;
        assert_eq!(
            spore_value_option_is_some(opt_none, &raw mut is_some),
            SporeStatus::Ok
        );
        assert!(!is_some);
        let mut some_borrowed = ptr::null();
        assert_eq!(
            spore_value_option_some(opt_none, &raw mut some_borrowed),
            SporeStatus::ErrInvalidArg
        );
        spore_value_free(opt_none);

        let inner_f = spore_value_f64(2.25);
        let opt_some = spore_value_some(inner_f, &raw mut err);
        spore_value_free(inner_f);
        assert_eq!(
            spore_value_option_is_some(opt_some, &raw mut is_some),
            SporeStatus::Ok
        );
        assert!(is_some);
        assert_eq!(
            spore_value_option_some(opt_some, &raw mut some_borrowed),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_value_as_f64(some_borrowed, &raw mut f64_out),
            SporeStatus::Ok
        );
        assert_eq!(f64_out, 2.25);
        spore_value_free(opt_some);
        spore_abi_free(float_ty);
    }
}

#[test]
fn resource_table_enforces_leases_generations_and_destructors() {
    DROP_COUNT.store(0, Ordering::SeqCst);
    unsafe {
        let table = spore_resources_new();
        let other = spore_resources_new();
        assert_eq!(spore_resources_len(table), 0);
        assert_eq!(spore_resources_len(ptr::null()), 0);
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
        assert_eq!(spore_resources_len(table), 1);

        let mut tmp_lease = ptr::null_mut();
        assert_eq!(
            spore_resources_acquire(table, h1, &raw mut tmp_lease, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_resources_try_close(table, h1, &raw mut err),
            SporeStatus::ErrPending
        );
        spore_error_free(err);
        assert_eq!(spore_resources_len(table), 1);
        spore_lease_free(tmp_lease);
        assert_eq!(
            spore_resources_try_close(table, h1, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(spore_resources_len(table), 0);
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 1);
        assert_eq!(
            spore_resources_try_close(table, h1, &raw mut err),
            SporeStatus::ErrStaleHandle
        );
        spore_error_free(err);
        spore_handle_free(h1);

        DROP_COUNT.store(0, Ordering::SeqCst);
        h1 = ptr::null_mut();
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
        assert_eq!(spore_resources_len(table), 1);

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

unsafe extern "C" fn float_scale_op(
    env: *mut c_void,
    _op_ctx: *mut c_void,
    args: *const *const SporeValue,
    argc: usize,
    wake: *const SporeWake,
) -> SporePollResult {
    unsafe {
        assert_eq!(argc, 2);
        let slice = std::slice::from_raw_parts(args, argc);
        let mut x = 0.0_f64;
        assert_eq!(spore_value_as_f64(slice[0], &raw mut x), SporeStatus::Ok);
        let mut has_factor = false;
        assert_eq!(
            spore_value_option_is_some(slice[1], &raw mut has_factor),
            SporeStatus::Ok
        );
        if !has_factor {
            let float_ty = spore_abi_primitive(SporeAbiKind::Float as i32);
            let none = spore_value_none(float_ty, ptr::null_mut());
            spore_abi_free(float_ty);
            return SporePollResult {
                kind: SporePollKind::Ready as i32,
                value: none,
                error_message: ptr::null(),
                error_len: 0,
            };
        }
        if x < 0.0 {
            let slot = &mut *env.cast::<*mut SporeWake>();
            *slot = spore_wake_clone(wake);
            assert_ne!(spore_wake_id(*slot), 0);
            return SporePollResult {
                kind: SporePollKind::Pending as i32,
                value: ptr::null_mut(),
                error_message: ptr::null(),
                error_len: 0,
            };
        }
        let mut inner_ptr = ptr::null();
        assert_eq!(
            spore_value_option_some(slice[1], &raw mut inner_ptr),
            SporeStatus::Ok
        );
        let mut factor = 0.0_f64;
        assert_eq!(
            spore_value_as_f64(inner_ptr, &raw mut factor),
            SporeStatus::Ok
        );
        let out = spore_value_f64(x * factor);
        let wrapped = spore_value_some(out, ptr::null_mut());
        spore_value_free(out);
        SporePollResult {
            kind: SporePollKind::Ready as i32,
            value: wrapped,
            error_message: ptr::null(),
            error_len: 0,
        }
    }
}

#[test]
fn float_option_instance_lifecycle_and_python_host_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    for (rel, content) in [
        (
            "spore.toml",
            r#"
[package]
name = "num-app"
version = "0.1.0"
type = "application"

[project]
platform = "num-pf"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[dependencies]
num-pf = { path = "platform" }
"#,
        ),
        (
            "src/main.sp",
            r#"
import api;
import numeric;

fn main(x: Option[numeric.F64]) ~> Option[numeric.F64] {
    match x {
        Option.None {} => Option[numeric.F64].None {},
        Option.Some { value: let v } => api.scale(v, x),
    }
}
"#,
        ),
        (
            "platform/spore.toml",
            r#"
[package]
name = "num-pf"
version = "0.1.0"
type = "platform"

[platform]
contract-module = "bridge"
adapter-function = "connect"
host-module = "native"
exposes = ["api"]
target = "num-v1"

[platform.c-abi]
prefix = "num_pf"
"#,
        ),
        (
            "platform/src/native.sp",
            "import numeric;\npub extern fn scale(x: numeric.F64, factor: Option[numeric.F64]) ~> Option[numeric.F64];\n",
        ),
        (
            "platform/src/api.sp",
            "import native;\nimport numeric;\npub open static App = Option[numeric.F64] ~> Option[numeric.F64];\npub fn scale(x: numeric.F64, factor: Option[numeric.F64]) ~> Option[numeric.F64] { native.scale(x, factor) }\n",
        ),
        (
            "platform/src/bridge.sp",
            "import api;\nimport numeric;\ntype Exports { pub field eval: Option[numeric.F64] ~> Option[numeric.F64]; }\nfn connect(app: api.App) -> Exports { Exports { eval: app } }\n",
        ),
    ] {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }

    unsafe {
        let dir_c = CString::new(dir.path().to_str().unwrap()).unwrap();
        let mut checked = ptr::null_mut();
        let mut err = ptr::null_mut();
        assert_eq!(
            spore_checked_load(dir_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );

        let float_ty = spore_abi_primitive(SporeAbiKind::Float as i32);
        let opt_float = spore_abi_option(float_ty);

        let mut bindings = spore_bindings_new();
        let exp_inputs = [opt_float as *const SporeAbiType];
        assert_eq!(
            spore_bindings_add_export(
                bindings,
                c"eval".as_ptr(),
                exp_inputs.as_ptr(),
                1,
                opt_float,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let op_inputs = [
            float_ty as *const SporeAbiType,
            opt_float as *const SporeAbiType,
        ];
        assert_eq!(
            spore_bindings_add_operation(
                bindings,
                c"scale".as_ptr(),
                op_inputs.as_ptr(),
                2,
                opt_float,
                Some(float_scale_op),
                ptr::null_mut(),
                None,
                &raw mut err,
            ),
            SporeStatus::Ok
        );

        // Logical mismatch on root == NULL fails cleanly.
        let bad_origin = SporeOrigin {
            root: ptr::null(),
            package: c"num-pf".as_ptr(),
            version: c"0.1.0".as_ptr(),
            module: c"native".as_ptr(),
            target: c"wrong-target".as_ptr(),
        };
        let mut prog = ptr::null_mut();
        assert_eq!(
            spore_checked_link(
                &raw mut checked,
                &raw const bad_origin,
                &raw mut bindings,
                &raw mut prog,
                &raw mut err,
            ),
            SporeStatus::ErrOriginMismatch
        );
        spore_error_free(err);

        // Reload and link with origin.root == NULL.
        assert_eq!(
            spore_checked_load(dir_c.as_ptr(), &raw mut checked, &raw mut err),
            SporeStatus::Ok
        );
        bindings = spore_bindings_new();
        assert_eq!(
            spore_bindings_add_export(
                bindings,
                c"eval".as_ptr(),
                exp_inputs.as_ptr(),
                1,
                opt_float,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_bindings_add_operation(
                bindings,
                c"scale".as_ptr(),
                op_inputs.as_ptr(),
                2,
                opt_float,
                Some(float_scale_op),
                ptr::null_mut(),
                None,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let logical_origin = SporeOrigin {
            root: ptr::null(),
            package: c"num-pf".as_ptr(),
            version: c"0.1.0".as_ptr(),
            module: c"native".as_ptr(),
            target: c"num-v1".as_ptr(),
        };
        assert_eq!(
            spore_checked_link(
                &raw mut checked,
                &raw const logical_origin,
                &raw mut bindings,
                &raw mut prog,
                &raw mut err,
            ),
            SporeStatus::Ok
        );

        let mut pending_wake: *mut SporeWake = ptr::null_mut();
        let ops = SporeOps {
            abi_version: SPORE_CABI_VERSION,
            env: (&raw mut pending_wake).cast(),
            drop_env: None,
        };
        let mut inst = ptr::null_mut();
        assert_eq!(
            spore_program_instantiate(prog, &raw const ops, &raw mut inst, &raw mut err),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_instance_state(ptr::null()),
            SporeInstanceState::Invalid
        );
        assert_eq!(spore_instance_state(inst), SporeInstanceState::Idle);
        assert_eq!(spore_wake_id(ptr::null()), 0);

        // Synchronous call with Some(4.0) returns Some(16.0).
        let four = spore_value_f64(4.0);
        let some_four = spore_value_some(four, &raw mut err);
        spore_value_free(four);
        let sync_args = [some_four as *const SporeValue];
        let mut sync_out = ptr::null_mut();
        assert_eq!(
            spore_instance_call_sync(
                inst,
                c"eval".as_ptr(),
                sync_args.as_ptr(),
                1,
                &raw mut sync_out,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let mut got_some = ptr::null();
        assert_eq!(
            spore_value_option_some(sync_out, &raw mut got_some),
            SporeStatus::Ok
        );
        let mut got_f64 = 0.0_f64;
        assert_eq!(
            spore_value_as_f64(got_some, &raw mut got_f64),
            SporeStatus::Ok
        );
        assert_eq!(got_f64, 16.0);
        spore_value_free(sync_out);
        spore_value_free(some_four);

        // Call with None returns None synchronously.
        let none_arg = spore_value_none(float_ty, &raw mut err);
        let none_args = [none_arg as *const SporeValue];
        assert_eq!(
            spore_instance_call_sync(
                inst,
                c"eval".as_ptr(),
                none_args.as_ptr(),
                1,
                &raw mut sync_out,
                &raw mut err,
            ),
            SporeStatus::Ok
        );
        let mut is_some = true;
        assert_eq!(
            spore_value_option_is_some(sync_out, &raw mut is_some),
            SporeStatus::Ok
        );
        assert!(!is_some);
        spore_value_free(sync_out);
        spore_value_free(none_arg);

        // Negative float suspends under call_sync and transitions to Waiting.
        let neg = spore_value_f64(-2.0);
        let some_neg = spore_value_some(neg, &raw mut err);
        spore_value_free(neg);
        let wait_args = [some_neg as *const SporeValue];
        assert_eq!(
            spore_instance_call_sync(
                inst,
                c"eval".as_ptr(),
                wait_args.as_ptr(),
                1,
                &raw mut sync_out,
                &raw mut err,
            ),
            SporeStatus::ErrPending
        );
        assert!(sync_out.is_null());
        spore_error_free(err);
        spore_value_free(some_neg);
        assert_eq!(spore_instance_state(inst), SporeInstanceState::Waiting);
        assert!(!pending_wake.is_null());

        let half = spore_value_f64(0.5);
        let some_half = spore_value_some(half, &raw mut err);
        spore_value_free(half);
        let mut progress = SporeProgress {
            kind: SporeProgressKind::Returned,
            value: ptr::null_mut(),
            wake: ptr::null_mut(),
        };
        assert_eq!(
            spore_instance_resume(
                inst,
                pending_wake,
                some_half,
                &raw mut progress,
                &raw mut err
            ),
            SporeStatus::Ok
        );
        assert_eq!(progress.kind, SporeProgressKind::Returned);
        assert_eq!(
            spore_value_option_some(progress.value, &raw mut got_some),
            SporeStatus::Ok
        );
        assert_eq!(
            spore_value_as_f64(got_some, &raw mut got_f64),
            SporeStatus::Ok
        );
        assert_eq!(got_f64, 0.5);
        spore_progress_free(&raw mut progress);
        spore_progress_free(ptr::null_mut());
        assert!(progress.value.is_null());
        assert!(progress.wake.is_null());
        spore_value_free(some_half);
        spore_wake_free(pending_wake);

        assert_eq!(spore_instance_close(inst, &raw mut err), SporeStatus::Ok);
        assert_eq!(spore_instance_state(inst), SporeInstanceState::Closed);

        spore_instance_free(inst);
        spore_program_free(prog);
        spore_abi_free(opt_float);
        spore_abi_free(float_ty);
    }

    #[cfg(unix)]
    if Command::new("python3").arg("--version").output().is_ok() {
        let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let lib_dir = find_spore_cabi_lib_dir();
        let lib_name = if cfg!(target_os = "macos") {
            "libspore_cabi.dylib"
        } else {
            "libspore_cabi.so"
        };
        let lib_path = lib_dir.join(lib_name);
        let services_root = crate_root.join("../../examples/services");
        let py_out = Command::new("python3")
            .arg("-I")
            .arg(crate_root.join("tests/python_host.py"))
            .arg(&lib_path)
            .arg(&services_root)
            .output()
            .unwrap();
        assert!(
            py_out.status.success(),
            "python_host failed: stdout={} stderr={}",
            String::from_utf8_lossy(&py_out.stdout),
            String::from_utf8_lossy(&py_out.stderr)
        );
        assert_eq!(String::from_utf8(py_out.stdout).unwrap(), "320\n");
    }
}

unsafe extern "C" fn drop_local_counter(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: test passes a valid pointer to `AtomicUsize` living through the call.
        let counter = unsafe { &*(ptr as *const AtomicUsize) };
        counter.fetch_add(1, Ordering::SeqCst);
    }
}

#[repr(C)]
struct ReentrantState {
    instance: *mut SporeInstance,
    reentrant_status: SporeStatus,
    env_ok: bool,
    state_inside: SporeInstanceState,
}

unsafe extern "C" fn reentrant_open_op(
    env: *mut c_void,
    _op_ctx: *mut c_void,
    _args: *const *const SporeValue,
    _argc: usize,
    _wake: *const SporeWake,
) -> SporePollResult {
    // SAFETY: `env` points to `ReentrantState` on the test stack for the call duration.
    let st = unsafe { &mut *(env as *mut ReentrantState) };
    let mut inner_progress = SporeProgress {
        kind: SporeProgressKind::Returned,
        value: ptr::null_mut(),
        wake: ptr::null_mut(),
    };
    let mut inner_err = ptr::null_mut();
    st.env_ok = unsafe { spore_instance_env(st.instance) == env };
    st.state_inside = unsafe { spore_instance_state(st.instance) };
    st.reentrant_status = unsafe {
        spore_instance_start(
            st.instance,
            c"run".as_ptr(),
            ptr::null(),
            0,
            &raw mut inner_progress,
            &raw mut inner_err,
        )
    };
    unsafe { spore_error_free(inner_err) };
    SporePollResult {
        kind: SporePollKind::Error as i32,
        value: ptr::null_mut(),
        error_message: c"stop after reentrant probe".as_ptr(),
        error_len: 0,
    }
}

unsafe extern "C" fn noop_op_out(
    _env: *mut c_void,
    _op_ctx: *mut c_void,
    _args: *const *const SporeValue,
    _argc: usize,
    _wake: *const SporeWake,
    out_result: *mut SporePollResult,
) {
    unsafe {
        *out_result = SporePollResult {
            kind: SporePollKind::Ready as i32,
            value: spore_value_unit(),
            error_message: ptr::null(),
            error_len: 0,
        };
    }
}

#[test]
fn error_paths_drop_op_ctx_and_env_exactly_once_and_block_reentrancy() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let services_root = repo.join("examples/services");
    let services_prov = services_root.join("memory").canonicalize().unwrap();
    let services_c = CString::new(services_root.to_str().unwrap()).unwrap();
    let services_prov_c = CString::new(services_prov.to_str().unwrap()).unwrap();

    unsafe {
        let mut err = ptr::null_mut();
        let unit_ty = spore_abi_primitive(SporeAbiKind::Unit as i32);
        let int_ty = spore_abi_primitive(SporeAbiKind::Int as i32);
        let bytes_ty = spore_abi_primitive(SporeAbiKind::Bytes as i32);
        let handle_ty = spore_abi_primitive(SporeAbiKind::Handle as i32);
        let hr_bytes = spore_abi_handle_result(bytes_ty);
        let hr_unit = spore_abi_handle_result(unit_ty);

        // 1. op_ctx dropped once on null bindings, null name, bad signature, and _out error paths.
        let c1 = AtomicUsize::new(0);
        assert_eq!(
            spore_bindings_add_operation(
                ptr::null_mut(),
                c"post".as_ptr(),
                ptr::null(),
                0,
                unit_ty,
                Some(noop_op),
                (&raw const c1) as *mut c_void,
                Some(drop_local_counter),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(c1.load(Ordering::SeqCst), 1);

        let b_temp = spore_bindings_new();
        let c2 = AtomicUsize::new(0);
        assert_eq!(
            spore_bindings_add_operation(
                b_temp,
                ptr::null(),
                ptr::null(),
                0,
                unit_ty,
                Some(noop_op),
                (&raw const c2) as *mut c_void,
                Some(drop_local_counter),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(c2.load(Ordering::SeqCst), 1);

        let c3 = AtomicUsize::new(0);
        assert_eq!(
            spore_bindings_add_operation(
                b_temp,
                c"post".as_ptr(),
                ptr::null(),
                1,
                unit_ty,
                Some(noop_op),
                (&raw const c3) as *mut c_void,
                Some(drop_local_counter),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(c3.load(Ordering::SeqCst), 1);

        let c4 = AtomicUsize::new(0);
        assert_eq!(
            spore_bindings_add_operation_out(
                b_temp,
                ptr::null(),
                ptr::null(),
                0,
                unit_ty,
                Some(noop_op_out),
                (&raw const c4) as *mut c_void,
                Some(drop_local_counter),
                &raw mut err,
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(c4.load(Ordering::SeqCst), 1);
        spore_bindings_free(b_temp);

        // 2. drop_env runs unconditionally on instantiate errors (null program, null out_instance, bad abi).
        let e1 = AtomicUsize::new(0);
        let mut out_inst = ptr::null_mut();
        let e1_ops = SporeOps {
            abi_version: SPORE_CABI_VERSION,
            env: (&raw const e1) as *mut c_void,
            drop_env: Some(drop_local_counter),
        };
        assert_eq!(
            spore_program_instantiate(
                ptr::null(),
                &raw const e1_ops,
                &raw mut out_inst,
                &raw mut err
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(e1.load(Ordering::SeqCst), 1);

        // Build valid program for bad abi_version / null out_instance / re-entrancy checks.
        let mut s_checked = ptr::null_mut();
        assert_eq!(
            spore_checked_load(services_c.as_ptr(), &raw mut s_checked, &raw mut err),
            SporeStatus::Ok
        );
        let mut b = spore_bindings_new();
        assert_eq!(
            spore_bindings_add_export(b, c"run".as_ptr(), ptr::null(), 0, int_ty, &raw mut err),
            SporeStatus::Ok
        );
        for (op, ins, res, cb) in [
            (
                "open",
                vec![bytes_ty as *const SporeAbiType],
                handle_ty,
                reentrant_open_op as SporeOperationFn,
            ),
            (
                "read",
                vec![handle_ty as *const SporeAbiType],
                hr_bytes,
                noop_op as SporeOperationFn,
            ),
            (
                "close",
                vec![handle_ty as *const SporeAbiType],
                hr_unit,
                noop_op as SporeOperationFn,
            ),
            ("tick", vec![], int_ty, noop_op as SporeOperationFn),
        ] {
            let op_c = CString::new(op).unwrap();
            let ins_ptr = if ins.is_empty() {
                ptr::null()
            } else {
                ins.as_ptr()
            };
            assert_eq!(
                spore_bindings_add_operation(
                    b,
                    op_c.as_ptr(),
                    ins_ptr,
                    ins.len(),
                    res,
                    Some(cb),
                    ptr::null_mut(),
                    None,
                    &raw mut err,
                ),
                SporeStatus::Ok
            );
        }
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
                &raw mut err
            ),
            SporeStatus::Ok
        );

        let e2 = AtomicUsize::new(0);
        let e2_ops = SporeOps {
            abi_version: SPORE_CABI_VERSION,
            env: (&raw const e2) as *mut c_void,
            drop_env: Some(drop_local_counter),
        };
        assert_eq!(
            spore_program_instantiate(s_prog, &raw const e2_ops, ptr::null_mut(), &raw mut err),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(e2.load(Ordering::SeqCst), 1);

        let e3 = AtomicUsize::new(0);
        let bad_abi_ops = SporeOps {
            abi_version: 0xFFFF_0000,
            env: (&raw const e3) as *mut c_void,
            drop_env: Some(drop_local_counter),
        };
        assert_eq!(
            spore_program_instantiate(
                s_prog,
                &raw const bad_abi_ops,
                &raw mut out_inst,
                &raw mut err
            ),
            SporeStatus::ErrInvalidArg
        );
        spore_error_free(err);
        assert_eq!(e3.load(Ordering::SeqCst), 1);

        // 3. Re-entrancy into the active SporeInstance from a host callback returns ErrInvalidArg.
        let mut reentrant = ReentrantState {
            instance: ptr::null_mut(),
            reentrant_status: SporeStatus::Ok,
            env_ok: false,
            state_inside: SporeInstanceState::Idle,
        };
        let ops = SporeOps {
            abi_version: SPORE_CABI_VERSION,
            env: (&raw mut reentrant) as *mut c_void,
            drop_env: None,
        };
        let mut inst = ptr::null_mut();
        assert_eq!(
            spore_program_instantiate(s_prog, &raw const ops, &raw mut inst, &raw mut err),
            SporeStatus::Ok
        );
        reentrant.instance = inst;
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
        assert_eq!(st, SporeStatus::ErrRuntime);
        spore_error_free(err);
        assert_eq!(reentrant.reentrant_status, SporeStatus::ErrInvalidArg);
        assert!(reentrant.env_ok);
        assert_eq!(reentrant.state_inside, SporeInstanceState::Invalid);

        spore_instance_free(inst);
        spore_program_free(s_prog);
        spore_abi_free(hr_unit);
        spore_abi_free(hr_bytes);
        spore_abi_free(handle_ty);
        spore_abi_free(bytes_ty);
        spore_abi_free(int_ty);
        spore_abi_free(unit_ty);
    }
}
