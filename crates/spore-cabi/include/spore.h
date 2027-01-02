#ifndef SPORE_CABI_H
#define SPORE_CABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SPORE_CABI_VERSION_MAJOR 0u
#define SPORE_CABI_VERSION_MINOR 1u
#define SPORE_CABI_VERSION \
  (((uint32_t)SPORE_CABI_VERSION_MAJOR << 16) | (uint32_t)SPORE_CABI_VERSION_MINOR)

/**
 * Status code returned by fallible Spore C ABI entry points.
 */
typedef enum SporeStatus {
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
} SporeStatus;

/**
 * Closed set of value kinds permitted across the Spore platform boundary.
 * Internal VM references, closures, and Ref cells never cross this ABI.
 */
typedef enum SporeAbiKind {
  SPORE_ABI_INVALID = -1,
  SPORE_ABI_UNIT = 0,
  SPORE_ABI_BOOL = 1,
  SPORE_ABI_INT = 2,
  SPORE_ABI_STR = 3,
  SPORE_ABI_STRINGS = 4,
  SPORE_ABI_BYTES = 5,
  SPORE_ABI_HANDLE = 6,
  SPORE_ABI_HANDLE_RESULT = 7
} SporeAbiKind;

/**
 * Outcome returned synchronously from a C host operation callback.
 */
typedef enum SporePollKind {
  SPORE_POLL_READY = 0,
  SPORE_POLL_PENDING = 1,
  SPORE_POLL_ERROR = 2
} SporePollKind;

/**
 * Progress returned by `spore_instance_start` and `spore_instance_resume`.
 */
typedef enum SporeProgressKind {
  SPORE_PROGRESS_RETURNED = 0,
  SPORE_PROGRESS_WAITING = 1
} SporeProgressKind;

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
 * All fields are borrowed NUL-terminated UTF-8 strings.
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
 * Result of starting or resuming an exported Spore entry point.
 *
 * - `SPORE_PROGRESS_RETURNED`: `value` is owned by the caller (`spore_value_free`).
 * - `SPORE_PROGRESS_WAITING`: `wake` is owned by the caller (`spore_wake_free`).
 */
typedef struct SporeProgress {
  SporeProgressKind kind;
  SporeValue *value;
  SporeWake *wake;
} SporeProgress;

typedef void (*SporeResourceDropFn)(void *resource);

/* --- Version & Errors --------------------------------------------------- */

uint32_t spore_cabi_version(void);

/**
 * Returns a NUL-terminated UTF-8 error message borrowed from `err`, or NULL if
 * `err` is NULL. Valid until `spore_error_free(err)`.
 */
const char *spore_error_message(const SporeError *err, size_t *out_len);
void spore_error_free(SporeError *err);

/* --- Closed ABI Type Descriptors ---------------------------------------- */

/**
 * Creates a primitive ABI descriptor (`SPORE_ABI_UNIT` .. `SPORE_ABI_HANDLE`).
 * Returns NULL for `SPORE_ABI_HANDLE_RESULT` or invalid kinds.
 * Caller owns the returned pointer (`spore_abi_free`).
 */
SporeAbiType *spore_abi_primitive(SporeAbiKind kind);

/**
 * Creates `HandleResult[ok_type]`. Borrows `ok_type` and returns a new owned
 * `SporeAbiType *` (`spore_abi_free`), or NULL if `ok_type` is NULL.
 */
SporeAbiType *spore_abi_handle_result(const SporeAbiType *ok_type);

SporeAbiKind spore_abi_kind(const SporeAbiType *ty);

/**
 * Returns the borrowed inner OK type of `HandleResult`, or NULL otherwise.
 */
const SporeAbiType *spore_abi_handle_result_ok(const SporeAbiType *ty);
void spore_abi_free(SporeAbiType *ty);

/* --- Closed Cross-Boundary Values & Handles ----------------------------- */

SporeValue *spore_value_unit(void);
SporeValue *spore_value_bool(bool value);
SporeValue *spore_value_i64(int64_t value);
SporeValue *spore_value_u64(uint64_t value);
SporeValue *spore_value_int_decimal(const char *digits, size_t len, SporeError **out_err);
SporeValue *spore_value_str(const char *utf8, size_t len, SporeError **out_err);
SporeValue *spore_value_strings(
    const char *const *items,
    const size_t *lengths,
    size_t count,
    SporeError **out_err);
SporeValue *spore_value_bytes(const uint8_t *bytes, size_t len, SporeError **out_err);
SporeValue *spore_value_handle(const SporeHandle *handle, SporeError **out_err);
SporeValue *spore_value_handle_ok(const SporeValue *ok_value, SporeError **out_err);
SporeValue *spore_value_stale_handle(const SporeAbiType *ok_type, SporeError **out_err);
SporeValue *spore_value_clone(const SporeValue *value);
void spore_value_free(SporeValue *value);

SporeAbiKind spore_value_kind(const SporeValue *value);
SporeStatus spore_value_as_bool(const SporeValue *value, bool *out_value);
SporeStatus spore_value_as_i64(const SporeValue *value, int64_t *out_value);
SporeStatus spore_value_as_int_decimal(
    const SporeValue *value,
    const char **out_digits,
    size_t *out_len);
SporeStatus spore_value_as_str(
    const SporeValue *value,
    const char **out_utf8,
    size_t *out_len);
SporeStatus spore_value_strings_len(const SporeValue *value, size_t *out_len);
SporeStatus spore_value_strings_get(
    const SporeValue *value,
    size_t index,
    const char **out_utf8,
    size_t *out_len);
SporeStatus spore_value_as_bytes(
    const SporeValue *value,
    const uint8_t **out_bytes,
    size_t *out_len);
SporeStatus spore_value_as_handle(const SporeValue *value, SporeHandle **out_handle);
SporeStatus spore_value_handle_result_is_ok(const SporeValue *value, bool *out_is_ok);
SporeStatus spore_value_handle_result_ok(
    const SporeValue *value,
    const SporeValue **out_ok_value);

SporeHandle *spore_handle_clone(const SporeHandle *handle);
bool spore_handle_eq(const SporeHandle *a, const SporeHandle *b);
void spore_handle_free(SporeHandle *handle);

/* --- Generational Host Resource Tables ---------------------------------- */

SporeResourceTable *spore_resources_new(void);
void spore_resources_free(SporeResourceTable *table);

SporeStatus spore_resources_insert(
    SporeResourceTable *table,
    void *resource,
    SporeResourceDropFn drop_fn,
    SporeHandle **out_handle,
    SporeError **out_err);

SporeStatus spore_resources_acquire(
    SporeResourceTable *table,
    const SporeHandle *handle,
    SporeLease **out_lease,
    SporeError **out_err);

void *spore_lease_data(const SporeLease *lease);
void spore_lease_free(SporeLease *lease);

SporeStatus spore_resources_begin_close(
    SporeResourceTable *table,
    const SporeHandle *handle,
    SporeClosing **out_closing,
    SporeError **out_err);

SporeStatus spore_resources_finish_close(
    SporeResourceTable *table,
    const SporeClosing *closing,
    SporeError **out_err);

void spore_closing_free(SporeClosing *closing);

/* --- Checked Projects, Bindings & Program Lifecycle --------------------- */

SporeStatus spore_checked_load(
    const char *project_root,
    SporeChecked **out_checked,
    SporeError **out_err);

/**
 * Returns the checked application name as a NUL-terminated UTF-8 string
 * borrowed from `checked`.
 */
const char *spore_checked_name(const SporeChecked *checked, size_t *out_len);

/**
 * Populates `out_origin` with strings borrowed from `checked`.
 */
SporeStatus spore_checked_origin(
    const SporeChecked *checked,
    SporeOrigin *out_origin,
    SporeError **out_err);

/**
 * Generates a typed C11 convenience header declaring `<Prefix>HostOps` and
 * `<prefix>_register_bindings` from the checked platform's host operations and exports.
 * Free `*out_header` with `spore_string_free`.
 */
SporeStatus spore_checked_emit_c_header(
    const SporeChecked *checked,
    const char *prefix,
    char **out_header,
    size_t *out_len,
    SporeError **out_err);

void spore_string_free(char *str);
void spore_checked_free(SporeChecked *checked);

SporeBindings *spore_bindings_new(void);

SporeStatus spore_bindings_add_export(
    SporeBindings *bindings,
    const char *name,
    const SporeAbiType *const *inputs,
    size_t input_count,
    const SporeAbiType *result,
    SporeError **out_err);

SporeStatus spore_bindings_add_operation(
    SporeBindings *bindings,
    const char *name,
    const SporeAbiType *const *inputs,
    size_t input_count,
    const SporeAbiType *result,
    SporeOperationFn callback,
    void *op_ctx,
    void (*drop_op_ctx)(void *),
    SporeError **out_err);

void spore_bindings_free(SporeBindings *bindings);

/**
 * Verifies platform origin equality and links checked bytecode with host bindings.
 * Unconditionally consumes `*checked_slot` and `*bindings_slot` and resets both
 * slots to NULL so subsequent cleanup frees never double-free.
 */
SporeStatus spore_checked_link(
    SporeChecked **checked_slot,
    const SporeOrigin *origin,
    SporeBindings **bindings_slot,
    SporeProgram **out_program,
    SporeError **out_err);

/**
 * Instantiates a runnable single-threaded `SporeInstance` backed by `ops`.
 * Safe even if `spore_program_free` is called before `spore_instance_free`.
 */
SporeStatus spore_program_instantiate(
    const SporeProgram *program,
    const SporeOps *ops,
    SporeInstance **out_instance,
    SporeError **out_err);

void spore_program_free(SporeProgram *program);

SporeStatus spore_instance_start(
    SporeInstance *instance,
    const char *export_name,
    const SporeValue *const *args,
    size_t argc,
    SporeProgress *out_progress,
    SporeError **out_err);

SporeStatus spore_instance_resume(
    SporeInstance *instance,
    const SporeWake *wake,
    const SporeValue *reply,
    SporeProgress *out_progress,
    SporeError **out_err);

void *spore_instance_env(const SporeInstance *instance);
SporeWake *spore_instance_pending_wake(const SporeInstance *instance);

SporeStatus spore_instance_close(SporeInstance *instance, SporeError **out_err);
void spore_instance_free(SporeInstance *instance);

SporeWake *spore_wake_clone(const SporeWake *wake);
bool spore_wake_eq(const SporeWake *a, const SporeWake *b);
void spore_wake_free(SporeWake *wake);

#ifdef __cplusplus
}
#endif

#endif
