# Processes and CPU work on one platform

From the repository root on Unix, run the reference host and its tests.

```sh
cargo run --locked -p spore-batch --example report
cargo test --locked -p spore-batch
```

The example prints `30`. The [report](src/main.sp) sends four bytes through
an explicitly granted tool. It checks the exit code, input delivery, both
EOFs and the payload length before it starts two square sums. The results
are 5 and 25. The example returns negative values for a failed report.

This project targets `batch-v1`. Its [launcher](../../crates/spore-batch/examples/report.rs)
checks and links the application with the compiler's Platform API.
The standalone `spore run` console provider has no process grants.
The other platforms and the compiler's bundled standard library stay unchanged.

## Choose when to run

```spore
import jobs;
import process;
import task;

static cmd = process.command("exporter", [], [0u8, 255u8]);

fn plan() -> task.Task[jobs.Request, jobs.Reply, jobs.Outcome] {
    process.capture(cmd)
}

fn now() ~> jobs.Outcome {
    process.run(cmd)
}
```

The first function builds a plan. The second drives that same plan once
on the current instance. Pass a composed task to `jobs.execute`. Both
[process](platform/src/process.sp) and [workers](platform/src/workers.sp)
use [one dependent protocol](platform/src/jobs.sp), so a single task
can combine a process result and a CPU result. Running the same plan
twice submits two jobs and checks both invocations.

`process.capture` exposes the result type `jobs.Outcome`. A raw request has
result type `jobs.Reply(request)` instead. Outside `jobs` the implementation
of `Reply` is opaque. The [raw request test](../../crates/spore-batch/tests/platform.rs)
uses `jobs.capture_reply(cmd)` and `Id.transport` to obtain the outcome without
unfolding `Reply`.

## Decide what each instance may do

The embedding application chooses a trusted platform directory in
`spore_batch::link` and supplies a [Host](../../crates/spore-batch/src/lib.rs)
when it instantiates the linked program. Select that directory independently
of untrusted manifests. The example uses its own checked-in provider.

- `Host::default()` denies all tools and computation. Calling
  `with_computation()` enables the fixed byte-oriented CPU service.
- `with_batch(commands, report)` supplies a queue of nonempty argument
  vectors and a report callback for an embedded batch. The standalone
  [Sprout](../applications.md#sprout) instead uses basic-cli argv and streams.
  Neither grants permission to execute the commands. Without it,
  `jobs.next_command()` returns the empty end marker and `jobs.report`
  fails rather than writing to a global console.
- `Host::new(limits, policy)` calls the policy on every submission, including
  raw requests and cleanup. Inspect the logical name, **all** arguments and
  input. Return `None` to deny. Keep this synchronous check nonblocking.
- A grant specifies an absolute executable, an absolute working directory
  and the entire child environment. The launcher grants only `exporter`
  with no arguments, resolved to `/bin/cat` in `/` with an empty environment.
  The provider passes each argument separately and pipes the requested
  bytes. It never inserts a shell or edits the parent environment.

Choose policies appropriate to the embedding application. A tool can
read configuration, load plugins or start more programs with its own OS
permissions. Restrict the execution environment separately when needed.

## Interpret a capture

| Result | Meaning |
| --- | --- |
| `Denied` | No acceptable grant for this invocation |
| `Unavailable` | No worker slot or failed thread creation |
| `StartFailed` | A granted command failed to start |
| `Finished` | The direct child was reaped. Inspect termination, input and both outputs |

`Exited` retains the actual exit code, including nonzero values. `Signaled`
retains the Unix signal number. `written` means the entire input was written
to the pipe. It says nothing about how many bytes the child processed.
Each output carries its own `List[os.Byte]`, `truncated` and `eof`. At an exact
limit the prefix is still complete if EOF follows. An extra byte marks
truncation. A read failure or an inherited writer can leave `eof` false
even with no truncation. Applications needing a complete record must check
both flags before decoding.

The [pipe loop](../../crates/spore-batch/src/capture.rs) advances input
and both outputs independently. It continues draining after reaching the
retention limit. Defaults are 64 KiB per output and 100 ms of additional
drain time after observing child exit. These bounds do not cap input,
total traffic or elapsed execution time. There is no general timeout.
A nonterminating child can keep a request pending until cancellation.
Only submit cleanup commands that can complete, since cleanup is
uninterruptible.

## Observe cancellation and cleanup

The shared executor owns the task tree. The driver associates the original
ticket with an instance-local job key. Private imports pass only ordinary
data, and the driver reads one selected reply before requesting another.
`Host::try_wait` and `Host::wait` accept the wake of the suspended call.
Use the former in an event loop and the latter with `Instance::run`.

This provider admits up to four worker threads per instance by default.
A slot remains reserved until the host collects the completion. Excess
requests return `Unavailable`. The CPU service checks for cancellation
between chunks. A process worker checks before launch and between bounded
pipe operations. It kills and waits for its direct child on cancellation.
A committed result wins a late cancellation and supplies the original
reply to the executor. The host joins before acknowledging either path.
Dropping a suspended instance also requests stop and joins its workers.
The host makes no promise about descendants and offers no detach operation.

## Consume reports on demand

The [streams package](../streams/src/stream.sp) depends only on `task`.
A pure `pull` constructs one task producing `End` or `Yield` with a successor
state. `fold` and `take` consume a finite number of elements without a
lookahead request. This report takes one finished result. Live process
pipes would need a session protocol with its own close and backpressure
rules.

A copied plan can repeat effects. For a resource-backed source, acquire
and consume inside `Task.with_resource`, then close in its cleanup.
Copying a cursor cannot extend a handle's lifetime. Use a platform event
loop and `task.Machine` for ongoing interaction.
