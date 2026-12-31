use crate::util::{VERSION, fail_message};
use sporec_diagnostics::print_json;
use sporec_driver::self_manage;
use std::process::ExitCode;

pub(crate) fn info(json: bool) -> ExitCode {
    let report = match self_manage::info(VERSION) {
        Ok(report) => report,
        Err(err) => return fail_message(&err, json),
    };
    if json {
        print_json(&report);
    } else {
        println!("version: {}", report.version);
        if let Some(target) = &report.target {
            println!("target: {target}");
        }
        println!("source: {}", report.source.as_str());
        println!("executable: {}", report.executable);
        println!("install_dir: {}", report.install_dir);
        if let Some(receipt) = &report.receipt {
            println!("receipt: {receipt}");
        }
        if !report.binaries.is_empty() {
            println!("binaries: {}", report.binaries.join(", "));
        }
        if let Some(home) = &report.home {
            println!("home: {home}");
        }
        if let Some(cache_dir) = &report.cache_dir {
            println!("cache_dir: {cache_dir}");
        }
        if !report.managed {
            println!("upgrade: {}", report.upgrade_hint);
        }
    }
    ExitCode::SUCCESS
}

pub(crate) fn update(version: Option<&str>, check: bool, json: bool) -> ExitCode {
    let report = match self_manage::update(VERSION, version, check) {
        Ok(report) => report,
        Err(err) => return fail_message(&err, json),
    };
    if json {
        print_json(&report);
    } else {
        match report.status {
            "up_to_date" => println!("Spore {} is already up to date", report.current_version),
            "update_available" => {
                println!(
                    "Spore update available: {} -> {}",
                    report.current_version, report.target_version
                );
                if let Some(hint) = &report.hint {
                    println!("upgrade ({}): {hint}", report.source.as_str());
                }
            }
            "updated" => {
                println!(
                    "Updated Spore {} -> {} in {}",
                    report.current_version,
                    report.target_version,
                    report.install_dir.as_deref().unwrap_or("")
                );
            }
            other => println!("{other}"),
        }
    }
    ExitCode::SUCCESS
}

pub(crate) fn uninstall(purge_cache: bool, json: bool) -> ExitCode {
    let report = match self_manage::uninstall(VERSION, purge_cache) {
        Ok(report) => report,
        Err(err) => return fail_message(&err, json),
    };
    if json {
        print_json(&report);
    } else {
        println!(
            "Uninstalled Spore {} from {} ({})",
            report.version,
            report.install_dir,
            report.removed_binaries.join(", ")
        );
        for cache in &report.purged_caches {
            println!("Removed cache: {cache}");
        }
    }
    ExitCode::SUCCESS
}
