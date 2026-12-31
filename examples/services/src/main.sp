import numeric;
import os;
import service;
import task;

open static Q = service.Request;
open static P = service.Reply;
static Read = HandleResult[service.Bytes];
open static Job = task.Task[Q, P, Int];

fn first(result: Read) -> Int {
    match result {
        HandleResult[service.Bytes].StaleHandle {} => 0,
        HandleResult[service.Bytes].Ok { value: let bytes } => match bytes {
            List[os.Byte].Empty {} => 0,
            List[os.Byte].Item { value: let b, ... } => numeric.U8.to_int(b),
        },
    }
}

fn verify(old: HostHandle, current: HostHandle) -> Job {
    task {
        let winner = await task.Task.race[Q, P, Int, Read](service.tick(), service.read(old));
        match winner {
            Either[Int, Read].Right { value: HandleResult[service.Bytes].StaleHandle {} } => {
                let values = await task.Task.all[Q, P, Int]([
                    task.Task.map[Q, P, Read, Int](service.read(current), first),
                    service.tick(),
                ]);
                List.induct[Int](_ => Int, 0, (n, _, rest) => n + 100 * rest, values)
            },
            _ => 0,
        }
    }
}

fn main() -> Job {
    task {
        let saved = await service.scope[() -> HostHandle]([10u8],
            h => task.Task.done[Q, P, () -> HostHandle](() => h));
        let old = saved();
        match await service.read(old) {
            HandleResult[service.Bytes].StaleHandle {} =>
                await service.scope[Int]([20u8, 0u8, 255u8], h => verify(old, h)),
            _ => 0,
        }
    }
}
