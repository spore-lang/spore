#include "generated_memory.h"
#include "spore.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct HostBuffer {
  uint8_t *bytes;
  size_t len;
  size_t *dropped_counter;
} HostBuffer;

typedef struct MemoryHostState {
  SporeResourceTable *table;
  const char *trace[32];
  size_t trace_len;
  uint8_t readout[64];
  size_t readout_len;
  size_t inserted;
  size_t dropped;
  int ctx_marker;
} MemoryHostState;

static void drop_buffer(void *ptr) {
  HostBuffer *buf = (HostBuffer *)ptr;
  if (!buf) return;
  if (buf->dropped_counter) {
    *buf->dropped_counter += 1;
  }
  free(buf->bytes);
  free(buf);
}

static void record_trace(MemoryHostState *state, const char *label) {
  if (state->trace_len < 32) {
    state->trace[state->trace_len++] = label;
  }
}

static SporePollResult op_tick(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)args;
  (void)wake;
  MemoryHostState *state = (MemoryHostState *)env;
  int *marker = (int *)op_ctx;
  if (argc != 0 || !marker || *marker != 77) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "invalid tick context", 0};
  }
  record_trace(state, "tick");
  return (SporePollResult){SPORE_POLL_READY, spore_value_i64(3), NULL, 0};
}

static SporePollResult op_open(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)op_ctx;
  (void)wake;
  MemoryHostState *state = (MemoryHostState *)env;
  if (argc != 1) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "open expects 1 argument", 0};
  }
  const uint8_t *raw = NULL;
  size_t len = 0;
  if (spore_value_as_bytes(args[0], &raw, &len) != SPORE_OK) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected Bytes", 0};
  }

  HostBuffer *buf = malloc(sizeof(HostBuffer));
  if (!buf) abort();
  buf->bytes = len > 0 ? malloc(len) : NULL;
  if (len > 0 && !buf->bytes) abort();
  if (len > 0) memcpy(buf->bytes, raw, len);
  buf->len = len;
  buf->dropped_counter = &state->dropped;
  state->inserted += 1;

  SporeHandle *handle = NULL;
  SporeError *err = NULL;
  if (spore_resources_insert(state->table, buf, drop_buffer, &handle, &err) != SPORE_OK) {
    spore_error_free(err);
    drop_buffer(buf);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "resources_insert failed", 0};
  }
  record_trace(state, "open");
  SporeValue *val = spore_value_handle(handle, &err);
  spore_handle_free(handle);
  if (!val) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "spore_value_handle failed", 0};
  }
  return (SporePollResult){SPORE_POLL_READY, val, NULL, 0};
}

static SporePollResult op_read(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)op_ctx;
  (void)wake;
  MemoryHostState *state = (MemoryHostState *)env;
  if (argc != 1) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "read expects 1 argument", 0};
  }
  SporeHandle *handle = NULL;
  if (spore_value_as_handle(args[0], &handle) != SPORE_OK) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected Handle", 0};
  }

  SporeLease *lease = NULL;
  SporeError *err = NULL;
  SporeStatus acq = spore_resources_acquire(state->table, handle, &lease, &err);
  spore_handle_free(handle);

  SporeValue *result = NULL;
  if (acq == SPORE_ERR_STALE_HANDLE) {
    spore_error_free(err);
    record_trace(state, "stale");
    SporeAbiType *bytes_ty = spore_abi_primitive(SPORE_ABI_BYTES);
    result = spore_value_stale_handle(bytes_ty, &err);
    spore_abi_free(bytes_ty);
    if (!result) {
      spore_error_free(err);
      return (SporePollResult){SPORE_POLL_ERROR, NULL, "stale_handle failed", 0};
    }
    return (SporePollResult){SPORE_POLL_READY, result, NULL, 0};
  }
  if (acq != SPORE_OK) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "acquire failed", 0};
  }

  const HostBuffer *buf = (const HostBuffer *)spore_lease_data(lease);
  record_trace(state, "read");
  if (state->readout_len + buf->len <= sizeof(state->readout)) {
    memcpy(state->readout + state->readout_len, buf->bytes, buf->len);
    state->readout_len += buf->len;
  }
  SporeValue *payload = spore_value_bytes(buf->bytes, buf->len, &err);
  spore_lease_free(lease);
  if (!payload) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "value_bytes failed", 0};
  }
  result = spore_value_handle_ok(payload, &err);
  spore_value_free(payload);
  if (!result) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "handle_ok failed", 0};
  }
  return (SporePollResult){SPORE_POLL_READY, result, NULL, 0};
}

static SporePollResult op_close(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)op_ctx;
  (void)wake;
  MemoryHostState *state = (MemoryHostState *)env;
  if (argc != 1) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "close expects 1 argument", 0};
  }
  SporeHandle *handle = NULL;
  if (spore_value_as_handle(args[0], &handle) != SPORE_OK) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected Handle", 0};
  }

  SporeClosing *closing = NULL;
  SporeError *err = NULL;
  SporeStatus st = spore_resources_begin_close(state->table, handle, &closing, &err);
  spore_handle_free(handle);
  if (st == SPORE_ERR_STALE_HANDLE) {
    spore_error_free(err);
    SporeAbiType *unit_ty = spore_abi_primitive(SPORE_ABI_UNIT);
    SporeValue *stale = spore_value_stale_handle(unit_ty, &err);
    spore_abi_free(unit_ty);
    if (!stale) {
      spore_error_free(err);
      return (SporePollResult){SPORE_POLL_ERROR, NULL, "stale_handle failed", 0};
    }
    return (SporePollResult){SPORE_POLL_READY, stale, NULL, 0};
  }
  if (st != SPORE_OK) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "begin_close failed", 0};
  }
  st = spore_resources_finish_close(state->table, closing, &err);
  spore_closing_free(closing);
  if (st != SPORE_OK) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "finish_close failed", 0};
  }
  record_trace(state, "close");
  SporeValue *unit = spore_value_unit();
  SporeValue *ok = spore_value_handle_ok(unit, &err);
  spore_value_free(unit);
  if (!ok) {
    spore_error_free(err);
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "handle_ok failed", 0};
  }
  return (SporePollResult){SPORE_POLL_READY, ok, NULL, 0};
}

static int fail(const char *ctx, SporeError *err) {
  const char *msg = spore_error_message(err, NULL);
  fprintf(stderr, "%s: %s\n", ctx, msg ? msg : "unknown error");
  spore_error_free(err);
  return 1;
}

int main(int argc, char **argv) {
  if (argc != 3) {
    fprintf(stderr, "usage: resources_host <project_root> <provider_root>\n");
    return 2;
  }

  if (strcmp(MEMORY_PLATFORM_PACKAGE, "memory") != 0 ||
      strcmp(MEMORY_PLATFORM_VERSION, "0.0.1-alpha.1") != 0 ||
      strcmp(MEMORY_PLATFORM_MODULE, "native") != 0 ||
      strcmp(MEMORY_PLATFORM_TARGET, "memory-v1") != 0 ||
      strcmp(spore_status_name(SPORE_OK), "SPORE_OK") != 0) {
    fprintf(stderr, "generated header macros or status names mismatch\n");
    return 1;
  }

  int rc = 1;
  SporeError *err = NULL;
  SporeChecked *checked = NULL;
  SporeBindings *bindings = NULL;
  SporeProgram *program = NULL;
  SporeInstance *instance = NULL;
  MemoryHostState state = {
      .table = spore_resources_new(),
      .ctx_marker = 77,
  };
  if (!state.table) return 1;

  if (spore_checked_load(argv[1], &checked, &err) != SPORE_OK) {
    fail("spore_checked_load", err);
    goto cleanup;
  }

  SporeOrigin loaded_origin = {0};
  if (spore_checked_origin(checked, &loaded_origin, &err) != SPORE_OK) {
    fail("spore_checked_origin", err);
    goto cleanup;
  }
  if (!loaded_origin.root || strcmp(loaded_origin.root, argv[2]) != 0) {
    fprintf(stderr, "unexpected loaded origin root\n");
    goto cleanup;
  }

  bindings = spore_bindings_new();
  if (!bindings) goto cleanup;

  MemoryHostOps host_ops = {
      .open = op_open,
      .read = op_read,
      .close = op_close,
      .tick = op_tick,
      .tick_ctx = &state.ctx_marker,
  };
  if (memory_register_bindings(bindings, &host_ops, &err) != SPORE_OK) {
    fail("memory_register_bindings", err);
    goto cleanup;
  }

  SporeOrigin expected_origin = memory_expected_origin(NULL);
  if (spore_checked_link(&checked, &expected_origin, &bindings, &program, &err) != SPORE_OK) {
    fail("spore_checked_link", err);
    goto cleanup;
  }

  SporeOps ops = {
      .abi_version = SPORE_CABI_VERSION,
      .env = &state,
      .drop_env = NULL,
  };
  if (spore_program_instantiate(program, &ops, &instance, &err) != SPORE_OK) {
    fail("spore_program_instantiate", err);
    goto cleanup;
  }
  if (spore_instance_state(instance) != SPORE_INSTANCE_IDLE) {
    fprintf(stderr, "expected IDLE state before start\n");
    goto cleanup;
  }

  SporeProgress progress = {0};
  if (memory_start_run(instance, &progress, &err) != SPORE_OK) {
    fail("memory_start_run", err);
    goto cleanup;
  }
  if (progress.kind != SPORE_PROGRESS_RETURNED) {
    fprintf(stderr, "expected synchronous return from services example\n");
    spore_progress_free(&progress);
    goto cleanup;
  }
  int64_t answer = 0;
  if (spore_value_as_i64(progress.value, &answer) != SPORE_OK) {
    spore_progress_free(&progress);
    fprintf(stderr, "expected i64 result\n");
    goto cleanup;
  }
  spore_progress_free(&progress);

  if (spore_resources_len(state.table) != 0) {
    fprintf(stderr, "expected zero remaining live resources\n");
    goto cleanup;
  }
  if (spore_instance_close(instance, &err) != SPORE_OK) {
    fail("spore_instance_close", err);
    goto cleanup;
  }
  if (spore_instance_state(instance) != SPORE_INSTANCE_CLOSED) {
    fprintf(stderr, "expected CLOSED state after close\n");
    goto cleanup;
  }

  printf("%lld\t", (long long)answer);
  for (size_t i = 0; i < state.trace_len; ++i) {
    if (i > 0) printf(",");
    printf("%s", state.trace[i]);
  }
  printf("\t");
  for (size_t i = 0; i < state.readout_len; ++i) {
    if (i > 0) printf(",");
    printf("%u", (unsigned)state.readout[i]);
  }
  printf("\t%zu:%zu\n", state.inserted, state.dropped);
  rc = 0;

cleanup:
  spore_instance_free(instance);
  spore_program_free(program);
  spore_bindings_free(bindings);
  spore_checked_free(checked);
  spore_resources_free(state.table);
  return rc;
}
