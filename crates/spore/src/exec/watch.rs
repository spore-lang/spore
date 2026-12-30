use crate::{
    exec::check::check_input,
    target::resolve_sp_targets,
    util::{fail_message, timestamp},
};
use notify::RecursiveMode;
use notify_debouncer_mini::new_debouncer;
use owo_colors::OwoColorize;
use std::process::ExitCode;
use std::sync::mpsc::channel;
use std::time::Duration;

pub(crate) fn exec_watch(files: &[String], json: bool, deny_warnings: bool) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let targets = match resolve_sp_targets(files, &cwd) {
        Ok(targets) => targets,
        Err(message) => return fail_message(&message, json),
    };
    let mut session = sporec_driver::CheckSession::default();
    let mut check = || {
        sporec_driver::cli::check_target_with(
            check_input(files, false, None),
            false,
            json,
            deny_warnings,
            Some(&mut session),
        )
    };
    let _ = check();
    let (tx, rx) = channel();
    let mut debouncer = match new_debouncer(Duration::from_millis(150), tx) {
        Ok(d) => d,
        Err(e) => return fail_message(&format!("failed to initialize watcher: {e}"), json),
    };
    for path in &targets {
        let watch_path = path.parent().unwrap_or(path.as_path());
        if let Err(e) = debouncer
            .watcher()
            .watch(watch_path, RecursiveMode::NonRecursive)
        {
            return fail_message(
                &format!("failed to watch `{}`: {e}", watch_path.display()),
                json,
            );
        }
    }
    if !json {
        println!(
            "{} watching {} file(s)...",
            format!("[{}]", timestamp()).dimmed(),
            targets.len()
        );
    }
    while let Ok(Ok(events)) = rx.recv() {
        if events
            .iter()
            .any(|event| event.path.extension().is_some_and(|ext| ext == "sp"))
        {
            let _ = check();
        }
    }
    ExitCode::SUCCESS
}
