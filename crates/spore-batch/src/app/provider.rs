#[cfg(unix)]
use spore_batch::{Host, cli};
use spore_rt::{
    Result, Runtime, Value,
    aot::{Entry, Program},
    task::TaskValue,
};
use sporec_driver::platform::{
    Abi, Bindings, DataValue as Data, Handle,
    console::{self, Console},
};

#[cfg(unix)]
use sporec_driver::platform::worker::Worker;

enum Provider {
    #[cfg(unix)]
    Worker(Bindings<Worker>, Worker),
    Console(Bindings<Console>, Console),
    #[cfg(unix)]
    Basic(Bindings<Host>, Box<Host>),
}

fn to_host(value: &Value, ty: &Abi) -> Result<Data> {
    Ok(match ty {
        Abi::Str => Data::Str(value.as_str()?.to_owned()),
        Abi::Int => Data::Int(value.integer()?.clone()),
        Abi::Bool => Data::Bool(value.as_bool()?),
        Abi::Bytes => Data::Bytes(value.raw_bytes()?),
        Abi::Strings => Data::Strings(
            value
                .items()?
                .iter()
                .map(|s| s.as_str().map(str::to_owned))
                .collect::<Result<_>>()?,
        ),
        Abi::Handle => Data::Handle(value.as_handle::<Handle>()?.clone()),
        Abi::Float => {
            let spore_rt::float::FloatBits::F64(bits) = value.float_bits()? else {
                return Err("expected F64".into());
            };
            Data::Float(bits)
        }
        Abi::Option(inner) => match value.tag() {
            Some("builtin.Option.Some") => {
                Data::Some(Box::new(to_host(&value.required("value")?, inner)?))
            }
            Some("builtin.Option.None") => Data::None(*inner.clone()),
            _ => return Err(format!("expected Option value for {ty:?}")),
        },
        Abi::HandleResult(inner) => match value.tag() {
            Some("builtin.HandleResult.Ok") => {
                Data::HandleOk(Box::new(to_host(&value.required("value")?, inner)?))
            }
            Some("builtin.HandleResult.StaleHandle") => Data::StaleHandle(*inner.clone()),
            _ => return Err(format!("expected HandleResult value for {ty:?}")),
        },
        _ => return Err(format!("unsupported CLI parameter: {ty:?}")),
    })
}

fn from_host(value: Data) -> Result<Value> {
    Ok(match value {
        Data::Unit => Value::unit(),
        Data::Bool(b) => Value::boolean(b),
        Data::Int(n) => Value::int(n),
        Data::Float(bits) => Value::float_val(spore_rt::float::FloatBits::F64(bits)),
        Data::Str(s) => Value::text(s),
        Data::Strings(items) => Value::list(
            "List[Str].Empty",
            "List[Str].Item",
            items.into_iter().map(Value::text),
        ),
        Data::Bytes(bytes) => Value::bytes(bytes),
        Data::Handle(h) => Value::handle(h),
        Data::Some(v) => Value::record(
            "builtin.Option.Some",
            "Option.Some",
            vec![("value", from_host(*v)?)],
        ),
        Data::None(_) => Value::record("builtin.Option.None", "Option.None", vec![]),
        Data::HandleOk(v) => Value::record(
            "builtin.HandleResult.Ok",
            "HandleResult.Ok",
            vec![("value", from_host(*v)?)],
        ),
        Data::StaleHandle(_) => Value::record(
            "builtin.HandleResult.StaleHandle",
            "HandleResult.StaleHandle",
            vec![],
        ),
    })
}

pub(super) fn request(vm: &mut Runtime, name: &str, args: Vec<Value>) -> Result<Value> {
    let provider = vm.host::<Provider>()?;
    let signature = match provider {
        #[cfg(unix)]
        Provider::Worker(bindings, _) => bindings.signature(name),
        Provider::Console(bindings, _) => bindings.signature(name),
        #[cfg(unix)]
        Provider::Basic(bindings, _) => bindings.signature(name),
    }
    .ok_or("unbound CLI operation")?;
    if args.len() != signature.inputs.len() {
        return Err(format!("wrong arguments for '{name}'"));
    }
    let inputs = args
        .iter()
        .zip(&signature.inputs)
        .map(|(v, ty)| to_host(v, ty))
        .collect::<Result<_>>()?;
    let reply = match provider {
        #[cfg(unix)]
        Provider::Worker(bindings, host) => bindings.call(host, name, inputs, |_, _| {
            Err("unexpected pending worker operation".into())
        }),
        Provider::Console(bindings, host) => bindings.call(host, name, inputs, |_, _| {
            Err("unexpected pending console operation".into())
        }),
        #[cfg(unix)]
        Provider::Basic(bindings, host) => bindings.call(host, name, inputs, Host::wait),
    }?;
    from_host(reply)
}

pub(super) fn launch(program: Program, vm: &mut Runtime) -> Result<u8> {
    let args = std::env::args_os()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "console arguments must be valid UTF-8")
        })
        .collect::<std::result::Result<_, _>>()?;
    vm.connect(match &program.data.entry {
        #[cfg(unix)]
        Entry::Worker(bytes) => {
            let (table, worker) = Worker::start(bytes)?;
            Provider::Worker(table, worker)
        }
        Entry::Stdout => Provider::Console(console::stdout()?, Console { args }),
        Entry::Console => Provider::Console(console::bindings()?, Console { args }),
        #[cfg(unix)]
        Entry::Basic {
            read,
            output_file,
            terminal,
            exec,
        } => Provider::Basic(
            cli::operations()?,
            Box::new(cli::launch(
                args,
                *read,
                *terminal,
                exec.as_ref().map(|(n, sep)| (*n, sep.as_str())),
                *output_file,
            )?),
        ),
        _ => return Err("unavailable CLI provider".into()),
    });
    let result = program.start(vm)?;
    #[cfg(unix)]
    if let Provider::Worker(_, worker) = vm.host::<Provider>()? {
        worker.close()?;
    }
    let code = u8::try_from(result.integer()?).map_err(|_| "platform exit code outside 0..255")?;
    #[cfg(unix)]
    if let Provider::Basic(_, host) = vm.host::<Provider>()? {
        cli::finish(host, code == 0)?;
    }
    Ok(code)
}
