import jobs;
import task;

## A CPU service over owned bytes. No VM closures cross the thread boundary.
pub fn sum_squares(input: jobs.Bytes) -> task.Task[jobs.Request, jobs.Reply, jobs.Sum] {
    task.Task.request[jobs.Request, jobs.Reply](jobs.Request.SumSquares { input: input })
}
