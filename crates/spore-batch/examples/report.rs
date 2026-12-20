//! Run the checked report with a deliberately narrow, instance-local grant.
#[cfg(unix)]
fn main() -> Result<(), String> {
    use spore_batch::{Grant, Host, Limits, link};
    use sporec_driver::platform::DataValue;
    use std::path::Path;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/batch");
    let program = link(&root, &root.join("platform"))?;
    let host = Host::new(Limits::default(), |request| {
        (request.tool == "exporter" && request.args.is_empty()).then(|| Grant {
            program: "/bin/cat".into(),
            directory: "/".into(),
            environment: Default::default(),
        })
    })
    .with_computation();
    let mut instance = program.instantiate(host)?;
    let DataValue::Int(result) = instance.run("run", vec![], Host::wait)? else {
        return Err("expected a report number".into());
    };
    if instance.state_mut().outstanding() != 0 {
        return Err("report left outstanding work".into());
    }
    instance.close()?;
    println!("{result}");
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("The reference batch host requires Unix.");
}
