//! An embedding application with two independent message sinks. Each
//! round starts both instances before the event loop handles any reply.
use sporec_driver::platform::{
    Abi, Bindings, Checked, DataValue, Origin, Progress, Signature, Wake,
};
use std::{path::Path, sync::mpsc, task::Poll};

struct Mailbox {
    id: usize,
    messages: Vec<String>,
    events: mpsc::Sender<(usize, String)>,
    waiting: Option<Wake>,
}

fn bindings() -> Result<Bindings<Mailbox>, String> {
    let mut host = Bindings::<Mailbox>::new();
    let write = Signature::runtime([Abi::Str], Abi::Unit);
    host.export("send", write.clone())?;
    host.operation("post", write, |state, args, _| {
        let [DataValue::Str(text)] = args.as_slice() else {
            return Err("expected one message".into());
        };
        state
            .events
            .send((state.id, text.clone()))
            .map_err(|e| e.to_string())?;
        state.messages.push(text.clone());
        Ok(Poll::Ready(DataValue::Unit))
    })?;
    host.operation(
        "receive",
        Signature::runtime([], Abi::Str),
        |state, _, wake| {
            state.waiting = Some(wake);
            Ok(Poll::Pending)
        },
    )?;
    Ok(host)
}

fn run(inputs: &[String]) -> Result<[Vec<String>; 2], String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/events");
    let provider = Origin {
        root: root
            .join("mailbox")
            .canonicalize()
            .map_err(|e| e.to_string())?,
        package: "mailbox".into(),
        version: "0.0.1-alpha.1".into(),
        module: "queue".into(),
        target: "event-loop-v1".into(),
    };
    let program = Checked::load(&root)
        .map_err(|e| e.to_string())?
        .link(&provider, bindings()?)
        .map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let start = |id| {
        program.instantiate(Mailbox {
            id,
            messages: vec![],
            events: tx.clone(),
            waiting: None,
        })
    };
    let mut instances = [start(0)?, start(1)?];
    for round in inputs.chunks(2) {
        for (instance, text) in instances.iter_mut().zip(round) {
            let Progress::Waiting(_) =
                instance.start("send", vec![DataValue::Str(text.clone())])?
            else {
                return Err("message did not suspend".into());
            };
        }
        // post() committed before receive() installed a wake. The channel
        // retained the event while the other instance was running.
        for _ in round {
            let (id, text) = rx.try_recv().map_err(|e| e.to_string())?;
            let instance = &mut instances[id];
            let wake = instance
                .state_mut()
                .waiting
                .take()
                .ok_or("unexpected message")?;
            if instance.resume(&wake, DataValue::Str(text))? != Progress::Returned(DataValue::Unit)
            {
                return Err("expected the message acknowledgement to finish the task".into());
            }
        }
    }
    for instance in &mut instances {
        instance.close()?;
    }
    Ok(instances.map(|mut instance| std::mem::take(&mut instance.state_mut().messages)))
}

fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let output = run(&args)?;
    println!("{}", serde_json::json!(output));
    Ok(())
}

#[test]
fn both_instances_can_wait_on_the_same_channel() {
    let inputs = ["1", "2", "3"].map(str::to_owned);
    assert_eq!(run(&inputs).unwrap(), [vec!["1", "3"], vec!["2"]]);
}
