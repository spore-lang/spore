//! A buffer service and a logical clock on one shared task protocol.
use sporec_driver::platform::{Abi, Bindings, Checked, DataValue, Origin, Resources, Signature};
use std::{path::Path, task::Poll};

#[derive(Default)]
struct Host {
    buffers: Resources<Vec<u8>>,
    trace: Vec<&'static str>,
    readout: Vec<u8>,
}

fn bindings() -> Result<Bindings<Host>, String> {
    let mut host = Bindings::<Host>::new();
    let tick = Signature::runtime([], Abi::Int);
    let access = |ty| Signature::runtime([Abi::Handle], Abi::HandleResult(Box::new(ty)));
    host.export("run", tick.clone())?;
    host.operation("tick", tick, |s, _, _| {
        s.trace.push("tick");
        Ok(Poll::Ready(DataValue::Int(3.into())))
    })?;
    host.operation(
        "open",
        Signature::runtime([Abi::Bytes], Abi::Handle),
        |s, mut args, _| {
            let Some(DataValue::Bytes(bytes)) = args.pop() else {
                return Err("expected bytes".into());
            };
            s.trace.push("open");
            Ok(Poll::Ready(DataValue::Handle(s.buffers.insert(bytes))))
        },
    )?;
    host.operation("read", access(Abi::Bytes), |s, args, _| {
        let [DataValue::Handle(h)] = &args[..] else {
            return Err("expected a handle".into());
        };
        let result = match s.buffers.acquire(h) {
            Ok(lease) => {
                s.trace.push("read");
                s.readout.extend_from_slice(&lease);
                DataValue::HandleOk(Box::new(DataValue::Bytes(lease.to_vec())))
            }
            Err(_) => {
                s.trace.push("stale");
                DataValue::StaleHandle(Abi::Bytes)
            }
        };
        Ok(Poll::Ready(result))
    })?;
    host.operation("close", access(Abi::Unit), |s, args, _| {
        let [DataValue::Handle(h)] = &args[..] else {
            return Err("expected a handle".into());
        };
        let Ok(closing) = s.buffers.begin_close(h) else {
            return Ok(Poll::Ready(DataValue::StaleHandle(Abi::Unit)));
        };
        // All reads in this provider are synchronous. An asynchronous host
        // would keep the Closing token and retry after the final read drains.
        match s.buffers.finish_close(&closing) {
            Ok(Poll::Ready(_)) => {
                s.trace.push("close");
                Ok(Poll::Ready(DataValue::HandleOk(Box::new(DataValue::Unit))))
            }
            _ => Err("unexpected outstanding buffer operation".into()),
        }
    })?;
    Ok(host)
}

fn run() -> Result<(DataValue, Host), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/services");
    let provider = Origin {
        root: root
            .join("memory")
            .canonicalize()
            .map_err(|e| e.to_string())?,
        package: "memory".into(),
        version: "0.0.1-alpha.1".into(),
        module: "native".into(),
        target: "memory-v1".into(),
    };
    let program = Checked::load(&root)
        .map_err(|e| e.to_string())?
        .link(&provider, bindings()?)
        .map_err(|e| e.to_string())?;
    let mut instance = program.instantiate(Host::default())?;
    let result = instance.run("run", vec![], |_, _| Err("unexpected suspension".into()))?;
    instance.close()?;
    Ok((result, std::mem::take(instance.state_mut())))
}

fn main() -> Result<(), String> {
    let (DataValue::Int(value), host) = run()? else {
        return Err("expected an integer export".into());
    };
    println!(
        "{}",
        serde_json::json!([value.to_string(), host.trace, host.readout])
    );
    Ok(())
}

#[test]
fn a_fresh_ticket_cannot_revive_a_closed_resource() {
    let (value, host) = run().unwrap();
    assert_eq!(host.readout, [20, 0, 255]);
    assert_eq!(value, DataValue::Int(320.into()));
    assert_eq!(
        host.trace,
        [
            "open", "close", "stale", "open", "stale", "tick", "read", "close"
        ]
    );
}
