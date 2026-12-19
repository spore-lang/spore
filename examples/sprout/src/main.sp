import jobs;
import process;
import task;

static Q = jobs.Request;
static P = jobs.Reply;
static Job = task.Task[Q, P, jobs.Outcome];
static Results = List[jobs.Outcome];

fn read_jobs() ~> List[Job] {
    match jobs.next_command() {
        List[Str].Empty {} => [],
        List[Str].Item { value: let tool, rest: let args } => List[Job].Item {
            value: process.capture(process.command(tool, args, [])), rest: read_jobs(),
        },
    }
}

fn complete(output: jobs.Output) -> Bool {
    if output.truncated { false } else { output.eof }
}

# Negative statuses distinguish runner failures from every child exit code.
fn status(result: jobs.Outcome) -> Int {
    match result {
        jobs.Outcome.Denied {} => -1,
        jobs.Outcome.Unavailable {} => -2,
        jobs.Outcome.StartFailed {} => -3,
        jobs.Outcome.Finished { status: let exit, stdout: let out, stderr: let err, ... } =>
            if complete(out), complete(err) {
                match exit {
                    jobs.Termination.Exited { code: let code } => code,
                    jobs.Termination.Signaled { signal: let n } => 128 + n,
                }
            } else { -4 },
    }
}

fn publish(results: Results) ~> Int {
    match results {
        List[jobs.Outcome].Empty {} => 0,
        List[jobs.Outcome].Item { value: let result, rest: let rest } => {
            let code = status(result);
            match result {
                jobs.Outcome.Finished { stdout: let out, stderr: let err, ... } => jobs.report(code, out.bytes, err.bytes),
                _ => jobs.report(code, [], []),
            };
            let later = publish(rest);
            if code == 0 { later } else { 1 }
        },
    }
}

# The timer races the entire batch. No partial result is published if it wins.
fn main() ~> Int {
    match jobs.next_command() {
        List[Str].Empty {} => 2,
        List[Str].Item { value: let timer, rest: let args } => {
            let deadline = process.capture(process.command(timer, args, []));
            let group = task.Task.all[Q, P, jobs.Outcome](read_jobs());
            let race = task.Task.race[Q, P, Results, jobs.Outcome](group, deadline);
            match jobs.execute[Either[Results, jobs.Outcome]](race) {
                Either.Left { value: let results } => publish(results),
                Either.Right { value: let result } => if status(result) == 0 { 124 } else { 2 },
            }
        },
    }
}
