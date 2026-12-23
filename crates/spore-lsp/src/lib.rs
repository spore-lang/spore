//! Language Server Protocol implementation built directly on the Spore
//! parser, type checker, diagnostics, stdlib, and formatter.

pub mod server;

use std::ffi::OsString;
use std::io;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
Spore Language Server Protocol (LSP) server

Usage: spore-lsp [OPTIONS]

Options:
      --stdio    Communicate over stdin/stdout (default)
  -h, --help     Print help
  -V, --version  Print version";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliAction {
    RunStdio,
    Help,
    Version,
}

fn parse_args<I>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = OsString>,
{
    let mut action = CliAction::RunStdio;
    for raw in args {
        let Some(arg) = raw.to_str() else {
            return Err(format!("invalid UTF-8 argument: {}", raw.to_string_lossy()));
        };
        match arg {
            "-h" | "--help" => {
                action = CliAction::Help;
            }
            "-V" | "--version" => {
                if action != CliAction::Help {
                    action = CliAction::Version;
                }
            }
            "--stdio" => {}
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("unexpected option: {arg}"));
            }
            _ => {
                return Err(format!("unexpected argument: {arg}"));
            }
        }
    }
    Ok(action)
}

pub fn lsp_main() -> ExitCode {
    match parse_args(std::env::args_os().skip(1)) {
        Ok(CliAction::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(CliAction::Version) => {
            println!("spore-lsp {VERSION}");
            ExitCode::SUCCESS
        }
        Ok(CliAction::RunStdio) => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            let mut reader = io::BufReader::new(stdin.lock());
            let mut writer = io::BufWriter::new(stdout.lock());
            match server::run_stdio(&mut reader, &mut writer) {
                Ok(code) => code,
                Err(err) => {
                    eprintln!("spore-lsp error: {err}");
                    ExitCode::from(1)
                }
            }
        }
        Err(err) => {
            eprintln!("spore-lsp: {err}\nTry 'spore-lsp --help' for more information.");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<CliAction, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn parses_supported_flags_and_rejects_unknown_args() {
        assert_eq!(parse(&[]), Ok(CliAction::RunStdio));
        assert_eq!(parse(&["--stdio"]), Ok(CliAction::RunStdio));
        assert_eq!(parse(&["-h"]), Ok(CliAction::Help));
        assert_eq!(parse(&["--help"]), Ok(CliAction::Help));
        assert_eq!(parse(&["--stdio", "--help"]), Ok(CliAction::Help));
        assert_eq!(parse(&["-V"]), Ok(CliAction::Version));
        assert_eq!(parse(&["--version"]), Ok(CliAction::Version));
        assert_eq!(parse(&["--help", "--version"]), Ok(CliAction::Help));
        assert_eq!(parse(&["--version", "--help"]), Ok(CliAction::Help));

        assert_eq!(
            parse(&["--bogus"]),
            Err("unexpected option: --bogus".to_owned())
        );
        assert_eq!(
            parse(&["--stdio", "--bogus"]),
            Err("unexpected option: --bogus".to_owned())
        );
        assert_eq!(
            parse(&["foo.sp"]),
            Err("unexpected argument: foo.sp".to_owned())
        );
        assert_eq!(parse(&["-"]), Err("unexpected argument: -".to_owned()));
    }
}
