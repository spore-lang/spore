import os;
import task;

pub static Bytes = List[os.Byte];

# Both services share one request type. Each request selects its own reply.
pub type Request {
    cases {
        case Open { pub field data: Bytes; }
        case Read { pub field handle: HostHandle; }
        case Close { pub field handle: HostHandle; }
        case Tick;
    }
}

pub fn Reply(q: Request) -> Type {
    match q {
        Request.Open { ... } => HostHandle,
        Request.Read { ... } => HandleResult[Bytes],
        Request.Close { ... } => HandleResult[Unit],
        Request.Tick {} => Int,
    }
}

pub fn scope[A: Type](data: Bytes, use: HostHandle -> task.Task[Request, Reply, A])
    -> task.Task[Request, Reply, A] {
    task.Task.with_resource[Request, Reply, A](
        Request.Open { data: data }, use,
        h => task.Cleanup.request[Request, Reply](Request.Close { handle: h }),
    )
}

pub fn read(h: HostHandle) -> task.Task[Request, Reply, HandleResult[Bytes]] {
    task.Task.request[Request, Reply](Request.Read { handle: h })
}

pub fn tick() -> task.Task[Request, Reply, Int] {
    task.Task.request[Request, Reply](Request.Tick {})
}
