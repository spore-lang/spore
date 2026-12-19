//! Closed provider selection. The manifest never selects a native library to load.
use crate::{cli::Permissions, util::fail_message};
use sporec_driver::platform::{Abi, Bindings, Checked, DataValue, Program, Signature};
use std::{
    ffi::OsString,
    io::{self, Write},
    process::ExitCode,
    task::Poll,
};

pub(crate) struct Console {
    args: Vec<String>,
}

fn bindings() -> Result<Bindings<Console>, String> {
    let mut bindings = Bindings::<Console>::new();
    bindings.export("run", Signature::runtime([], Abi::Int))?;
    bindings.operation(
        "argv",
        Signature::runtime([], Abi::Strings),
        |state, _, _| Ok(Poll::Ready(DataValue::Strings(state.args.clone()))),
    )?;
    bindings.operation(
        "stdout_write",
        Signature::runtime([Abi::Str], Abi::Int),
        |_, args, _| {
            let [DataValue::Str(text)] = args.as_slice() else {
                return Err("expected a string".into());
            };
            let mut out = io::stdout().lock();
            let status = match out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
                Ok(()) => 0,
                Err(err) => err.raw_os_error().unwrap_or(1),
            };
            Ok(Poll::Ready(DataValue::Int(status.into())))
        },
    )?;
    Ok(bindings)
}

pub(crate) enum Provider {
    Console(Program<Console>),
    #[cfg(unix)]
    Basic(Program<spore_batch::Host>),
}

pub(crate) fn link(checked: Checked, permissions: &Permissions) -> Result<Provider, String> {
    let origin = checked.origin().clone();
    match (origin.target.as_str(), origin.module.as_str()) {
        ("spore-console-v1", "native") if permissions == &Permissions::default() => {
            checked.link(&origin, bindings()?).map(Provider::Console)
        }
        #[cfg(unix)]
        ("spore-basic-cli-v1", "native")
            if origin.package == "basic-cli" && origin.version == "0.2.0" =>
        {
            checked
                .link(&origin, spore_batch::cli::operations()?)
                .map(Provider::Basic)
        }
        _ => {
            return Err(format!(
                "no compatible provider for {} ({}) with these permissions",
                origin.package, origin.target
            ));
        }
    }
    .map_err(|e| e.to_string())
}

impl Provider {
    pub(crate) fn run(
        self,
        name: Option<OsString>,
        arguments: Vec<OsString>,
        permissions: &Permissions,
    ) -> ExitCode {
        let package = match &self {
            Self::Console(p) => &p.name,
            #[cfg(unix)]
            Self::Basic(p) => &p.name,
        };
        let mut args = Vec::new();
        for arg in std::iter::once(name.unwrap_or_else(|| package.into())).chain(arguments) {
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
