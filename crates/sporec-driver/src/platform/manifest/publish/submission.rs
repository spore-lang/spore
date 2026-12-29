use serde::Deserialize;
use std::{
    io::{self, Write},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

const ENDPOINT: &str = "https://registry.spore-lang.dev/v1/publish";

pub(super) enum Receipt {
    Accepted,
    Indexed,
    Unpublished,
    Rejected(String),
    Unknown(String),
}

fn input(cmd: &mut Command, data: &[u8]) -> io::Result<Output> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(data);
    let output = child.wait_with_output()?;
    written?;
    Ok(output)
}

// The tag is public. Only a publisher may authorize submitting it for indexing.
pub(super) fn sign(registry: &str, tag: &str, oid: &str, signer: &str) -> Result<Vec<u8>, String> {
    let intent = format!("spore-submit-v1\nregistry {registry}\ntag {tag}\nobject {oid}\n");
    let result = input(
        Command::new("gpg").args(["--armor", "--detach-sign", "--local-user", signer]),
        intent.as_bytes(),
    )
    .map_err(|e| format!("cannot sign submission with gpg: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "cannot sign submission: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(result.stdout)
}

fn request(
    tag: &str,
    oid: &str,
    signature: Option<&[u8]>,
    timeout: u64,
) -> Result<Receipt, String> {
    let mut curl = Command::new("curl");
    curl.args([
        "-q",
        "--silent",
        "--proto",
        "=https",
        "--connect-timeout",
        "5",
        "--max-time",
        &timeout.to_string(),
        "--max-filesize",
        "4096",
        "--write-out",
        "\n%{http_code}",
        &format!("{ENDPOINT}/{tag}/{oid}"),
    ]);
    let result = if let Some(proof) = signature {
        input(
            curl.args([
                "--header",
                "Content-Type: application/pgp-signature",
                "--data-binary",
                "@-",
            ]),
            proof,
        )
    } else {
        curl.output()
    };
    let result = match result {
        Ok(output) => output,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            ) =>
        {
            return Err(format!("cannot run curl: {e}"));
        }
        Err(e) => return Ok(Receipt::Unknown(e.to_string())),
    };
    match result.status.code() {
        Some(0) => response(&result.stdout, oid, signature.is_some()),
        Some(code @ (5..=7 | 35 | 60)) => Err(format!("cannot connect to registry (curl {code})")),
        _ => Ok(Receipt::Unknown(format!(
            "registry connection interrupted ({})",
            result.status
        ))),
    }
}

fn response(bytes: &[u8], expected: &str, post: bool) -> Result<Receipt, String> {
    #[derive(Deserialize)]
    struct Reply {
        oid: String,
        status: String,
        message: Option<String>,
    }
    let invalid = || Ok(Receipt::Unknown("invalid registry receipt".into()));
    let Some((body, code)) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.rsplit_once('\n'))
    else {
        return invalid();
    };
    let Ok(reply) = serde_json::from_str::<Reply>(body) else {
        return Ok(Receipt::Unknown(format!(
            "invalid registry response (HTTP {code})"
        )));
    };
    if reply.oid != expected {
        return invalid();
    }
    Ok(match (code, reply.status.as_str()) {
        ("202", "accepted") => Receipt::Accepted,
        ("200", "indexed") => Receipt::Indexed,
        ("404", "unpublished") if !post => Receipt::Unpublished,
        ("422", "rejected") => {
            Receipt::Rejected(reply.message.unwrap_or_default().escape_debug().to_string())
        }
        ("503", "unavailable") if post => {
            return Err("registry could not accept the request".into());
        }
        ("503", "unavailable") => return Err("registry status unavailable; try again later".into()),
        ("503", "failed") => Receipt::Unknown("registry retries exhausted".into()),
        _ => return invalid(),
    })
}

pub(super) fn status(tag: &str, oid: &str) -> Result<Receipt, String> {
    request(tag, oid, None, 15)
}

pub(super) fn submit(tag: &str, oid: &str, signature: &[u8]) -> Result<Receipt, String> {
    let mut receipt = request(tag, oid, Some(signature), 15)
        .map_err(|e| format!("tag pushed but submission failed: {e}; retry `spore publish`"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while matches!(receipt, Receipt::Accepted) {
        thread::sleep(
            Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now())),
        );
        let remaining = deadline.saturating_duration_since(Instant::now()).as_secs();
        if remaining == 0 {
            break;
        }
        receipt = match request(tag, oid, None, remaining.min(15)) {
            Ok(Receipt::Unpublished) => {
                Receipt::Unknown("submission accepted but receipt missing".into())
            }
            Ok(Receipt::Unknown(e)) | Err(e) => {
                Receipt::Unknown(format!("submission accepted; {e}"))
            }
            Ok(next) => next,
        };
    }
    Ok(receipt)
}
