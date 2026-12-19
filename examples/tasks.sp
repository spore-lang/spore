import task;

type Ask { pub field number: Int; }
fn Reply(request: Ask) -> Type { Int }

fn increment(start: Int) -> task.Task[Ask, Reply, Int] {
    task {
        let n = await task.Task.done[Ask, Reply, Int](start);
        n + 1
    }
}

fn main() -> Int {
    match increment(40) {
        task.Task[Ask, Reply, Int].Done { value: let n } => n,
        _ => 0,
    }
}
