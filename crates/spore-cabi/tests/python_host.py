#!/usr/bin/env python3
"""Minimal Python ctypes host driving examples/services via libspore_cabi."""

import ctypes
import sys

SPORE_CABI_VERSION = 1
SPORE_OK = 0
SPORE_ERR_STALE_HANDLE = 7

SPORE_ABI_UNIT = 0
SPORE_ABI_INT = 2
SPORE_ABI_BYTES = 5
SPORE_ABI_HANDLE = 6

SPORE_POLL_READY = 0
SPORE_POLL_ERROR = 2

c_void_p = ctypes.c_void_p
c_char_p = ctypes.c_char_p
c_size_t = ctypes.c_size_t
c_int32 = ctypes.c_int32
c_int64 = ctypes.c_int64
c_uint8 = ctypes.c_uint8
c_uint32 = ctypes.c_uint32


class SporeOrigin(ctypes.Structure):
    _fields_ = [
        ("root", c_char_p),
        ("package", c_char_p),
        ("version", c_char_p),
        ("module", c_char_p),
        ("target", c_char_p),
    ]


class SporeOps(ctypes.Structure):
    _fields_ = [
        ("abi_version", c_uint32),
        ("env", c_void_p),
        ("drop_env", c_void_p),
    ]


class SporePollResult(ctypes.Structure):
    _fields_ = [
        ("kind", c_int32),
        ("value", c_void_p),
        ("error_message", c_char_p),
        ("error_len", c_size_t),
    ]


OP_OUT_FN = ctypes.CFUNCTYPE(
    None,
    c_void_p,
    c_void_p,
    ctypes.POINTER(c_void_p),
    c_size_t,
    c_void_p,
    ctypes.POINTER(SporePollResult),
)
DROP_FN = ctypes.CFUNCTYPE(None, c_void_p)


def set_ready_result(out_result, value_ptr):
    out_result[0].kind = SPORE_POLL_READY
    out_result[0].value = value_ptr
    out_result[0].error_message = None
    out_result[0].error_len = 0


def bind(lib):
    p = ctypes.POINTER
    lib.spore_error_free.argtypes = [c_void_p]
    lib.spore_abi_primitive.argtypes = [c_int32]
    lib.spore_abi_primitive.restype = c_void_p
    lib.spore_abi_handle_result.argtypes = [c_void_p]
    lib.spore_abi_handle_result.restype = c_void_p
    lib.spore_abi_free.argtypes = [c_void_p]

    lib.spore_value_unit.restype = c_void_p
    lib.spore_value_i64.argtypes = [c_int64]
    lib.spore_value_i64.restype = c_void_p
    lib.spore_value_bytes.argtypes = [p(c_uint8), c_size_t, p(c_void_p)]
    lib.spore_value_bytes.restype = c_void_p
    lib.spore_value_handle.argtypes = [c_void_p, p(c_void_p)]
    lib.spore_value_handle.restype = c_void_p
    lib.spore_value_handle_ok.argtypes = [c_void_p, p(c_void_p)]
    lib.spore_value_handle_ok.restype = c_void_p
    lib.spore_value_stale_handle.argtypes = [c_void_p, p(c_void_p)]
    lib.spore_value_stale_handle.restype = c_void_p
    lib.spore_value_as_i64.argtypes = [c_void_p, p(c_int64)]
    lib.spore_value_as_i64.restype = c_int32
    lib.spore_value_as_bytes.argtypes = [c_void_p, p(p(c_uint8)), p(c_size_t)]
    lib.spore_value_as_bytes.restype = c_int32
    lib.spore_value_as_handle.argtypes = [c_void_p, p(c_void_p)]
    lib.spore_value_as_handle.restype = c_int32
    lib.spore_value_free.argtypes = [c_void_p]
    lib.spore_handle_free.argtypes = [c_void_p]

    lib.spore_resources_new.restype = c_void_p
    lib.spore_resources_len.argtypes = [c_void_p]
    lib.spore_resources_len.restype = c_size_t
    lib.spore_resources_free.argtypes = [c_void_p]
    lib.spore_resources_insert.argtypes = [c_void_p, c_void_p, DROP_FN, p(c_void_p), p(c_void_p)]
    lib.spore_resources_insert.restype = c_int32
    lib.spore_resources_acquire.argtypes = [c_void_p, c_void_p, p(c_void_p), p(c_void_p)]
    lib.spore_resources_acquire.restype = c_int32
    lib.spore_lease_data.argtypes = [c_void_p]
    lib.spore_lease_data.restype = c_void_p
    lib.spore_lease_free.argtypes = [c_void_p]
    lib.spore_resources_try_close.argtypes = [c_void_p, c_void_p, p(c_void_p)]
    lib.spore_resources_try_close.restype = c_int32

    lib.spore_checked_load.argtypes = [c_char_p, p(c_void_p), p(c_void_p)]
    lib.spore_checked_load.restype = c_int32
    lib.spore_checked_free.argtypes = [c_void_p]
    lib.spore_bindings_new.restype = c_void_p
    lib.spore_bindings_add_export.argtypes = [c_void_p, c_char_p, p(c_void_p), c_size_t, c_void_p, p(c_void_p)]
    lib.spore_bindings_add_export.restype = c_int32
    lib.spore_bindings_add_operation_out.argtypes = [
        c_void_p, c_char_p, p(c_void_p), c_size_t, c_void_p, OP_OUT_FN, c_void_p, c_void_p, p(c_void_p)
    ]
    lib.spore_bindings_add_operation_out.restype = c_int32
    lib.spore_bindings_free.argtypes = [c_void_p]
    lib.spore_checked_link.argtypes = [p(c_void_p), p(SporeOrigin), p(c_void_p), p(c_void_p), p(c_void_p)]
    lib.spore_checked_link.restype = c_int32
    lib.spore_program_instantiate.argtypes = [c_void_p, p(SporeOps), p(c_void_p), p(c_void_p)]
    lib.spore_program_instantiate.restype = c_int32
    lib.spore_program_free.argtypes = [c_void_p]
    lib.spore_instance_call_sync.argtypes = [
        c_void_p, c_char_p, p(c_void_p), c_size_t, p(c_void_p), p(c_void_p)
    ]
    lib.spore_instance_call_sync.restype = c_int32
    lib.spore_instance_close.argtypes = [c_void_p, p(c_void_p)]
    lib.spore_instance_close.restype = c_int32
    lib.spore_instance_free.argtypes = [c_void_p]


def main() -> int:
    lib = ctypes.CDLL(sys.argv[1])
    bind(lib)

    table = lib.spore_resources_new()
    buffers = {}
    next_id = [1]

    @DROP_FN
    def on_drop(res_id):
        buffers.pop(res_id, None)

    @OP_OUT_FN
    def op_tick(_env, _ctx, _args, _argc, _wake, out_result):
        set_ready_result(out_result, lib.spore_value_i64(3))

    @OP_OUT_FN
    def op_open(_env, _ctx, args, argc, _wake, out_result):
        err = c_void_p()
        ptr = ctypes.POINTER(c_uint8)()
        length = c_size_t()
        assert argc == 1
        assert lib.spore_value_as_bytes(args[0], ctypes.byref(ptr), ctypes.byref(length)) == SPORE_OK
        raw = bytes(ptr[: length.value])
        rid = next_id[0]
        next_id[0] += 1
        buffers[rid] = raw
        handle = c_void_p()
        assert (
            lib.spore_resources_insert(table, rid, on_drop, ctypes.byref(handle), ctypes.byref(err))
            == SPORE_OK
        )
        val = lib.spore_value_handle(handle, ctypes.byref(err))
        lib.spore_handle_free(handle)
        set_ready_result(out_result, val)

    @OP_OUT_FN
    def op_read(_env, _ctx, args, argc, _wake, out_result):
        err = c_void_p()
        handle = c_void_p()
        assert argc == 1
        assert lib.spore_value_as_handle(args[0], ctypes.byref(handle)) == SPORE_OK
        lease = c_void_p()
        st = lib.spore_resources_acquire(table, handle, ctypes.byref(lease), ctypes.byref(err))
        lib.spore_handle_free(handle)
        if st == SPORE_ERR_STALE_HANDLE:
            lib.spore_error_free(err)
            bytes_ty = lib.spore_abi_primitive(SPORE_ABI_BYTES)
            stale = lib.spore_value_stale_handle(bytes_ty, ctypes.byref(err))
            lib.spore_abi_free(bytes_ty)
            set_ready_result(out_result, stale)
            return
        assert st == SPORE_OK
        raw = buffers[lib.spore_lease_data(lease)]
        arr = (c_uint8 * len(raw))(*raw) if raw else None
        payload = lib.spore_value_bytes(arr, len(raw), ctypes.byref(err))
        lib.spore_lease_free(lease)
        ok = lib.spore_value_handle_ok(payload, ctypes.byref(err))
        lib.spore_value_free(payload)
        set_ready_result(out_result, ok)

    @OP_OUT_FN
    def op_close(_env, _ctx, args, argc, _wake, out_result):
        err = c_void_p()
        handle = c_void_p()
        assert argc == 1
        assert lib.spore_value_as_handle(args[0], ctypes.byref(handle)) == SPORE_OK
        st = lib.spore_resources_try_close(table, handle, ctypes.byref(err))
        lib.spore_handle_free(handle)
        if st == SPORE_ERR_STALE_HANDLE:
            lib.spore_error_free(err)
            unit_ty = lib.spore_abi_primitive(SPORE_ABI_UNIT)
            stale = lib.spore_value_stale_handle(unit_ty, ctypes.byref(err))
            lib.spore_abi_free(unit_ty)
            set_ready_result(out_result, stale)
            return
        assert st == SPORE_OK
        unit = lib.spore_value_unit()
        ok = lib.spore_value_handle_ok(unit, ctypes.byref(err))
        lib.spore_value_free(unit)
        set_ready_result(out_result, ok)

    err = c_void_p()
    checked = c_void_p()
    assert lib.spore_checked_load(sys.argv[2].encode("utf-8"), ctypes.byref(checked), ctypes.byref(err)) == SPORE_OK

    bindings = c_void_p(lib.spore_bindings_new())
    unit_ty = lib.spore_abi_primitive(SPORE_ABI_UNIT)
    int_ty = lib.spore_abi_primitive(SPORE_ABI_INT)
    bytes_ty = lib.spore_abi_primitive(SPORE_ABI_BYTES)
    handle_ty = lib.spore_abi_primitive(SPORE_ABI_HANDLE)
    hr_bytes = lib.spore_abi_handle_result(bytes_ty)
    hr_unit = lib.spore_abi_handle_result(unit_ty)

    assert lib.spore_bindings_add_export(bindings, b"run", None, 0, int_ty, ctypes.byref(err)) == SPORE_OK
    open_args = (c_void_p * 1)(bytes_ty)
    assert lib.spore_bindings_add_operation_out(bindings, b"open", open_args, 1, handle_ty, op_open, None, None, ctypes.byref(err)) == SPORE_OK
    handle_args = (c_void_p * 1)(handle_ty)
    assert lib.spore_bindings_add_operation_out(bindings, b"read", handle_args, 1, hr_bytes, op_read, None, None, ctypes.byref(err)) == SPORE_OK
    assert lib.spore_bindings_add_operation_out(bindings, b"close", handle_args, 1, hr_unit, op_close, None, None, ctypes.byref(err)) == SPORE_OK
    assert lib.spore_bindings_add_operation_out(bindings, b"tick", None, 0, int_ty, op_tick, None, None, ctypes.byref(err)) == SPORE_OK

    origin = SporeOrigin(None, b"memory", b"0.0.1-alpha.1", b"native", b"memory-v1")
    program = c_void_p()
    assert (
        lib.spore_checked_link(ctypes.byref(checked), ctypes.byref(origin), ctypes.byref(bindings), ctypes.byref(program), ctypes.byref(err))
        == SPORE_OK
    )

    ops = SporeOps(SPORE_CABI_VERSION, None, None)
    instance = c_void_p()
    assert lib.spore_program_instantiate(program, ctypes.byref(ops), ctypes.byref(instance), ctypes.byref(err)) == SPORE_OK

    result = c_void_p()
    assert lib.spore_instance_call_sync(instance, b"run", None, 0, ctypes.byref(result), ctypes.byref(err)) == SPORE_OK
    out = c_int64()
    assert lib.spore_value_as_i64(result, ctypes.byref(out)) == SPORE_OK
    assert lib.spore_resources_len(table) == 0
    assert lib.spore_instance_close(instance, ctypes.byref(err)) == SPORE_OK
    print(out.value)

    lib.spore_value_free(result)
    lib.spore_instance_free(instance)
    lib.spore_program_free(program)
    for ty in (unit_ty, int_ty, bytes_ty, handle_ty, hr_bytes, hr_unit):
        lib.spore_abi_free(ty)
    lib.spore_resources_free(table)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
