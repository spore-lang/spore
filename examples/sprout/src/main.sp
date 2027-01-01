import cli;
import clock;
import jobs;
import process;
import task;

static Q = jobs.Request;
static P = jobs.Reply;
static Job = task.Task[Q, P, jobs.Outcome];
static Results = List[jobs.Outcome];
open static Args = List[Str];

fn codes(text: Str) -> List[Int] {
    List.map[Scalar, Int](Scalar.to_int, Str.scalars(text))
}

fn seconds(xs: List[Int], n: Int) -> Int {
    match xs {
        List[Int].Empty {} => n,
        List[Int].Item { value: let digit, rest: let rest } => {
            let next = n * 10 + digit - 48;
            if digit >= 48, digit <= 57, next <= 86400 { seconds(rest, next) } else { 0 }
        },
    }
}

# Preserve empty groups: a leading, trailing or doubled separator is an error.
fn split(args: Args) -> List[Args] {
    List.induct[Str](_ => List[Args], [[]], (s, _, groups) => {
        if s == ":::" { List[Args].Item { value: [], rest: groups } } else {
            match groups {
                List[Args].Item { value: let command, rest: let tail } => List[Args].Item {
                    value: List[Str].Item { value: s, rest: command }, rest: tail,
                },
                _ => [],
            }
        }
    }, args)
}

fn valid(groups: List[Args], remaining: Int) -> Bool {
    match groups {
        List[Args].Empty {} => true,
        List[Args].Item { value: let cmd, rest: let tail } => {
            match cmd {
                List[Str].Item { value: let tool, ... }
                    when (remaining > 0, List[Int].Item { value: 47, ... } = codes(tool)) => valid(tail, remaining - 1),
                _ => false,
            }
        },
    }
}

fn plan(groups: List[Args]) -> List[Job] {
    List.induct[Args](_ => List[Job], [], (cmd, _, rest) => match cmd {
        List[Str].Empty {} => rest,
        List[Str].Item { value: let tool, rest: let args } => List[Job].Item {
            value: process.capture(process.command(tool, args, [])), rest: rest,
        },
    }, groups)
}

fn complete(output: jobs.Output) -> Bool {
    if output.truncated { false } else { output.eof }
}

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

fn label(code: Int) ~> Bool {
    if code == -1 { cli.error("denied") } else if code == -2 { cli.error("unavailable") } else if code == -3 {
        cli.error("failed to start")
    } else if code == -4 { cli.error("incomplete output") } else if cli.error("status ") { cli.number(true, code) } else { false }
}

fn publish(results: Results, index: Int, exit: cli.Exit) ~> cli.Exit {
    match results {
        List[jobs.Outcome].Empty {} => exit,
        List[jobs.Outcome].Item { value: let result, rest: let rest } => {
            let code = status(result);
            let sent = match result {
                jobs.Outcome.Finished { stdout: let out, stderr: let err, ... } =>
                    if cli.write(false, out.bytes) { cli.write(true, err.bytes) } else { false },
                _ => true,
            };
            match sent {
                Bool.False {} => cli.Exit.Usage {},
                _ when (Bool.False {} = cli.error("[sprout ")) => cli.Exit.Usage {},
                _ when (Bool.False {} = cli.number(true, index)) => cli.Exit.Usage {},
                _ when (Bool.False {} = cli.error("] ")) => cli.Exit.Usage {},
                _ when (Bool.False {} = label(code)) => cli.Exit.Usage {},
                _ when cli.error("\n") => publish(rest, index + 1, if code == 0 { exit } else { cli.Exit.Failure {} }),
                _ => cli.Exit.Usage {},
            }
        },
    }
}

fn batch(timeout: Int, groups: List[Args]) ~> cli.Exit {
    let group = task.Task.all[Q, P, jobs.Outcome](plan(groups));
    let race = task.Task.race[Q, P, Results, Bool](group, clock.after(timeout * 1000));
    match jobs.execute[Either[Results, Bool]](race) {
        Either.Left { value: let results } => publish(results, 1, cli.Exit.Success {}),
        Either.Right { value: let elapsed } => if elapsed {
            cli.error("sprout: timed out\n");
            cli.Exit.Status { code: 124 }
        } else {
            cli.error("sprout: timer failed\n");
            cli.Exit.Usage {}
        },
    }
}

fn usage() ~> cli.Exit {
    cli.error("usage: sprout SECONDS /path/to/program [args...] [::: /path/to/program ...]\n");
    cli.Exit.Usage {}
}

fn main(args: Args) ~> cli.Exit {
    match args {
        List[Str].Item { rest: List[Str].Item { value: let text, rest: let commands }, ... } => {
            let timeout = seconds(codes(text), 0);
            let groups = split(commands);
            if timeout > 0, valid(groups, 8) { batch(timeout, groups) } else { usage() }
        },
        _ => usage(),
    }
}

fn test_reject_malformed_groups() -> Bool {
    if valid(split(["echo"]), 8) { false } else if valid(split(["/bin/echo", ":::"]), 8) { false } else {
        valid(split(["/bin/echo", "", ":::", "/bin/echo", "* $HOME"]), 8)
    }
}

fn test_deadline_bounds() -> Bool {
    if seconds(codes("86400"), 0) == 86400, seconds(codes("86401"), 0) == 0,
    seconds(codes("-1"), 0) == 0 { true } else { false }
}
