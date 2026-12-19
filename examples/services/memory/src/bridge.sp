import service;
import native;
import task;

static Q = service.Request;
static P = service.Reply;
static Ticket = task.Ticket[Q, P];

fn dispatch(q: Q) ~> service.Reply(q) {
    match q {
        service.Request.Open { data: let bytes } => native.open(bytes),
        service.Request.Read { handle: let h } => native.read(h),
        service.Request.Close { handle: let h } => native.close(h),
        service.Request.Tick {} => native.tick(),
    }
}

# A deterministic test provider. Commit only when selected, newest first.
# Cancelling a queued ticket therefore never needs to undo host work.
fn driver() ~> task.Driver[Q, P] {
    let queued = Ref.new[List[Ticket]]([]);
    let submit = (t: Ticket) => Ref.set(queued, List[Ticket].Item { value: t, rest: Ref.get(queued) });
    task.Driver[Q, P] {
        submit: submit,
        submit_cleanup: submit,
        poll: () => task.Poll[Q, P].Pending {},
        wait_any: () => match Ref.get(queued) {
            List[Ticket].Empty {} => task.Poll[Q, P].Pending {},
            List[Ticket].Item { value: let t, rest: let tail } => {
                Ref.set(queued, tail);
                let reply = dispatch(t.request);
                task.Poll[Q, P].Ready { completed: task.Completed[Q, P] { ticket: t, reply: reply } }
            },
        },
        cancel: t => {
            let ts = Ref.get(queued);
            let keep = List.inductor[Ticket](_ => List[Ticket], [],
                (u, _, rest) => if t.same(u) { rest } else { List[Ticket].Item { value: u, rest: rest } }, ts);
            Ref.set(queued, keep);
            task.CancelOutcome[Q, P, t.request].Cancelled {}
        },
    }
}

type Exports { pub field run: () ~> Int; }

fn connect(app: () -> task.Task[Q, P, Int]) -> Exports {
    Exports { run: () => task.run(driver(), app()) }
}
