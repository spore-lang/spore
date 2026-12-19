//! Run an explicitly authorized batch. The Spore program owns the task tree.
use std::process::ExitCode;

#[cfg(unix)]
mod unix {
    use spore_batch::{Grant, Host, Limits, link};
    use sporec_driver::platform::DataValue;
    use std::{
        cell::RefCell,
        env,
        io::{self, Write},
        path::Path,
    };

    const USAGE: &str =
        "usage: sprout SECONDS /path/to/program [args...] [::: /path/to/program ...]";

    fn commands(args: &[String]) -> Result<Vec<Vec<String>>, String> {
        let Some((seconds, args)) = args.split_first() else {
            return Err(USAGE.into());
        };
        let seconds = seconds
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=86400).contains(n))
            .ok_or(USAGE)?;
        let mut batch = vec![vec!["/bin/sleep".into(), seconds.to_string()]];
        for command in args.split(|s| s == ":::") {
            if !command.first().is_some_and(|s| Path::new(s).is_absolute()) {
                return Err(USAGE.into());
            }
            if batch.len() > 8 {
                return Err("at most eight commands per batch".into());
            }
            batch.push(command.to_vec());
        }
        Ok(batch)
    }

    fn execute(
        batch: Vec<Vec<String>>,
        report: impl FnMut(i32, Vec<u8>, Vec<u8>) -> Result<(), String> + 'static,
    ) -> Result<u8, String> {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let program = link(&examples.join("sprout"), &examples.join("batch/platform"))?;
        let cwd = env::current_dir().map_err(|e| e.to_string())?;
        let limits = Limits {
            workers: batch.len(),
            ..Limits::default()
        };
        // Each grant is consumed once, even if a plan is copied or replayed.
        let allowed = RefCell::new(batch.clone());
        let host = Host::new(limits, move |request| {
            let mut allowed = allowed.borrow_mut();
            let index = allowed.iter().position(|cmd| {
                cmd[0] == request.tool && cmd[1..] == request.args && request.input.is_empty()
            })?;
            allowed.swap_remove(index);
            Some(Grant {
                program: request.tool.clone().into(),
                directory: cwd.clone(),
                environment: Default::default(),
            })
        })
        .with_batch(batch, report)?;
        let mut instance = program.instantiate(host)?;
        let DataValue::Int(status) = instance.run("run", vec![], Host::wait)? else {
            return Err("expected batch exit status".into());
        };
        if instance.state_mut().outstanding() != 0 {
            return Err("batch left outstanding work".into());
        }
        instance.close()?;
        status.try_into().map_err(|_| "invalid exit status".into())
    }

    pub fn run() -> Result<u8, String> {
        let args = env::args_os()
            .skip(1)
            .map(|s| s.into_string().map_err(|_| "expected UTF-8 arguments"))
            .collect::<Result<Vec<_>, _>>()?;
        let batch = commands(&args)?;
        let mut index = 0;
        execute(batch, move |code, out, err| {
            index += 1;
            let label = match code {
                -1 => "denied".to_owned(),
                -2 => "unavailable".to_owned(),
                -3 => "failed to start".to_owned(),
                -4 => "incomplete output".to_owned(),
                _ => format!("status {code}"),
            };
            io::stdout()
                .write_all(&out)
                .and_then(|_| io::stdout().flush())
                .and_then(|_| io::stderr().write_all(&err))
                .and_then(|_| writeln!(io::stderr(), "[sprout {index}] {label}"))
                .map_err(|e| e.to_string())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::rc::Rc;

        #[test]
        fn each_requested_copy_runs_once() {
            let args = ["10", "/bin/echo", "one", ":::", "/bin/echo", "one"].map(String::from);
            let output = Rc::new(RefCell::new(Vec::new()));
            let sink = output.clone();
            let status = execute(commands(&args).unwrap(), move |_, out, _| {
                sink.borrow_mut().extend(out);
                Ok(())
            })
            .unwrap();
            assert_eq!(status, 0);
            assert_eq!(&*output.borrow(), b"one\none\n");
        }

        #[test]
        fn results_are_in_input_order_and_a_failure_does_not_hide_later_output() {
            let args = [
                "30",
                "/bin/sleep",
                "1",
                ":::",
                "/usr/bin/false",
                ":::",
                "/bin/echo",
                "* $HOME",
            ]
            .map(String::from);
            let reports = Rc::new(RefCell::new(vec![]));
            let sink = reports.clone();
            let result = execute(commands(&args).unwrap(), move |code, out, err| {
                sink.borrow_mut().push((code, out, err));
                Ok(())
            })
            .unwrap();
            assert_eq!(result, 1);
            assert_eq!(
                *reports.borrow(),
                [
                    (0, vec![], vec![]),
                    (1, vec![], vec![]),
                    (0, b"* $HOME\n".to_vec(), vec![])
                ]
            );
        }

        #[test]
        fn timer_cancels_the_batch_without_publishing_a_partial_result() {
            let args = ["1", "/bin/echo", "ready", ":::", "/bin/sleep", "30"].map(String::from);
            let code =
                execute(commands(&args).unwrap(), |_, _, _| panic!("partial batch")).unwrap();
            assert_eq!(code, 124);
        }

        #[test]
        fn reject_relative_programs_empty_commands_and_invalid_deadlines() {
            for args in [
                vec!["10", "echo"],
                vec!["10", "/bin/echo", ":::"],
                vec!["0", "/bin/echo"],
                vec!["1"],
            ] {
                assert!(commands(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
            }
        }
    }
}

#[cfg(unix)]
fn main() -> ExitCode {
    match unix::run() {
        Ok(124) => {
            eprintln!("sprout: timed out");
            ExitCode::from(124)
        }
        Ok(2) => {
            eprintln!("sprout: timer failed");
            ExitCode::from(2)
        }
        Ok(status) => ExitCode::from(status),
        Err(e) => {
            eprintln!("sprout: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn main() -> ExitCode {
    eprintln!("sprout requires Unix");
    ExitCode::from(2)
}
