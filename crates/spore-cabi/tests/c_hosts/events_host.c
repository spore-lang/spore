#include "spore.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct QueuedEvent {
  size_t id;
  char *text;
} QueuedEvent;

typedef struct EventQueue {
  QueuedEvent items[16];
  size_t head;
  size_t tail;
  size_t dropped_envs;
} EventQueue;

typedef struct MailboxState {
  size_t id;
  char *messages[16];
  size_t message_count;
  SporeWake *waiting;
  EventQueue *queue;
} MailboxState;

static char *dup_bytes(const char *src, size_t len) {
  char *copy = malloc(len + 1);
  if (!copy) {
    abort();
  }
  if (len > 0) {
    memcpy(copy, src, len);
  }
  copy[len] = '\0';
  return copy;
}

static void drop_mailbox(void *env) {
  MailboxState *state = (MailboxState *)env;
  for (size_t i = 0; i < state->message_count; ++i) {
    free(state->messages[i]);
    state->messages[i] = NULL;
  }
  if (state->waiting) {
    spore_wake_free(state->waiting);
    state->waiting = NULL;
  }
  state->queue->dropped_envs += 1;
}

static SporePollResult op_post(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)op_ctx;
  (void)wake;
  MailboxState *state = (MailboxState *)env;
  if (argc != 1) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected one argument", 0};
  }
  const char *text = NULL;
  size_t len = 0;
  if (spore_value_as_str(args[0], &text, &len) != SPORE_OK) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected Str", 0};
  }
  if (state->queue->tail >= 16 || state->message_count >= 16) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "mailbox overflow", 0};
  }
  state->queue->items[state->queue->tail++] = (QueuedEvent){
      .id = state->id,
      .text = dup_bytes(text, len),
  };
  state->messages[state->message_count++] = dup_bytes(text, len);
  return (SporePollResult){SPORE_POLL_READY, spore_value_unit(), NULL, 0};
}

static SporePollResult op_receive(
    void *env,
    void *op_ctx,
    const SporeValue *const *args,
    size_t argc,
    const SporeWake *wake) {
  (void)op_ctx;
  (void)args;
  if (argc != 0) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "expected zero arguments", 0};
  }
  MailboxState *state = (MailboxState *)env;
  if (state->waiting) {
    spore_wake_free(state->waiting);
  }
  state->waiting = spore_wake_clone(wake);
  if (!state->waiting) {
    return (SporePollResult){SPORE_POLL_ERROR, NULL, "failed to clone wake", 0};
  }
  return (SporePollResult){SPORE_POLL_PENDING, NULL, NULL, 0};
}

static int fail(const char *ctx, SporeError *err) {
  const char *msg = spore_error_message(err, NULL);
  fprintf(stderr, "%s: %s\n", ctx, msg ? msg : "unknown error");
  spore_error_free(err);
  return 1;
}

int main(int argc, char **argv) {
  if (argc < 3) {
    fprintf(stderr, "usage: events_host <project_root> <provider_root> [inputs...]\n");
    return 2;
  }

  const char *project_root = argv[1];
  const char *provider_root = argv[2];
  int rc = 1;
  SporeError *err = NULL;
  SporeChecked *checked = NULL;
  SporeBindings *bindings = NULL;
  SporeProgram *program = NULL;
  SporeAbiType *str_ty = NULL;
  SporeAbiType *unit_ty = NULL;
  SporeInstance *instances[2] = {NULL, NULL};
  EventQueue queue = {0};
  MailboxState states[2] = {
      {.id = 0, .queue = &queue},
      {.id = 1, .queue = &queue},
  };

  if (spore_checked_load(project_root, &checked, &err) != SPORE_OK) {
    return fail("spore_checked_load", err);
  }

  SporeOrigin actual_origin = {0};
  if (spore_checked_origin(checked, &actual_origin, &err) != SPORE_OK) {
    fail("spore_checked_origin", err);
    goto cleanup;
  }
  if (strcmp(actual_origin.package, "mailbox") != 0 ||
      strcmp(actual_origin.target, "event-loop-v1") != 0) {
    fprintf(stderr, "unexpected origin: %s / %s\n", actual_origin.package, actual_origin.target);
    goto cleanup;
  }

  str_ty = spore_abi_primitive(SPORE_ABI_STR);
  unit_ty = spore_abi_primitive(SPORE_ABI_UNIT);
  bindings = spore_bindings_new();
  if (!str_ty || !unit_ty || !bindings) {
    goto cleanup;
  }

  const SporeAbiType *str_inputs[] = {str_ty};
  if (spore_bindings_add_export(bindings, "send", str_inputs, 1, unit_ty, &err) != SPORE_OK) {
    fail("add_export", err);
    goto cleanup;
  }
  if (spore_bindings_add_operation(
          bindings, "post", str_inputs, 1, unit_ty, op_post, NULL, NULL, &err) != SPORE_OK) {
    fail("add_operation(post)", err);
    goto cleanup;
  }
  if (spore_bindings_add_operation(
          bindings, "receive", NULL, 0, str_ty, op_receive, NULL, NULL, &err) != SPORE_OK) {
    fail("add_operation(receive)", err);
    goto cleanup;
  }

  SporeOrigin expected_origin = {
      .root = provider_root,
      .package = "mailbox",
      .version = "0.0.1-alpha.1",
      .module = "queue",
      .target = "event-loop-v1",
  };
  if (spore_checked_link(&checked, &expected_origin, &bindings, &program, &err) != SPORE_OK) {
    fail("spore_checked_link", err);
    goto cleanup;
  }
  if (checked != NULL || bindings != NULL) {
    fprintf(stderr, "expected link to reset checked and bindings slots\n");
    goto cleanup;
  }

  for (size_t i = 0; i < 2; ++i) {
    SporeOps ops = {
        .abi_version = SPORE_CABI_VERSION,
        .env = &states[i],
        .drop_env = drop_mailbox,
    };
    if (spore_program_instantiate(program, &ops, &instances[i], &err) != SPORE_OK) {
      fail("spore_program_instantiate", err);
      goto cleanup;
    }
    if (spore_instance_env(instances[i]) != &states[i]) {
      fprintf(stderr, "unexpected instance env\n");
      goto cleanup;
    }
  }

  /* Verify SporeInstance owns an Rc reference and safely outlives SporeProgram. */
  spore_program_free(program);
  program = NULL;

  int arg_i = 3;
  while (arg_i < argc) {
    int round_count = 0;
    for (size_t idx = 0; idx < 2 && arg_i + (int)idx < argc; ++idx) {
      const char *text = argv[arg_i + (int)idx];
      SporeValue *arg = spore_value_str(text, strlen(text), &err);
      if (!arg) {
        fail("spore_value_str", err);
        goto cleanup;
      }
      const SporeValue *call_args[] = {arg};
      SporeProgress progress = {0};
      SporeStatus st = spore_instance_start(instances[idx], "send", call_args, 1, &progress, &err);
      spore_value_free(arg);
      if (st != SPORE_OK) {
        fail("spore_instance_start", err);
        goto cleanup;
      }
      if (progress.kind != SPORE_PROGRESS_WAITING || !progress.wake) {
        fprintf(stderr, "expected waiting progress\n");
        spore_value_free(progress.value);
        spore_wake_free(progress.wake);
        goto cleanup;
      }
      SporeWake *pending = spore_instance_pending_wake(instances[idx]);
      if (!pending || !spore_wake_eq(pending, progress.wake)) {
        fprintf(stderr, "pending wake mismatch\n");
        spore_wake_free(pending);
        spore_wake_free(progress.wake);
        goto cleanup;
      }
      spore_wake_free(pending);
      spore_wake_free(progress.wake);
      round_count += 1;
    }

    for (int r = 0; r < round_count; ++r) {
      QueuedEvent ev = queue.items[queue.head++];
      MailboxState *target = &states[ev.id];
      SporeValue *reply = spore_value_str(ev.text, strlen(ev.text), &err);
      free(ev.text);
      if (!reply) {
        fail("spore_value_str reply", err);
        goto cleanup;
      }
      SporeWake *wake = target->waiting;
      target->waiting = NULL;
      SporeProgress progress = {0};
      SporeStatus st = spore_instance_resume(instances[ev.id], wake, reply, &progress, &err);
      spore_wake_free(wake);
      spore_value_free(reply);
      if (st != SPORE_OK) {
        fail("spore_instance_resume", err);
        goto cleanup;
      }
      if (progress.kind != SPORE_PROGRESS_RETURNED ||
          spore_value_kind(progress.value) != SPORE_ABI_UNIT) {
        fprintf(stderr, "expected unit return after resume\n");
        spore_value_free(progress.value);
        spore_wake_free(progress.wake);
        goto cleanup;
      }
      spore_value_free(progress.value);
    }
    arg_i += round_count;
  }

  for (size_t i = 0; i < 2; ++i) {
    if (spore_instance_close(instances[i], &err) != SPORE_OK) {
      fail("spore_instance_close", err);
      goto cleanup;
    }
  }

  printf("[");
  for (size_t i = 0; i < 2; ++i) {
    if (i > 0) printf(",");
    printf("[");
    for (size_t j = 0; j < states[i].message_count; ++j) {
      if (j > 0) printf(",");
      printf("\"%s\"", states[i].messages[j]);
    }
    printf("]");
  }
  printf("]\n");

  for (size_t i = 0; i < 2; ++i) {
    spore_instance_free(instances[i]);
    instances[i] = NULL;
  }
  if (queue.dropped_envs != 2) {
    fprintf(stderr, "expected 2 dropped envs, got %zu\n", queue.dropped_envs);
    goto cleanup;
  }
  rc = 0;

cleanup:
  while (queue.head < queue.tail) {
    free(queue.items[queue.head++].text);
  }
  spore_instance_free(instances[0]);
  spore_instance_free(instances[1]);
  spore_program_free(program);
  spore_bindings_free(bindings);
  spore_checked_free(checked);
  spore_abi_free(unit_ty);
  spore_abi_free(str_ty);
  return rc;
}
