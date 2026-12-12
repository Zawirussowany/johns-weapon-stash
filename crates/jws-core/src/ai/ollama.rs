//! Ollama (ollama.com), which runs models on this PC: nothing leaves it.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

const URL: &str = "http://127.0.0.1:11434";
/// tokens the model reads at once: the question (`super::LOCAL`) and its answer fit
pub const CONTEXT: u32 = 8192;

fn not_running() -> anyhow::Error {
    anyhow!("Ollama isn't running on this PC. Install it from ollama.com, start it, and get a model (for example: ollama pull qwen3:4b).")
}

/// The models in Ollama that can write text.
pub fn models() -> Result<Vec<String>> {
    let mut r = super::agent(Duration::from_secs(5)).get(format!("{URL}/api/tags")).call().map_err(|_| not_running())?;
    if r.status().as_u16() != 200 {
        return Err(not_running());
    }
    let v: Value = r.body_mut().read_json().map_err(|_| not_running())?;
    let mut out: Vec<String> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        // older Ollama doesn't list capabilities; newer marks embedding-only models
        .filter(|m| m["capabilities"].as_array().is_none_or(|c| c.iter().any(|x| x == "completion")))
        .filter_map(|m| m["name"].as_str().map(str::to_owned))
        .collect();
    out.sort();
    Ok(out)
}

/// Ask once. The answer follows `schema`.
pub fn chat(model: &str, system: &str, question: &str, schema: &Value) -> Result<Value> {
    chat_parts(model, system, question, &[], schema, CONTEXT)
}

/// Whether the model can look at pictures.
pub fn can_see(model: &str) -> Result<bool> {
    let body = json!({ "model": model });
    let mut r = super::agent(Duration::from_secs(15)).post(format!("{URL}/api/show")).send_json(&body).map_err(|_| not_running())?;
    if r.status().as_u16() == 404 {
        bail!("Ollama doesn't have the model {model}. Get it with: ollama pull {model}, or pick another one in Settings.");
    }
    let v: Value = r.body_mut().read_json().unwrap_or_default();
    Ok(v["capabilities"].as_array().is_some_and(|c| c.iter().any(|x| x == "vision")))
}

/// Ask once, with pictures (base64) when there are any; the model reads `context` tokens at once.
pub fn chat_parts(model: &str, system: &str, question: &str, images: &[String], schema: &Value, context: u32) -> Result<Value> {
    let mut user = json!({ "role": "user", "content": question });
    if !images.is_empty() {
        user["images"] = json!(images);
    }
    let body = json!({
        "model": model,
        "stream": false,
        "think": false,
        "format": schema,
        "messages": [{ "role": "system", "content": system }, user],
        "options": { "temperature": 0, "num_ctx": context },
        // let go of the graphics card soon after: the game will want it
        "keep_alive": "1m",
    });
    // the first question loads the model, which can take a while on a slow disk
    let mut r = match super::agent(Duration::from_secs(600)).post(format!("{URL}/api/chat")).send_json(&body) {
        Ok(r) => r,
        Err(ureq::Error::Timeout(_)) => bail!("The local model took too long to answer. Try a smaller model in Settings."),
        Err(_) => return Err(not_running()),
    };
    let status = r.status().as_u16();
    let v: Value = r.body_mut().read_json().unwrap_or_default();
    if status == 404 {
        bail!("Ollama doesn't have the model {model}. Get it with: ollama pull {model}, or pick another one in Settings.");
    }
    if status != 200 {
        bail!("Ollama couldn't answer: {}", v["error"].as_str().unwrap_or("unknown error"));
    }
    let text = v["message"]["content"].as_str().unwrap_or("");
    serde_json::from_str(text.trim()).map_err(|_| anyhow!("The local model's answer wasn't in the expected form. Try again, or pick a bigger model in Settings."))
}
