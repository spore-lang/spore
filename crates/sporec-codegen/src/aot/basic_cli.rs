// Linked into a compiled basic-cli program, not into the compiler.
use spore_batch::{
    Host,
    cli::{self, Bindings, Handle, Value as Data},
};
use spore_rt::task::TaskValue;
use std::process::ExitCode;

struct Provider {
    bindings: Bindings<Host>,
    host: Host,
}

fn from_host(value: Data) -> Result<V> {
    Ok(match value {
        Data::Unit => V::unit(),
        Data::Bool(b) => V::boolean(b),
        Data::Int(n) => V::decimal(&n.to_string())?,
        Data::Str(s) => V::text(s),
        Data::Strings(items) => V::list(
            "List[Str].Empty",
            "List[Str].Item",
            items.into_iter().map(V::text),
        ),
        Data::Bytes(bytes) => V::bytes(bytes),
        Data::Handle(h) => V::handle(h),
        Data::HandleOk(v) => V::record(
            "builtin.HandleResult.Ok",
            "HandleResult.Ok",
            vec![("value", from_host(*v)?)],
        ),
        Data::StaleHandle(_) => V::record(
            "builtin.HandleResult.StaleHandle",
            "HandleResult.StaleHandle",
            vec![],
        ),
    })
}

fn request(vm: &mut Runtime, name: &str, args: Vec<Data>) -> Result<Next> {
    let provider = vm.host::<Provider>()?;
    let reply = provider
        .bindings
        .call(&mut provider.host, name, args, Host::wait)?;
    Ok(Next::Done(from_host(reply)?))
}

fn launch(
    root: fn(&mut Runtime) -> Result<V>,
    read: bool,
    terminal: bool,
    exec: Option<(usize, &str)>,
) -> Result<u8> {
    let argv = std::env::args_os()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "console arguments must be valid UTF-8")
        })
        .collect::<std::result::Result<_, _>>()?;
    let mut vm = Runtime::default();
    let entry = root(&mut vm)?.required("run")?;
    vm.connect(Provider {
        bindings: cli::operations()?,
        host: cli::instance(argv, read, terminal, exec),
    });
    let result = vm.call(entry, vec![])?;
    if vm.host::<Provider>()?.host.outstanding() != 0 {
        return Err("unfinished platform work".into());
    }
    u8::try_from(result.integer()?).map_err(|_| "platform exit code outside 0..255".into())
}

fn main() -> ExitCode {
    match start() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
