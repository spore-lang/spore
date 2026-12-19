use super::*;

fn project() -> Project {
    let p = Project::new();
    p.write("src/main.sp", "import api; static main = api.read;");
    p.write(
        "third-party/src/native.sp",
        "pub fn read(h: HostHandle) ~> HandleResult[Int];",
    );
    p.write(
        "third-party/src/api.sp",
        "import native; pub static read = native.read;",
    );
    p.write(
        "third-party/src/bridge.sp",
        r#"
type Exports { pub field read: HostHandle ~> HandleResult[Int]; }
fn connect(app: HostHandle ~> HandleResult[Int]) -> Exports { Exports {read: app} }"#,
    );
    p
}

#[derive(Default)]
struct Host {
    table: Resources<i32>,
    reading: Option<Lease<i32>>,
}

#[test]
fn only_an_admitted_read_survives_close_and_stale_is_an_ordinary_reply() {
    let mut host = Bindings::<Host>::new();
    let sig = Signature::runtime([Abi::Handle], Abi::HandleResult(Box::new(Abi::Int)));
    host.export("read", sig.clone()).unwrap();
    host.operation("read", sig, |s, args, _| {
        let [DataValue::Handle(h)] = &args[..] else {
            panic!()
        };
        Ok(match s.table.acquire(h) {
            Ok(lease) => {
                s.reading = Some(lease);
                Poll::Pending
            }
            Err(_) => Poll::Ready(DataValue::StaleHandle(Abi::Int)),
        })
    })
    .unwrap();
    let program = project().link(host).unwrap();
    let mut a = program.instantiate(Host::default()).unwrap();
    let mut b = program.instantiate(Host::default()).unwrap();
    let h = a.state_mut().table.insert(10);
    let old = vec![DataValue::Handle(h.clone())];
    let stale = Progress::Returned(DataValue::StaleHandle(Abi::Int));
    let _other = b.state_mut().table.insert(99);
    assert_eq!(b.start("read", old.clone()).unwrap(), stale);
    assert!(a.start("read", vec![number(0)]).is_err());
    let Progress::Waiting(wake) = a.start("read", old.clone()).unwrap() else {
        panic!()
    };
    let close = a.state_mut().table.begin_close(&h).unwrap();
    assert_eq!(a.state_mut().table.finish_close(&close), Ok(Poll::Pending));
    assert!(a.resume(&wake, DataValue::StaleHandle(Abi::Bytes)).is_err());
    assert!(a.resume(&wake, number(10)).is_err());
    let value = *a.state_mut().reading.take().unwrap();
    let result = DataValue::HandleOk(Box::new(number(value)));
    assert_eq!(
        a.resume(&wake, result.clone()).unwrap(),
        Progress::Returned(result)
    );
    assert_eq!(
        a.state_mut().table.finish_close(&close),
        Ok(Poll::Ready(()))
    );
    assert_eq!(a.start("read", old.clone()).unwrap(), stale);
    let current = a.state_mut().table.insert(20);
    assert_eq!(a.start("read", old).unwrap(), stale);
    let result = a
        .run("read", vec![DataValue::Handle(current)], |s, _| {
            Ok(DataValue::HandleOk(Box::new(number(
                *s.reading.take().unwrap(),
            ))))
        })
        .unwrap();
    assert_eq!(result, DataValue::HandleOk(Box::new(number(20))));
}

#[test]
fn a_native_operation_must_have_an_explicit_stale_case() {
    let p = project();
    p.write(
        "third-party/src/native.sp",
        "pub fn read(h: HostHandle) ~> Int;",
    );
    p.write(
        "third-party/src/bridge.sp",
        r#"
type Exports { pub field read: HostHandle ~> Int; }
fn connect(app: HostHandle ~> Int) -> Exports { Exports {read: app} }"#,
    );
    p.reject("platform_abi");
}

#[test]
fn handle_construction_and_ticket_transport_are_closed() {
    let p = project();
    p.write("third-party/src/api.sp", "import native; pub fn read(h:HostHandle) ~> HandleResult[Int] { native.read(HostHandle {}) }");
    p.reject("invalid_constructor");
    let p = project();
    p.write(
        "third-party/src/bridge.sp",
        r#"import task;
fn Reply(n: Int) -> Type { Int }
type Exports { pub field read: task.Ticket[Int, Reply] -> Int; }
fn connect(app: HostHandle ~> HandleResult[Int]) -> Exports { Exports {read: t => t.request} }"#,
    );
    p.reject("platform_abi");
}
