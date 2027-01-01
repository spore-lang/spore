import jobs;
import os;
import process;
import stream;
import task;
import workers;

static Q = jobs.Request;
static P = jobs.Reply;
static Job = task.Task[Q, P, Int];

fn failed(code: Int) -> Job { task.Task.done[Q, P, Int](0 - code) }

# A report has two pairs of samples. Reject an incomplete record.
fn calculate(data: jobs.Bytes) -> Job {
    match data {
        List[os.Byte].Item { value: let a, rest:
            List[os.Byte].Item { value: let b, rest:
                List[os.Byte].Item { value: let c, rest:
                    List[os.Byte].Item { value: let d, rest: List[os.Byte].Empty {} }
                }
            }
        } => {
            let parts = task.Task.all[Q, P, jobs.Sum]([
                workers.sum_squares([a, b]),
                workers.sum_squares([c, d]),
            ]);
            task.Task.map[Q, P, List[jobs.Sum], Int](parts, values => match values {
                List[jobs.Sum].Item { value: jobs.Sum.Value { value: let x }, rest:
                    List[jobs.Sum].Item { value: jobs.Sum.Value { value: let y }, ... }
                } => x + y,
                _ => 0 - 4,
            })
        },
        _ => failed(3),
    }
}

fn report(cmd: jobs.Command) -> Job {
    task.Task.bind[Q, P, jobs.Outcome, Int](process.capture(cmd), result => match result {
        jobs.Outcome.Finished {
            status: jobs.Termination.Exited { code: let code },
            written: let written, stdout: let out, stderr: let err,
        } => if code == 0, written, out.eof, err.eof {
            if out.truncated { failed(2) } else { calculate(out.bytes) }
        } else { failed(2) },
        _ => failed(1),
    })
}

# Each pull runs one complete report. No live pipe or process handle escapes.
static Commands = List[jobs.Command];
static Item = stream.Step[Commands, Int];

fn pull(commands: Commands) -> task.Task[Q, P, Item] {
    match commands {
        List[jobs.Command].Empty {} => task.Task.done[Q, P, Item](stream.Step[Commands, Int].End {}),
        List[jobs.Command].Item { value: let cmd, rest: let next } =>
            task.Task.map[Q, P, Int, Item](report(cmd),
                n => stream.Step[Commands, Int].Yield { value: n, rest: next }
            ),
    }
}

fn main() ~> Int {
    let reports = stream.Stream[Q, P, Commands, Int] {
        initial: [process.command("exporter", [], [1u8, 2u8, 3u8, 4u8])],
        pull: pull,
    };
    let one = Nat.Succ { previous: Nat.Zero {} };
    let values = jobs.execute[List[Int]](stream.take[Q, P, Commands, Int](reports, one));
    match values {
        List[Int].Item { value: let value, ... } => value,
        List[Int].Empty {} => 0,
    }
}
