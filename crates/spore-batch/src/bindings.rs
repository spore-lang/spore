//! Keep dependent replies in Spore. These imports expose only closed ABI
//! values and can only read the single reply selected by the driver.
use crate::{Host, Outcome, Request, Selection, capture::Output, worker::Job};
use sporec_driver::platform::{Abi, Bindings, DataValue as Value, Signature};
use std::task::Poll;

impl Host {
    fn reply(&self) -> Result<&Outcome, String> {
        self.selected
            .as_ref()
            .ok_or_else(|| "no selected reply".into())
    }

    fn output(&mut self, args: &[Value]) -> Result<&mut Output, String> {
        let [Value::Bool(stderr)] = args else {
            return Err("expected output channel".into());
        };
        let Some(Outcome::Finished(reply)) = &mut self.selected else {
            return Err("expected a finished process".into());
        };
        Ok(if *stderr {
            &mut reply.stderr
        } else {
            &mut reply.stdout
        })
    }
}

pub(crate) fn operations() -> Result<Bindings<Host>, String> {
    let mut host = Bindings::<Host>::new();
    host.export("run", Signature::runtime([], Abi::Int))?;
    host.operation(
        "next_command",
        Signature::runtime([], Abi::Strings),
        |host, _, _| {
            Ok(Poll::Ready(Value::Strings(
                host.commands.pop_front().unwrap_or_default(),
            )))
        },
    )?;
    host.operation(
        "report",
        Signature::runtime([Abi::Int, Abi::Bytes, Abi::Bytes], Abi::Unit),
        |host, args, _| {
            let mut args = args.into_iter();
            let (Some(Value::Int(status)), Some(Value::Bytes(out)), Some(Value::Bytes(err))) =
                (args.next(), args.next(), args.next())
            else {
                return Err("expected status and two output streams".into());
            };
            let report = host.report.as_mut().ok_or("no batch report sink")?;
            report(status.try_into().map_err(|_| "invalid status")?, out, err)?;
            Ok(Poll::Ready(Value::Unit))
        },
    )?;
    host.operation(
        "sum_squares",
        Signature::runtime([Abi::Bytes], Abi::Int),
        |host, mut args, _| {
            let Some(Value::Bytes(input)) = args.pop() else {
                return Err("expected bytes".into());
            };
            let key = host.submit(host.compute.then_some(Job::SumSquares(input)))?;
            Ok(Poll::Ready(Value::Int(key.into())))
        },
    )?;
    jobs(&mut host)?;
    Ok(host)
}

pub(super) fn jobs(host: &mut Bindings<Host>) -> Result<(), String> {
    host.operation(
        "capture",
        Signature::runtime([Abi::Str, Abi::Strings, Abi::Bytes], Abi::Int),
        |host, args, _| {
            let mut inputs = args.into_iter();
            let (Some(Value::Str(tool)), Some(Value::Strings(args)), Some(Value::Bytes(input))) =
                (inputs.next(), inputs.next(), inputs.next())
            else {
                return Err("expected tool, argument vector and bytes".into());
            };
            let key = host.capture(Request { tool, args, input })?;
            Ok(Poll::Ready(Value::Int(key.into())))
        },
    )?;
    host.operation(
        "wait_any",
        Signature::runtime([], Abi::Int),
        |host, _, wake| host.begin(wake, Selection::Any),
    )?;
    host.operation(
        "cancel",
        Signature::runtime([Abi::Int], Abi::Bool),
        |host, args, wake| {
            let [Value::Int(key)] = args.as_slice() else {
                return Err("expected job key".into());
            };
            host.begin(
                wake,
                Selection::Cancel(key.try_into().map_err(|_| "invalid job key")?),
            )
        },
    )?;
    host.operation("denied", Signature::runtime([], Abi::Bool), |host, _, _| {
        Ok(Poll::Ready(Value::Bool(matches!(
            host.reply()?,
            Outcome::Denied
        ))))
    })?;
    host.operation(
        "available",
        Signature::runtime([], Abi::Bool),
        |host, _, _| {
            Ok(Poll::Ready(Value::Bool(!matches!(
                host.reply()?,
                Outcome::Unavailable
            ))))
        },
    )?;
    host.operation(
        "started",
        Signature::runtime([], Abi::Bool),
        |host, _, _| {
            Ok(Poll::Ready(Value::Bool(matches!(
                host.reply()?,
                Outcome::Finished(_)
            ))))
        },
    )?;
    host.operation("result", Signature::runtime([], Abi::Int), |host, _, _| {
        Ok(Poll::Ready(Value::Int(match host.reply()? {
            Outcome::Finished(value) => value.code()?.into(),
            Outcome::Sum(sum) => (*sum).into(),
            _ => return Err("no result for this job".into()),
        })))
    })?;
    host.operation(
        "written",
        Signature::runtime([], Abi::Bool),
        |host, _, _| {
            let Outcome::Finished(value) = host.reply()? else {
                return Err("no stdin for this job".into());
            };
            Ok(Poll::Ready(Value::Bool(value.written)))
        },
    )?;
    host.operation(
        "bytes",
        Signature::runtime([Abi::Bool], Abi::Bytes),
        |host, args, _| {
            Ok(Poll::Ready(Value::Bytes(std::mem::take(
                &mut host.output(&args)?.bytes,
            ))))
        },
    )?;
    host.operation(
        "eof",
        Signature::runtime([Abi::Bool], Abi::Bool),
        |host, args, _| Ok(Poll::Ready(Value::Bool(host.output(&args)?.eof))),
    )?;
    host.operation(
        "truncated",
        Signature::runtime([Abi::Bool], Abi::Bool),
        |host, args, _| Ok(Poll::Ready(Value::Bool(host.output(&args)?.truncated))),
    )?;
    host.operation("finish", Signature::runtime([], Abi::Unit), |host, _, _| {
        host.selected.take().ok_or("no reply to finish")?;
        Ok(Poll::Ready(Value::Unit))
    })?;
    Ok(())
}
