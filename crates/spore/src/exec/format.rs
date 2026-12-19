use crate::util::fail_message;
use std::process::ExitCode;

pub(crate) fn exec_format(_check: bool, _diff: bool, _files: &[String]) -> ExitCode {
    let _ = fail_message(
        "spore format is being rebuilt for the new Spore syntax in the next layer",
        false,
    );
    ExitCode::from(2)
}
