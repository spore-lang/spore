import os;
import native;
import task;

pub open static Bytes = List[os.Byte];

## Read one argument vector supplied by this instance. An empty list ends the batch.
pub fn next_command() ~> List[Str] { native.next_command() }

## Deliver a result to the instance's explicit report sink, not the process console.
pub fn report(status: Int, stdout: Bytes, stderr: Bytes) ~> Unit {
    native.report(status, stdout, stderr)
}

pub type Command {
    pub field tool: Str;
    pub field args: List[Str];
    pub field input: Bytes;
}

pub type Output {
    pub field bytes: Bytes;
    pub field truncated: Bool;
    pub field eof: Bool;
}

pub type Termination {
    cases {
        Exited { pub field code: Int; }
        Signaled { pub field signal: Int; }
    }
}

pub type Outcome {
    cases {
        Denied;
        Unavailable;
        StartFailed;
        Finished {
            pub field status: Termination;
            pub field written: Bool;
            pub field stdout: Output;
            pub field stderr: Output;
        }
    }
}

pub type Sum {
    cases {
        Denied;
        Unavailable;
        Value { pub field value: Int; }
    }
}

pub type Request {
    cases {
        Capture { pub field command: Command; }
        SumSquares { pub field input: Bytes; }
    }
}

pub fn Reply(q: Request) -> Type {
    match q {
        Request.Capture { ... } => Outcome,
        Request.SumSquares { ... } => Sum,
    }
}

## A raw capture request returns an Outcome, independently of the other services.
pub fn capture_reply(cmd: Command) -> (Reply(Request.Capture { command: cmd }) ~= Outcome) {
    refl(Outcome)
}

pub(process) fn capture(cmd: Command) -> task.Task[Request, Reply, Outcome] {
    task.Task.request[Request, Reply](Request.Capture { command: cmd })
}

pub(workers) fn sum_squares(input: Bytes) -> task.Task[Request, Reply, Sum] {
    task.Task.request[Request, Reply](Request.SumSquares { input: input })
}

fn submit(q: Request) ~> Int {
    match q {
        Request.Capture { command: let cmd } => native.capture(cmd.tool, cmd.args, cmd.input),
        Request.SumSquares { input: let data } => native.sum_squares(data),
    }
}

fn output(stderr: Bool) ~> Output {
    Output { bytes: native.bytes(stderr), truncated: native.truncated(stderr), eof: native.eof(stderr) }
}

fn outcome() ~> Outcome {
    if native.denied() { Outcome.Denied {} } else if native.available() {
        if native.started() {
            let code = native.result();
            let status = if code < 0 {
                Termination.Signaled { signal: 0 - code }
            } else {
                Termination.Exited { code: code }
            };
            Outcome.Finished { status: status, written: native.written(), stdout: output(false), stderr: output(true) }
        } else { Outcome.StartFailed {} }
    } else { Outcome.Unavailable {} }
}

fn reply(q: Request) ~> Reply(q) {
    match q {
        Request.Capture { ... } => outcome(),
        Request.SumSquares { ... } => if native.denied() {
            Sum.Denied {}
        } else if native.available() {
            Sum.Value { value: native.result() }
        } else { Sum.Unavailable {} },
    }
}

static Ticket = task.Ticket[Request, Reply];
static Answer = task.Poll[Request, Reply];
type Entry { pub field key: Int; pub field ticket: Ticket; }

fn remove(table: Ref[List[Entry]], key: Int) ~> Unit {
    let entries = Ref.get(table);
    let keep = List.induct[Entry](_ => List[Entry], [], (e, _, rest) =>
        if e.key == key { rest } else { List[Entry].Item { value: e, rest: rest } },
        entries
    );
    Ref.set(table, keep)
}

fn wait(table: Ref[List[Entry]]) ~> Answer {
    let key = native.wait_any();
    let entries = Ref.get(table);
    let found = List.induct[Entry](_ => List[Ticket], [], (e, _, rest) =>
        if e.key == key { [e.ticket] } else { rest },
        entries
    );
    match found {
        # The executor rejects Pending from wait_any as a driver error.
        List[Ticket].Empty {} => task.Poll[Request, Reply].Pending {},
        List[Ticket].Item { value: let t, ... } => {
            remove(table, key);
            let value = reply(t.request);
            native.finish();
            task.Poll[Request, Reply].Ready { completed: task.Completed[Request, Reply] { ticket: t, reply: value } }
        },
    }
}

fn driver() ~> task.Driver[Request, Reply] {
    let table = Ref.new[List[Entry]]([]);
    let send = (t: Ticket) => {
        let key = submit(t.request);
        let e = Entry { key: key, ticket: t };
        Ref.set(table, List[Entry].Item { value: e, rest: Ref.get(table) })
    };
    task.Driver[Request, Reply] {
        submit: send,
        submit_cleanup: send,
        poll: () => task.Poll[Request, Reply].Pending {},
        wait_any: () => wait(table),
        cancel: t => {
            let entries = Ref.get(table);
            let key = List.induct[Entry](_ => Int, 0, (e, _, rest) =>
                if e.ticket.same(t) { e.key } else { rest },
                entries
            );
            remove(table, key);
            if native.cancel(key) {
                let value = reply(t.request);
                native.finish();
                task.CancelOutcome[Request, Reply, t.request].AlreadyCompleted { reply: value }
            } else {
                task.CancelOutcome[Request, Reply, t.request].Cancelled {}
            }
        },
    }
}

## Run one composed job in a fresh ticket scope.
pub fn@<w> execute[A: Type@<w>](plan: task.Task[Request, Reply, A]) ~> A {
    task.run(driver(), plan)
}
