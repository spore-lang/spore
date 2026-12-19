import driver;
import task;

static Reply = driver.Reply;
static Job = task.Task[Int, Reply, Int];
fn read_then_plan() -> task.Task[Int, Reply, Job] {
    task.Task.with_resource[Int, Reply, Job](
        1,
        h => task.Task.request_then[Int, Reply, Job](
            h + 1, n => task.Task.done[Int, Reply, Job](driver.issue(n + 1))
        ),
        h => task.Cleanup.request[Int, Reply](h + 4),
    )
}
fn main() ~> (: Int, : Int, : Int) {
    let log = Ref.new(0);
    let d = driver.sequential(log);
    let job = task.run(d, read_then_plan());
    let before = Ref.get(log);
    let n = task.run(d, job);
    (before, Ref.get(log), n)
}
