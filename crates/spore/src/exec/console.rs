//! Closed provider selection. The manifest never selects a native library to load.
use crate::{cli::Permissions, util::fail_message};
use sporec_driver::{
    build::{self, Entry},
    platform::{
        Bindings, Checked, DataValue, Program,
        console::{self, Console},
    },
};
use std::{ffi::OsString, process::ExitCode};

enum Selected {
    Console(Bindings<Console>),
    #[cfg(unix)]
    Basic(Bindings<spore_batch::Host>),
}

fn select(checked: &Checked, permissions: &Permissions) -> Result<Selected, String> {
    let origin = checked.origin();
    match (origin.target.as_str(), origin.module.as_str()) {
        ("spore-console-v1", "native") if permissions == &Permissions::default() => {
            console::bindings().map(Selected::Console)
        }
        #[cfg(unix)]
        ("spore-basic-cli-v1", "native")
            if origin.package == "basic-cli"
                && matches!(origin.version.as_str(), "0.0.1-alpha.1" | "0.2.0") =>
        {
            spore_batch::cli::operations().map(Selected::Basic)
        }
        _ => Err(format!(
            "no compatible provider for {} ({}) with these permissions",
            origin.package, origin.target
        )),
    }
}

pub(crate) fn compile(
    checked: &Checked,
    permissions: &Permissions,
) -> Result<build::Program, String> {
    match select(checked, permissions)? {
        Selected::Console(bindings) => checked.native(&bindings, Entry::Console),
        #[cfg(unix)]
        Selected::Basic(bindings) => checked.native(
            &bindings,
            Entry::Basic {
                read: permissions.read_argv,
                terminal: permissions.terminal,
                exec: permissions.exec_argv.clone(),
            },
        ),
    }
}

pub(crate) enum Provider {
    Console(Program<Console>),
    #[cfg(unix)]
    Basic(Program<spore_batch::Host>),
}

pub(crate) fn link(checked: Checked, permissions: &Permissions) -> Result<Provider, String> {
    let origin = checked.origin().clone();
    match select(&checked, permissions)? {
        Selected::Console(bindings) => checked.link(&origin, bindings).map(Provider::Console),
        #[cfg(unix)]
        Selected::Basic(bindings) => checked.link(&origin, bindings).map(Provider::Basic),
    }
    .map_err(|e| e.to_string())
}

impl Provider {
    pub(crate) fn run(self, arguments: Vec<OsString>, permissions: &Permissions) -> ExitCode {
        let package = match &self {
            Self::Console(p) => &p.name,
            #[cfg(unix)]
            Self::Basic(p) => &p.name,
        };
        let mut args = vec![package.clone()];
        for arg in arguments {
            let Ok(text) = arg.into_string() else {
                eprintln!("console arguments must be valid UTF-8");
                return ExitCode::from(2);
            };
            args.push(text);
        }
        let result = match self {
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
                let host = spore_batch::cli::instance(
                    args,
                    permissions.read_argv,
                    permissions.terminal,
                    commands,
                );
                program.instantiate(host).and_then(|mut instance| {
                    let code = instance.run("run", vec![], spore_batch::Host::wait)?;
                    if instance.state().outstanding() != 0 {
                        return Err("unfinished platform work".into());
                    }
                    instance.close()?;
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
