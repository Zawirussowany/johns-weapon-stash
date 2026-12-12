//! Claude, online, with the player's own API key. One Messages API request per question, written by
//! hand over HTTPS because there's no official Anthropic SDK for Rust. Like the SDKs, it tries again
//! after errors that can pass (rate limits, overloads, server errors, lost connections).

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// The model that answers.
pub const MODEL: &str = "claude-opus-5-5";
pub const MODEL_NAME: &str = "Claude Opus 5.5";
const API: &str = "https://api.anthropic.com/v1";
const API_VERSION: &str = "2026-10-21";
/// With `fallbacks: "default"`: if a safety classifier declines the request, the API runs it again
/// on the model Anthropic recommends for that case, in the same call.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// tries after the first, for errors that can pass
const RETRIES: u32 = 2;

/// The name to show for the model that answered (a fallback model shows its id).
pub fn display_name(model: &str) -> String {
    if model == MODEL { MODEL_NAME.to_owned() } else { model.to_owned() }
}

/// Something that could be an API key: it goes into a header, so printable ASCII without spaces.
pub fn check_shape(key: &str) -> Result<()> {
    if key.len() < 20 || key.len() > 512 || !key.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        bail!("That doesn't look like an Anthropic API key. Copy the whole key: it starts with sk-ant-.");
    }
    Ok(())
}

/// Ask once. The answer follows `schema`; returns it and the model that wrote it.
pub fn ask(key: &str, system: &str, question: &str, schema: &Value) -> Result<(Value, String)> {
    // a short reading task: low effort keeps the thinking, and the cost, small
    ask_content(
        key,
        system,
        json!(question),
        schema,
        "low",
        "Claude declined to read this mod, so there are no suggestions this time. Name the gun yourself.",
    )
}

/// Ask once with `content`: the question's text, or content blocks (text and pictures). `declined`
/// is what the player is told if Claude declines.
pub fn ask_content(key: &str, system: &str, content: Value, schema: &Value, effort: &str, declined: &str) -> Result<(Value, String)> {
    let body = json!({
        "model": MODEL,
        "max_tokens": 16000,
        "system": system,
        "messages": [{ "role": "user", "content": content }],
        "output_config": { "effort": effort, "format": { "type": "json_schema", "schema": schema } },
        "fallbacks": "default",
    });
    let (status, text) = call(key, "messages", Some(&body))?;
    if status != 200 {
        return Err(api_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| anyhow!("Anthropic's API sent an answer the app couldn't read. Try again."))?;
    match v["stop_reason"].as_str() {
        Some("refusal") => bail!("{declined}"),
        Some("max_tokens") => bail!("Claude's answer was cut short. Try again."),
        _ => {}
    }
    // the answer is in the text blocks; thinking and fallback blocks carry none of it
    let out: String = v["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    let answer = serde_json::from_str(out.trim()).map_err(|_| anyhow!("Claude's answer wasn't in the expected form. Try again."))?;
    Ok((answer, v["model"].as_str().unwrap_or(MODEL).to_owned()))
}

/// Check the key without spending anything: look up the model it would use.
pub fn check_key(key: &str) -> Result<String> {
    let (status, text) = call(key, &format!("models/{MODEL}"), None)?;
    if status != 200 {
        return Err(api_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let name = v["display_name"].as_str().unwrap_or(MODEL_NAME);
    Ok(format!("The key works, and {name} is available to it."))
}

/// One request, tried again after errors that can pass. Returns the status and the body.
fn call(key: &str, path: &str, body: Option<&Value>) -> Result<(u16, String)> {
    check_shape(key)?;
    let agent = super::agent(Duration::from_secs(if body.is_some() { 300 } else { 30 }));
    let url = format!("{API}/{path}");
    let mut attempt = 0;
    loop {
        let sent = match body {
            Some(b) => agent
                .post(&url)
                .header("x-api-key", key)
                .header("anthropic-version", API_VERSION)
                .header("anthropic-beta", FALLBACK_BETA)
                .send_json(b),
            None => agent.get(&url).header("x-api-key", key).header("anthropic-version", API_VERSION).call(),
        };
        let mut r = match sent {
            Ok(r) => r,
            // a lost connection can pass; a request that ran out of time would only run out again
            Err(e) if attempt < RETRIES && !matches!(e, ureq::Error::Timeout(_)) => {
                attempt += 1;
                std::thread::sleep(backoff(attempt, None));
                continue;
            }
            Err(e) => bail!("Couldn't reach Anthropic's API ({e}). Check your internet connection."),
        };
        let status = r.status().as_u16();
        let header = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let should = header("x-should-retry");
        let after = header("retry-after-ms")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map(|ms| ms / 1000.0)
            .or_else(|| header("retry-after").and_then(|v| v.trim().parse::<f64>().ok()));
        let text = r.body_mut().read_to_string().unwrap_or_default();
        let can_pass = match should.as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => matches!(status, 408 | 409 | 429) || status >= 500,
        };
        if status >= 400 && can_pass && attempt < RETRIES {
            attempt += 1;
            std::thread::sleep(backoff(attempt, after));
            continue;
        }
        return Ok((status, text));
    }
}

/// How long to wait before trying again: what the server asks for, if it's reasonable, or half a
/// second doubling each time.
fn backoff(attempt: u32, server: Option<f64>) -> Duration {
    match server {
        Some(s) if s > 0.0 && s <= 60.0 => Duration::from_secs_f64(s),
        _ => Duration::from_millis((500u64 << (attempt - 1).min(4)).min(8000)),
    }
}

/// An error the API returned, said for the player. Decided by the status, the error type and the
/// error code, never by the message (which is only shown).
fn api_error(status: u16, text: &str) -> anyhow::Error {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let kind = v["error"]["type"].as_str().unwrap_or("");
    let code = v["error"]["details"]["error_code"].as_str().unwrap_or("");
    let message = v["error"]["message"].as_str().unwrap_or("").trim();
    let said = match (status, kind) {
        (401, _) | (_, "authentication_error") => {
            "Anthropic didn't accept your API key. Check it in Settings (keys are made at platform.claude.com/settings/keys).".to_owned()
        }
        (402, _) | (_, "billing_error") => {
            "Your Anthropic account has a billing problem, so it can't run requests. Check Billing in the Claude Console.".to_owned()
        }
        (403, _) | (_, "permission_error") => format!("Your API key isn't allowed to do this: {message}"),
        (404, _) | (_, "not_found_error") => format!("Your Anthropic account can't use {MODEL_NAME} ({MODEL})."),
        (413, _) | (_, "request_too_large") => "This mod's readme is too large to send.".to_owned(),
        (429, _) if code == "enforced_spend_limit_reached" => {
            "Your Anthropic account reached its spend limit, so requests are paused until it resets or you raise it in the Claude Console.".to_owned()
        }
        (429, _) | (_, "rate_limit_error") => "Anthropic is limiting how often your key can ask right now. Wait a minute and try again.".to_owned(),
        (529, _) | (_, "overloaded_error") => "Anthropic's servers are busy right now. Try again in a minute.".to_owned(),
        (s, _) if s >= 500 => "Anthropic's API had a problem. Try again in a minute.".to_owned(),
        _ if message.is_empty() => format!("Anthropic's API refused the request (HTTP {status})."),
        _ => format!("Anthropic's API refused the request: {message}"),
    };
    match v["request_id"].as_str() {
        Some(id) => anyhow!("{said} (request {id})"),
        None => anyhow!("{said}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_said_by_type() {
        let e = |status, body: &str| api_error(status, body).to_string();
        assert!(e(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).starts_with("Anthropic didn't accept"));
        assert!(e(429, r#"{"type":"error","error":{"type":"rate_limit_error","message":"x","details":{"error_code":"enforced_spend_limit_reached"}}}"#).contains("spend limit"));
        assert!(e(529, r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"},"request_id":"req_1"}"#).ends_with("(request req_1)"));
        assert!(e(400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"bad field"}}"#).ends_with("bad field"));
        assert!(e(502, "<html>").contains("had a problem"));
    }

    #[test]
    fn keys_must_fit_in_a_header() {
        assert!(check_shape("sk-ant-api03-abcdefghijklmnop").is_ok());
        assert!(check_shape("sk-ant-api03 abcdefghijklmnop").is_err());
        assert!(check_shape("short").is_err());
    }
}
