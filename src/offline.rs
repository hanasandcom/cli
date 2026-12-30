use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read},
    sync::OnceLock,
    time::Duration,
};
static ACTIVE: OnceLock<Model> = OnceLock::new();
pub fn active() -> bool {
    ACTIVE.get().is_some()
}
pub fn args() -> Option<Vec<String>> {
    ACTIVE
        .get()
        .map(|m| vec!["--offline".into(), m.provider.clone(), m.name.clone()])
}
pub fn configure() -> Result<Option<String>> {
    let mut args = std::env::args().skip(1);
    if !matches!(args.next().as_deref(), Some("offline" | "--offline")) {
        return Ok(None);
    }
    let model = Model::parse(
        args.next().unwrap_or_default(),
        args.next().unwrap_or_default(),
        std::env::var("HANASAND_LOCAL_PORT").ok(),
    )?;
    ACTIVE
        .set(model)
        .map_err(|_| anyhow::anyhow!("Model already set"))?;
    Ok(Some(args.collect::<Vec<_>>().join(" ")))
}
pub fn label() -> String {
    ACTIVE.get().map_or_else(String::new, |m| {
        format!("Offline · {} · {}", m.provider, m.name)
    })
}
pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(600))
        .build()?)
}
struct Model {
    provider: String,
    name: String,
    port: u16,
}
impl Model {
    fn parse(provider: String, name: String, port: Option<String>) -> Result<Self> {
        ensure!(
            matches!(provider.as_str(), "ollama" | "llama.cpp" | "llama")
                && !name.is_empty()
                && name.len() <= 256
                && !name.chars().any(char::is_control),
            "hanasand offline ollama|llama.cpp MODEL [prompt]"
        );
        let port = match port {
            Some(p) => p.parse::<u16>().context("Invalid HANASAND_LOCAL_PORT")?,
            None if provider == "ollama" => 11434,
            None => 8080,
        };
        ensure!(port != 0, "Invalid HANASAND_LOCAL_PORT");
        Ok(Self {
            provider,
            name,
            port,
        })
    }
    fn infer(&self, c: &Client, messages: Value, stream: &crate::guest::Stream) -> Result<String> {
        let base = format!("http://127.0.0.1:{}", self.port);
        if self.provider == "ollama" {
            let show = c
                .post(format!("{base}/api/show"))
                .json(&json!({"model":self.name}))
                .send()
                .context("Start Ollama locally")?;
            ensure!(
                show.status().is_success(),
                "Local model not found · {}",
                self.name
            );
            let info: Value = serde_json::from_reader(show.take(8 * 1048576))?;
            ensure!(
                info.is_object()
                    && ["remote_model", "remote_host"]
                        .iter()
                        .all(|k| info[k].as_str().unwrap_or_default().is_empty())
                    && !self.name.to_lowercase().ends_with(":cloud"),
                "Choose a local Ollama model"
            );
        }
        let mut body =
            json!({"model":self.name,"messages":messages,"stream":true,"temperature":0.2});
        if self.provider != "ollama" {
            body["cache_prompt"] = json!(true);
            let budget =
                crate::usage::reasoning_budget(&messages, crate::usage::estimate(&messages));
            body["reasoning_budget_tokens"] = json!(budget);
            body["chat_template_kwargs"] = json!({"enable_thinking":budget>0});
        }
        if let Some(s) = messages
            .as_array()
            .and_then(|items| items.last())
            .and_then(|m| m["content"].as_str())
        {
            let limit = crate::intent::budget(s);
            if limit < 4200 {
                body["max_tokens"] = json!(limit);
            }
        }
        let response = c
            .post(format!("{base}/v1/chat/completions"))
            .json(&body)
            .send()
            .with_context(|| format!("Start {} on port {}", self.provider, self.port))?;
        ensure!(
            response.status().is_success(),
            "Local model returned {}",
            response.status()
        );
        stream.meta(&self.name, "");
        decode(response, |chunk| stream.send(chunk))
    }
}
fn decode(input: impl Read, mut emit: impl FnMut(String) -> Result<()>) -> Result<String> {
    let mut reply = String::new();
    let mut visible = None;
    let mut done = false;
    let mut reader = BufReader::new(input.take(16 * 1048576));
    let mut line = String::with_capacity(512);
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            break;
        }
        let obj: Value = serde_json::from_str(data)?;
        ensure!(obj["error"].is_null(), "Local inference failed");
        let c = &obj["choices"][0];
        if let Some(delta) = c["delta"]["content"].as_str() {
            ensure!(
                !done || delta.is_empty(),
                "Unexpected data after completion"
            );
            reply.push_str(delta);
            ensure!(reply.len() <= 1048576, "Local response too large");
            if visible.is_none() && !reply.trim().is_empty() {
                visible = Some(!reply.trim_start().starts_with(['{', '\x60']));
                if visible == Some(true) {
                    emit(reply.clone())?
                }
            } else if visible == Some(true) {
                emit(delta.into())?
            }
            if visible != Some(true) {
                emit(String::new())?
            }
        }
        match c["finish_reason"].as_str() {
            Some("stop") => done = true,
            Some(reason) if !reason.is_empty() => {
                bail!("Local response incomplete · {}", crate::printable(reason))
            }
            _ => {}
        }
    }
    ensure!(
        done && !reply.trim().is_empty(),
        "Local response interrupted"
    );
    Ok(reply)
}
pub fn request(c: Client, messages: Value) -> Result<Option<String>> {
    let m = ACTIVE.get().context("No offline model")?;
    let (reply, _) = crate::guest::wait(move |stream| m.infer(&c, messages, &stream))?;
    Ok(Some(reply))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streams() -> Result<()> {
        let mut output = Vec::new();
        let data="data: {\"choices\":[{\"delta\":{\"content\":\"abc\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"def\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n";
        assert_eq!(
            decode(data.as_bytes(), |s| {
                output.push(s);
                Ok(())
            })?,
            "abcdef"
        );
        assert_eq!(output, ["abc", "def"]);
        Ok(())
    }
    #[test]
    fn incomplete_tool() {
        let raw = b"data: {\"choices\":[{\"delta\":{\"content\":\"{}\"}}]}\n";
        assert!(decode(&raw[..], |s| {
            assert!(s.is_empty());
            Ok(())
        })
        .is_err())
    }
    #[test]
    fn local_only() {
        assert!(Model::parse(
            "ollama".into(),
            "x".into(),
            Some("https://example.com".into())
        )
        .is_err())
    }
}
