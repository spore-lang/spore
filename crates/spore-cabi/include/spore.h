#ifndef SPORE_CABI_H
#define SPORE_CABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifndef SPORE_API
#  if defined(_WIN32) && defined(SPORE_CABI_SHARED)
#    define SPORE_API __declspec(dllimport)
#  else
#    define SPORE_API
#  endif
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define SPORE_CABI_VERSION_MAJOR 0u
#define SPORE_CABI_VERSION_MINOR 1u
#define SPORE_CABI_VERSION \
  (((uint32_t)SPORE_CABI_VERSION_MAJOR << 16) | (uint32_t)SPORE_CABI_VERSION_MINOR)

/**
 * Status code returned by fallible Spore C ABI entry points.
 * Fixed at 32-bit `int32_t` across all compilers (including `-fshort-enums`).
 */
typedef int32_t SporeStatus;
enum {
  SPORE_OK = 0,
  SPORE_ERR_INVALID_ARG = 1,
  SPORE_ERR_LOAD = 2,
  SPORE_ERR_TYPECHECK = 3,
  SPORE_ERR_ORIGIN_MISMATCH = 4,
  SPORE_ERR_LINK = 5,
  SPORE_ERR_RUNTIME = 6,
  SPORE_ERR_STALE_HANDLE = 7,
  SPORE_ERR_PENDING = 8,
  SPORE_ERR_PANIC = 9
};

/**
 * Closed set of value kinds permitted across the Spore platform boundary.
 * Internal VM references, closures, and Ref cells never cross this ABI.
 */
typedef int32_t SporeAbiKind;
enum {
  SPORE_ABI_INVALID = -1,
  SPORE_ABI_UNIT = 0,
  SPORE_ABI_BOOL = 1,
  SPORE_ABI_INT = 2,
  SPORE_ABI_STR = 3,
  SPORE_ABI_STRINGS = 4,
  SPORE_ABI_BYTES = 5,
  SPORE_ABI_HANDLE = 6,
  SPORE_ABI_HANDLE_RESULT = 7,
  SPORE_ABI_FLOAT = 8,
  SPORE_ABI_OPTION = 9
};

/**
 * Outcome returned synchronously from a C host operation callback.
 */
typedef int32_t SporePollKind;
enum {
  SPORE_POLL_READY = 0,
  SPORE_POLL_PENDING = 1,
  SPORE_POLL_ERROR = 2
};

/**
 * Progress returned by `spore_instance_start` and `spore_instance_resume`.
 */
typedef int32_t SporeProgressKind;
enum {
  SPORE_PROGRESS_RETURNED = 0,
  SPORE_PROGRESS_WAITING = 1
};

/**
 * Execution state of a `SporeInstance`.
 */
typedef int32_t SporeInstanceState;
enum {
  SPORE_INSTANCE_INVALID = -1,
  SPORE_INSTANCE_IDLE = 0,
  SPORE_INSTANCE_WAITING = 1,
  SPORE_INSTANCE_CLOSED = 2,
  SPORE_INSTANCE_FAILED = 3
};

typedef struct SporeError SporeError;
typedef struct SporeAbiType SporeAbiType;
typedef struct SporeValue SporeValue;
typedef struct SporeHandle SporeHandle;
typedef struct SporeResourceTable SporeResourceTable;
typedef struct SporeLease SporeLease;
typedef struct SporeClosing SporeClosing;
typedef struct SporeChecked SporeChecked;
typedef struct SporeBindings SporeBindings;
typedef struct SporeProgram SporeProgram;
typedef struct SporeInstance SporeInstance;
typedef struct SporeWake SporeWake;

/**
 * Expected platform origin identity validated during `spore_checked_link`.
 * `root` may be NULL to match the logical platform identity
 * `(package, version, module, target)` without binding to a source directory.
 * Non-NULL fields are borrowed NUL-terminated UTF-8 strings.
 */
typedef struct SporeOrigin {
  const char *root;
  const char *package;
  const char *version;
  const char *module;
  const char *target;
} SporeOrigin;

/**
 * Explicit host execution context passed to `spore_program_instantiate`.
 * Inspired by per-instance host context tables: no global linker symbols
 * are used, so multiple isolated Spore instances can live in one process.
 */
typedef struct SporeOps {
  uint32_t abi_version;
  void *env;
  void (*drop_env)(void *env);
} SporeOps;

/**
 * Return value from a host operation callback (`SporeOperationFn`).
 *
 * Ownership rules:
 * - `SPORE_POLL_READY`: `value` must be non-NULL; ownership moves to Spore.
 * - `SPORE_POLL_PENDING`: `value` and `error_message` must be NULL; if the host
 *   stores `wake` for later resumption, it must call `spore_wake_clone(wake)`.
 * - `SPORE_POLL_ERROR`: Spore copies `error_message` immediately before return
 *   (`error_len == 0` reads a NUL-terminated C string when non-NULL).
 */
typedef struct SporePollResult {
  SporePollKind kind;
  SporeValue *value;
  const char *error_message;
  size_t error_len;
} SporePollResult;

typedef SporePollResult (*SporeOperationFn)(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake);

/**
 * Out-parameter variant of `SporeOperationFn` for FFI runtimes (such as
 * Python `ctypes`, Bun/Deno FFI, or Ruby `Fiddle`) whose callbacks cannot
 * return structs by value. Spore pre-initializes `*out_result` to
 * `SPORE_POLL_ERROR` before invoking the callback; the callback must write
 * all relevant fields of `*out_result` using the same ownership rules as
 * `SporeOperationFn`.
 */
typedef void (*SporeOperationOutFn)(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake,
    SporePollResult *out_result);

/**
 * Result of starting or resuming an exported Spore entry point.
 *
 * - `SPORE_PROGRESS_RETURNED`: `value` is owned by the caller (`spore_value_free`).
 * - `SPORE_PROGRESS_WAITING`: `wake` is owned by the caller (`spore_wake_free`).
 * Call `spore_progress_free` to release either field safely.
 */
typedef struct SporeProgress {
  SporeProgressKind kind;
  SporeValue *value;
  SporeWake *wake;
} SporeProgress;

typedef void (*SporeResourceDropFn)(void *resource);

/* --- Version & Errors --------------------------------------------------- */

SPORE_API uint32_t spore_cabi_version(void);

/**
 * Returns a static NUL-terminated human-readable identifier for `status`.
 */
SPORE_API const char *spore_status_name(SporeStatus status);

/**
 * Returns a NUL-terminated UTF-8 error message borrowed from `err`, or NULL if
 * `err` is NULL. Valid until `spore_error_free(err)`.
 */
SPORE_API const char *spore_error_message(const SporeError *err, size_t *out_len);
SPORE_API void spore_error_free(SporeError *err);

/* --- Closed ABI Type Descriptors ---------------------------------------- */

/**
 * Creates a primitive ABI descriptor (`SPORE_ABI_UNIT`..`SPORE_ABI_HANDLE`,
 * or `SPORE_ABI_FLOAT`). Returns NULL for composite kinds (`SPORE_ABI_HANDLE_RESULT`,
 * `SPORE_ABI_OPTION`) or invalid kinds. Caller owns the returned pointer (`spore_abi_free`).
 */
SPORE_API SporeAbiType *spore_abi_primitive(SporeAbiKind kind);

/**
 * Creates `Option[some_type]`. Borrows `some_type` and returns a new owned
 * `SporeAbiType *` (`spore_abi_free`), or NULL if `some_type` is NULL.
 */
SPORE_API SporeAbiType *spore_abi_option(const SporeAbiType *some_type);

/**
 * Creates `HandleResult[ok_type]`. Borrows `ok_type` and returns a new owned
 * `SporeAbiType *` (`spore_abi_free`), or NULL if `ok_type` is NULL.
 */
SPORE_API SporeAbiType *spore_abi_handle_result(const SporeAbiType *ok_type);

SPORE_API SporeAbiKind spore_abi_kind(const SporeAbiType *ty);

/**
 * Returns the borrowed inner element type of `Option`, or NULL otherwise.
 */
SPORE_API const SporeAbiType *spore_abi_option_some(const SporeAbiType *ty);

/**
 * Returns the borrowed inner OK type of `HandleResult`, or NULL otherwise.
 */
SPORE_API const SporeAbiType *spore_abi_handle_result_ok(const SporeAbiType *ty);
SPORE_API void spore_abi_free(SporeAbiType *ty);

/* --- Closed Cross-Boundary Values & Handles ----------------------------- */

SPORE_API SporeValue *spore_value_unit(void);
SPORE_API SporeValue *spore_value_bool(bool value);
SPORE_API SporeValue *spore_value_i64(int64_t value);
SPORE_API SporeValue *spore_value_u64(uint64_t value);
SPORE_API SporeValue *spore_value_f64(double value);
SPORE_API SporeValue *spore_value_f64_bits(uint64_t bits);
SPORE_API SporeValue *spore_value_int_decimal(const char *digits, size_t len, SporeError **out_err);
SPORE_API SporeValue *spore_value_str(const char *utf8, size_t len, SporeError **out_err);
SPORE_API SporeValue *spore_value_strings(
    const char *const *items,
    const size_t *lengths,
    size_t count,
    SporeError **out_err);
SPORE_API SporeValue *spore_value_bytes(const uint8_t *bytes, size_t len, SporeError **out_err);
SPORE_API SporeValue *spore_value_handle(const SporeHandle *handle, SporeError **out_err);
SPORE_API SporeValue *spore_value_some(const SporeValue *some_value, SporeError **out_err);
SPORE_API SporeValue *spore_value_none(const SporeAbiType *some_type, SporeError **out_err);
SPORE_API SporeValue *spore_value_handle_ok(const SporeValue *ok_value, SporeError **out_err);
SPORE_API SporeValue *spore_value_stale_handle(const SporeAbiType *ok_type, SporeError **out_err);
SPORE_API SporeValue *spore_value_clone(const SporeValue *value);
SPORE_API void spore_value_free(SporeValue *value);

SPORE_API SporeAbiKind spore_value_kind(const SporeValue *value);
SPORE_API SporeStatus spore_value_as_bool(const SporeValue *value, bool *out_value);
SPORE_API SporeStatus spore_value_as_i64(const SporeValue *value, int64_t *out_value);
SPORE_API SporeStatus spore_value_as_u64(const SporeValue *value, uint64_t *out_value);
SPORE_API SporeStatus spore_value_as_f64(const SporeValue *value, double *out_value);
SPORE_API SporeStatus spore_value_as_f64_bits(const SporeValue *value, uint64_t *out_bits);
SPORE_API SporeStatus spore_value_as_int_decimal(
    const SporeValue *value,
    const char **out_digits,
    size_t *out_len);
SPORE_API SporeStatus spore_value_as_str(
    const SporeValue *value,
    const char **out_utf8,
    size_t *out_len);
SPORE_API SporeStatus spore_value_strings_len(const SporeValue *value, size_t *out_len);
SPORE_API SporeStatus spore_value_strings_get(
    const SporeValue *value,
    size_t index,
    const char **out_utf8,
    size_t *out_len);
SPORE_API SporeStatus spore_value_as_bytes(
    const SporeValue *value,
    const uint8_t **out_bytes,
    size_t *out_len);
/**
 * Converts a checked value of handle kind into an owned `SporeHandle *`.
 * Caller owns `*out_handle` and must free it with `spore_handle_free`.
 */
SPORE_API SporeStatus spore_value_as_handle(const SporeValue *value, SporeHandle **out_handle);
SPORE_API SporeStatus spore_value_option_is_some(const SporeValue *value, bool *out_is_some);
/**
 * Writes a borrowed pointer to the inner value of `Option.Some` into `*out_some_value`.
 * The borrowed pointer stays valid while `value` is alive; do not free it directly.
 */
SPORE_API SporeStatus spore_value_option_some(
    const SporeValue *value,
    const SporeValue **out_some_value);
SPORE_API SporeStatus spore_value_handle_result_is_ok(const SporeValue *value, bool *out_is_ok);
/**
 * Writes a borrowed pointer to the inner value of `HandleResult.Ok` into `*out_ok_value`.
 * The borrowed pointer stays valid while `value` is alive; do not free it directly.
 */
SPORE_API SporeStatus spore_value_handle_result_ok(
    const SporeValue *value,
    const SporeValue **out_ok_value);

SPORE_API SporeHandle *spore_handle_clone(const SporeHandle *handle);
SPORE_API bool spore_handle_eq(const SporeHandle *a, const SporeHandle *b);
SPORE_API void spore_handle_free(SporeHandle *handle);

/* --- Generational Host Resource Tables ---------------------------------- */

SPORE_API SporeResourceTable *spore_resources_new(void);
SPORE_API size_t spore_resources_len(const SporeResourceTable *table);
SPORE_API void spore_resources_free(SporeResourceTable *table);

SPORE_API SporeStatus spore_resources_insert(
    SporeResourceTable *table,
    void *resource,
    SporeResourceDropFn drop_fn,
    SporeHandle **out_handle,
    SporeError **out_err);

SPORE_API SporeStatus spore_resources_acquire(
    SporeResourceTable *table,
    const SporeHandle *handle,
    SporeLease **out_lease,
    SporeError **out_err);

SPORE_API void *spore_lease_data(const SporeLease *lease);
SPORE_API void spore_lease_free(SporeLease *lease);

SPORE_API SporeStatus spore_resources_try_close(
    SporeResourceTable *table,
    const SporeHandle *handle,
    SporeError **out_err);

SPORE_API SporeStatus spore_resources_begin_close(
    SporeResourceTable *table,
    const SporeHandle *handle,
    SporeClosing **out_closing,
    SporeError **out_err);

SPORE_API SporeStatus spore_resources_finish_close(
    SporeResourceTable *table,
    const SporeClosing *closing,
    SporeError **out_err);

SPORE_API void spore_closing_free(SporeClosing *closing);

/* --- Checked Projects, Bindings & Program Lifecycle --------------------- */

SPORE_API SporeStatus spore_checked_load(
    const char *project_root,
    SporeChecked **out_checked,
    SporeError **out_err);

/**
 * Returns the checked application name as a NUL-terminated UTF-8 string
 * borrowed from `checked`.
 */
SPORE_API const char *spore_checked_name(const SporeChecked *checked, size_t *out_len);

/**
 * Populates `out_origin` with strings borrowed from `checked`.
 */
SPORE_API SporeStatus spore_checked_origin(
    const SporeChecked *checked,
    SporeOrigin *out_origin,
    SporeError **out_err);

/**
 * Generates a typed C11 convenience header declaring `<Prefix>HostOps` and
 * `<prefix>_register_bindings` from the checked platform's host operations and exports.
 * Free `*out_header` with `spore_string_free`.
 */
SPORE_API SporeStatus spore_checked_emit_c_header(
    const SporeChecked *checked,
    const char *prefix,
    char **out_header,
    size_t *out_len,
    SporeError **out_err);

SPORE_API void spore_string_free(char *str);
SPORE_API void spore_checked_free(SporeChecked *checked);

SPORE_API SporeBindings *spore_bindings_new(void);

SPORE_API SporeStatus spore_bindings_add_export(
    SporeBindings *bindings,
    const char *name,
    const SporeAbiType *const *inputs,
    size_t input_count,
    const SporeAbiType *result,
    SporeError **out_err);

/**
 * Registers a host operation callback on `bindings`.
 * Assumes ownership of `op_ctx` and invokes `drop_op_ctx(op_ctx)` immediately on
 * any argument/link error or later when the owning bindings/program drops.
 */
SPORE_API SporeStatus spore_bindings_add_operation(
    SporeBindings *bindings,
    const char *name,
    const SporeAbiType *const *inputs,
    size_t input_count,
    const SporeAbiType *result,
    SporeOperationFn callback,
    void *op_ctx,
    void (*drop_op_ctx)(void *),
    SporeError **out_err);

/**
 * Registers a host operation using an out-parameter callback (`SporeOperationOutFn`).
 */
SPORE_API SporeStatus spore_bindings_add_operation_out(
    SporeBindings *bindings,
    const char *name,
    const SporeAbiType *const *inputs,
    size_t input_count,
    const SporeAbiType *result,
    SporeOperationOutFn callback,
    void *op_ctx,
    void (*drop_op_ctx)(void *),
    SporeError **out_err);

SPORE_API void spore_bindings_free(SporeBindings *bindings);

/**
 * Verifies platform origin equality (or logical identity when `origin->root == NULL`)
 * and links checked bytecode with host bindings.
 * Unconditionally consumes `*checked_slot` and `*bindings_slot` and resets both
 * slots to NULL so subsequent cleanup frees never double-free.
 */
SPORE_API SporeStatus spore_checked_link(
    SporeChecked **checked_slot,
    const SporeOrigin *origin,
    SporeBindings **bindings_slot,
    SporeProgram **out_program,
    SporeError **out_err);

/**
 * Instantiates a runnable single-threaded, non-reentrant `SporeInstance` backed by `ops`.
 * `SporeProgram` and all derived `SporeInstance`s share `!Send + !Sync` `Rc` state
 * and must share one thread or external synchronization domain; free `SporeProgram`
 * in any order relative to `SporeInstance` on that thread. When `ops` is non-NULL,
 * `drop_env(ops->env)` runs on error paths as well as on instance destruction.
 */
SPORE_API SporeStatus spore_program_instantiate(
    const SporeProgram *program,
    const SporeOps *ops,
    SporeInstance **out_instance,
    SporeError **out_err);

SPORE_API void spore_program_free(SporeProgram *program);

SPORE_API SporeStatus spore_instance_start(
    SporeInstance *instance,
    const char *export_name,
    const SporeValue *const *args,
    size_t argc,
    SporeProgress *out_progress,
    SporeError **out_err);

/**
 * Convenience wrapper over `spore_instance_start` for synchronous invocations.
 * Returns `SPORE_OK` and sets `*out_value` when execution completes; returns
 * `SPORE_ERR_PENDING` (leaving `instance` in `SPORE_INSTANCE_WAITING`) if a
 * host operation returns `SPORE_POLL_PENDING`.
 */
SPORE_API SporeStatus spore_instance_call_sync(
    SporeInstance *instance,
    const char *export_name,
    const SporeValue *const *args,
    size_t argc,
    SporeValue **out_value,
    SporeError **out_err);

SPORE_API SporeStatus spore_instance_resume(
    SporeInstance *instance,
    const SporeWake *wake,
    const SporeValue *reply,
    SporeProgress *out_progress,
    SporeError **out_err);

SPORE_API void spore_progress_free(SporeProgress *progress);

SPORE_API SporeInstanceState spore_instance_state(const SporeInstance *instance);
/**
 * Returns the raw `ops->env` pointer supplied to `spore_program_instantiate`.
 */
SPORE_API void *spore_instance_env(const SporeInstance *instance);
/**
 * Returns an owned `SporeWake *` clone (`spore_wake_free`) if `instance` is waiting,
 * or NULL otherwise.
 */
SPORE_API SporeWake *spore_instance_pending_wake(const SporeInstance *instance);

SPORE_API SporeStatus spore_instance_close(SporeInstance *instance, SporeError **out_err);
SPORE_API void spore_instance_free(SporeInstance *instance);

/**
 * Wake tokens are thread-safe (`Send + Sync`) handles that identify a single
 * suspended host operation. Hosts may store, compare, and pass `SporeWake *`
 * across OS threads, but must call `spore_instance_resume` only from the thread
 * owning the `SporeInstance`.
 */
SPORE_API SporeWake *spore_wake_clone(const SporeWake *wake);
SPORE_API uint64_t spore_wake_id(const SporeWake *wake);
SPORE_API bool spore_wake_eq(const SporeWake *a, const SporeWake *b);
SPORE_API void spore_wake_free(SporeWake *wake);

#ifdef __cplusplus
}
#endif

#endif
