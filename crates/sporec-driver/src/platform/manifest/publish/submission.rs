use serde::Deserialize;
use std::{
    env, io,
    process::Command,
    thread,
    time::{Duration, Instant},
};

const ENDPOINT: &str = "https://registry.spore-lang.dev/v0.1/publish";

pub(super) enum Receipt {
    Accepted,
    Indexed,
    Unpublished,
    Rejected(String),
    Unknown(String),
}

fn acquire_oidc_token(workflow: &str, tag: &str) -> Result<String, String> {
    let (Ok(url), Ok(token)) = (
        env::var("ACTIONS_ID_TOKEN_REQUEST_URL"),
        env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
    ) else {
        return Err(format!(
            "GitHub Actions OIDC credentials are unavailable here; push tag '{tag}' to run workflow '{workflow}' with `id-token: write`"
        ));
    };
    let separator = if url.contains('?') { '&' } else { '?' };
    let request_url = format!("{url}{separator}audience=https://registry.spore-lang.dev");
    let output = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "10",
            "--max-filesize",
            "65536",
            "--header",
            &format!("Authorization: Bearer {token}"),
            &request_url,
        ])
        .output()
        .map_err(|e| format!("cannot run curl for OIDC token: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "failed to request GitHub Actions OIDC token ({})",
            output.status
        ));
    }
    #[derive(Deserialize)]
    struct TokenReply {
        value: String,
    }
    let reply: TokenReply = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("invalid GitHub Actions OIDC token response: {e}"))?;
    if reply.value.trim().is_empty() {
        return Err("empty GitHub Actions OIDC token".into());
    }
    Ok(reply.value)
}

fn request(
    subject: &str,
    version: &str,
    rev: &str,
    bearer_token: Option<&str>,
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
    ]);
    if let Some(jwt) = bearer_token {
        curl.args([
            "--request",
            "POST",
            "--header",
            &format!("Authorization: Bearer {jwt}"),
        ]);
    }
    curl.arg(format!("{ENDPOINT}/{subject}/v{version}/{rev}"));
    let result = match curl.output() {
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
        Some(0) => response(&result.stdout, rev, bearer_token.is_some()),
        Some(code @ (5..=7 | 35 | 60)) => Err(format!("cannot connect to registry (curl {code})")),
        _ => Ok(Receipt::Unknown(format!(
            "registry connection interrupted ({})",
            result.status
        ))),
    }
}

fn response(bytes: &[u8], expected_rev: &str, post: bool) -> Result<Receipt, String> {
    #[derive(Deserialize)]
    struct Reply {
        rev: String,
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
    if reply.rev != expected_rev {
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

pub(super) fn status(subject: &str, version: &str, rev: &str) -> Result<Receipt, String> {
    request(subject, version, rev, None, 15)
}

pub(super) fn submit(
    subject: &str,
    version: &str,
    rev: &str,
    workflow: &str,
    tag: &str,
) -> Result<Receipt, String> {
    let jwt = acquire_oidc_token(workflow, tag)?;
    let mut receipt = request(subject, version, rev, Some(&jwt), 15).map_err(|e| {
        format!("submission failed: {e}; retry `spore publish` or check `spore publish --status`")
    })?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while matches!(receipt, Receipt::Accepted) {
        thread::sleep(
            Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now())),
        );
        let remaining = deadline.saturating_duration_since(Instant::now()).as_secs();
        if remaining == 0 {
            break;
        }
        receipt = match request(subject, version, rev, None, remaining.min(15)) {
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
