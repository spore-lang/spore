//! Closed provider selection. The manifest never selects a native library to load.
use crate::{cli::Permissions, util::fail_message};
use sporec_driver::{
    CheckFailure,
    build::{Entry, Prepared},
    platform::{
        Bindings, Checked, DataValue, Origin, Program, Snapshot,
        console::{self, Console},
    },
};
use std::{ffi::OsString, process::ExitCode};

#[cfg(unix)]
use sporec_driver::platform::worker::Worker;

enum Selected {
    Console(Bindings<Console>, Entry),
    #[cfg(unix)]
    Basic(Bindings<spore_batch::Host>),
}

fn select(origin: &Origin, permissions: &Permissions, provided: bool) -> Result<Selected, String> {
    if provided {
        if permissions != &Permissions::default() {
            return Err("basic-cli permissions are unavailable with --host".into());
        }
        return console::stdout().map(|b| Selected::Console(b, Entry::Stdout));
    }
    match (origin.target.as_str(), origin.module.as_str()) {
        ("spore-console-v1", "native") if permissions == &Permissions::default() => {
            console::bindings().map(|b| Selected::Console(b, Entry::Console))
        }
        #[cfg(unix)]
        _ if spore_batch::cli::supports(origin) => {
            spore_batch::cli::operations().map(Selected::Basic)
        }
        _ => Err(format!(
            "no compatible provider for {} ({}) with these permissions",
            origin.package, origin.target
        )),
    }
}

pub(crate) fn compile(
    snapshot: Snapshot,
    permissions: &Permissions,
) -> Result<Prepared, CheckFailure> {
    #[cfg(unix)]
    if let Some(worker) = snapshot.worker() {
        if permissions != &Permissions::default() {
            return Err(CheckFailure::Message(
                "basic-cli permissions are unavailable with --host".into(),
            ));
        }
        let bindings = worker.bindings().map_err(CheckFailure::Message)?;
        let entry = Entry::Worker(worker.bytes().to_owned());
        return Prepared::project(snapshot, &bindings, entry);
    }
    match select(snapshot.origin(), permissions, snapshot.has_provider())
        .map_err(CheckFailure::Message)?
    {
        Selected::Console(bindings, entry) => Prepared::project(snapshot, &bindings, entry),
        #[cfg(unix)]
        Selected::Basic(bindings) => Prepared::project(
            snapshot,
            &bindings,
            Entry::Basic {
                read: permissions.read_argv,
                output_file: permissions.output_file,
                terminal: permissions.terminal,
                exec: permissions.exec_argv.clone(),
            },
        ),
    }
}

pub(crate) enum Provider {
    #[cfg(unix)]
    Worker(Program<Worker>, Vec<u8>),
    Console(Program<Console>),
    #[cfg(unix)]
    Basic(Program<spore_batch::Host>),
}

pub(crate) fn link(checked: Checked, permissions: &Permissions) -> Result<Provider, String> {
    let origin = checked.origin().clone();
    #[cfg(unix)]
    if let Some(bundle) = checked.worker() {
        if permissions != &Permissions::default() {
            return Err("basic-cli permissions are unavailable with --host".into());
        }
        let table = bundle.bindings()?;
        let bytes = bundle.bytes().to_vec();
        let program = checked.link(&origin, table).map_err(|e| e.to_string())?;
        return Ok(Provider::Worker(program, bytes));
    }
    match select(&origin, permissions, checked.has_provider())? {
        Selected::Console(bindings, _) => checked.link(&origin, bindings).map(Provider::Console),
        #[cfg(unix)]
        Selected::Basic(bindings) => checked.link(&origin, bindings).map(Provider::Basic),
    }
    .map_err(|e| e.to_string())
}

impl Provider {
    pub(crate) fn run(
        self,
        argv0: String,
        arguments: Vec<OsString>,
        permissions: &Permissions,
    ) -> ExitCode {
        let mut args = vec![argv0];
        for arg in arguments {
            let Ok(text) = arg.into_string() else {
                eprintln!("console arguments must be valid UTF-8");
                return ExitCode::from(2);
            };
            args.push(text);
        }
        let result = match self {
            #[cfg(unix)]
            Self::Worker(program, bytes) => Worker::start(&bytes)
                .and_then(|(_, host)| program.instantiate(host))
                .and_then(|mut instance| {
                    let code = instance.run("run", vec![], |_, _| {
                        Err("unexpected pending worker operation".into())
                    })?;
                    instance.close()?;
                    instance.state_mut().close()?;
                    Ok(code)
                }),
            Self::Console(program) => {
                program
                    .instantiate(Console { args })
                    .and_then(|mut instance| {
                        let code = instance.run("run", vec![], |_, _| {
                            Err("unexpected pending console operation".into())
                        })?;
                        instance.close()?;
                        Ok(code)
                    })
            }
            #[cfg(unix)]
            Self::Basic(program) => {
                let commands = permissions
                    .exec_argv
                    .as_ref()
                    .map(|(n, sep)| (*n, sep.as_str()));
                spore_batch::cli::launch(
                    args,
                    permissions.read_argv,
                    permissions.terminal,
                    commands,
                    permissions.output_file,
                )
                .and_then(|host| program.instantiate(host))
                .and_then(|mut instance| {
                    let code = instance.run("run", vec![], spore_batch::Host::wait)?;
                    instance.close()?;
                    let success = matches!(&code, DataValue::Int(n) if *n == 0.into());
                    spore_batch::cli::finish(instance.state_mut(), success)?;
                    Ok(code)
                })
            }
        };
        match result {
            Ok(DataValue::Int(n)) => match u8::try_from(n) {
                Ok(code) => ExitCode::from(code),
                Err(_) => fail_message("platform exit code outside 0..255", false),
            },
            Ok(_) => fail_message("expected an integer exit code", false),
            Err(message) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
        }
    }
}

pub(super) fn audit(checked: &Checked) -> Result<sporec_driver::platform::audit::Audit, String> {
    #[cfg(unix)]
    if let Some(bundle) = checked.worker() {
        let mut result = checked.audit_linked(&bundle.bindings()?)?;
        result.provider_source = Some(bundle.description());
        result
            .required_capabilities
            .push("process.unsandboxed".into());
        return Ok(result);
    }
    match select(
        checked.origin(),
        &Permissions::default(),
        checked.has_provider(),
    ) {
        Ok(Selected::Console(bindings, entry)) => {
            let mut report = checked.audit_linked(&bindings)?;
            if matches!(entry, Entry::Console)
                && report.externs.iter().any(|d| {
                    d.runtime == Some(true)
                        && d.name.rsplit('.').next() == Some(console::STDOUT_WRITE)
                })
            {
                report
                    .required_capabilities
                    .push(console::STDOUT_CAPABILITY.into());
            }
            Ok(report)
        }
        #[cfg(unix)]
        Ok(Selected::Basic(bindings)) => checked.audit_linked(&bindings),
        Err(_) if !checked.has_provider() => Ok(checked.audit()),
        Err(e) => Err(e),
    }
}
