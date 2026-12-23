//! A connection to an MCP server that belongs to someone else's program: the
//! desktop control on a Windows machine, or FAI Browser beside the person's
//! Firefox. The host starts it, carries an agent's calls to it and its
//! answers back. What the tools are called and take is read from the running
//! program, never repeated here.
use crate::{research::tool::Reply, runner::process::ProcessGroup, vault::scrub};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

/// One message: a few full screenshots.
const LINE: u64 = 32 * 1024 * 1024;
/// The most text one answer carries.
const TEXT: usize = 64 * 1024;
/// How long the program gets to clean up once its input closes.
const GOODBYE: Duration = Duration::from_secs(8);

/// An open connection. Dropping it closes the program's input, so it can
/// give back what it holds, and ends it if it does not go by itself.
pub(crate) struct Relay {
    child: Option<(Child, ProcessGroup)>,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Drop for Relay {
    fn drop(&mut self) {
        drop(self.input.take());
        let Some((mut child, group)) = self.child.take() else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = tokio::time::timeout(GOODBYE, child.wait()).await;
                drop(group);
            });
        }
    }
}

/// One JSON message, or None at the end. A login script's text is skipped.
async fn message(input: &mut (impl AsyncRead + Unpin + AsyncBufReadExt)) -> Result<Option<Value>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut *input)
            .take(LINE)
            .read_until(b'\n', &mut line)
            .await?
            == 0
        {
            return Ok(None);
        }
        ensure!(line.ends_with(b"\n"), "The answer was cut off or too large");
        if let Ok(value @ Value::Object(_)) = serde_json::from_slice(&line) {
            return Ok(Some(value));
        }
    }
}

impl Relay {
    pub(crate) async fn open(cmd: &mut Command) -> Result<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let group = ProcessGroup(child.id().context("missing child PID")? as i32);
        let mut relay = Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().context("no stdout")?),
            child: Some((child, group)),
            next: 0,
        };
        let hello = json!({"protocolVersion":"2025-06-18","capabilities":{},
            "clientInfo":{"name":"subfloor","version":env!("CARGO_PKG_VERSION")}});
        match relay.ask("initialize", hello).await {
            Ok(_) => {}
            Err(e) => return Err(relay.why().await.unwrap_or(e)),
        }
        relay
            .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        Ok(relay)
    }

    /// What the program said when it could not start. The SSH client's own
    /// messages (it exits with 255) name the address and are left out.
    async fn why(&mut self) -> Option<anyhow::Error> {
        let (child, _) = self.child.as_mut()?;
        let mut err = child.stderr.take()?;
        let mut said = Vec::new();
        let read = async {
            let _ = (&mut err).take(8192).read_to_end(&mut said).await;
            child.wait().await
        };
        let status = tokio::time::timeout(Duration::from_secs(5), read)
            .await
            .ok()?
            .ok()?;
        let said = String::from_utf8_lossy(&said);
        let last = said.lines().rev().find(|l| !l.trim().is_empty())?.trim();
        (status.code() != Some(255)).then(|| anyhow::anyhow!("It said: {}", scrub::scrub(last)))
    }

    async fn send(&mut self, value: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&value)?;
        line.push(b'\n');
        let input = self.input.as_mut().context("The connection closed")?;
        input.write_all(&line).await?;
        Ok(input.flush().await?)
    }

    pub(crate) async fn ask(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        while let Some(mut value) = message(&mut self.output).await? {
            // Its notifications and log lines carry no answer.
            if value["id"] != id || !value["method"].is_null() {
                continue;
            }
            if let Some(why) = value["error"]["message"].as_str() {
                bail!("{}", scrub::scrub(why));
            }
            return Ok(value["result"].take());
        }
        bail!("The connection closed")
    }
}

/// The installed tools as the agent reads them.
pub(crate) fn manual(tools: &Value) -> String {
    let mut text = String::from("Pass one of these as tool, with its fields in args.");
    for tool in tools["tools"].as_array().into_iter().flatten() {
        text += &format!(
            "\n\n{}: {}\nargs: {}",
            tool["name"].as_str().unwrap_or_default(),
            tool["description"].as_str().unwrap_or_default(),
            json!({"properties":tool["inputSchema"]["properties"],"required":tool["inputSchema"]["required"],
                "$defs":tool["inputSchema"]["$defs"]}),
        );
    }
    text
}

/// What kind of picture this base64 holds, by how it begins.
pub(crate) fn picture(data: &str) -> Option<&'static str> {
    [
        ("iVBORw0", "image/png"),
        ("/9j/", "image/jpeg"),
        ("UklGR", "image/webp"),
        ("R0lGOD", "image/gif"),
    ]
    .into_iter()
    .find_map(|(start, kind)| data.starts_with(start).then_some(kind))
}

/// The same for a picture already checked.
pub(crate) fn kind(data: &str) -> &'static str {
    picture(data).unwrap_or("image/png")
}

/// A tool's result as an answer: its text, then its pictures.
pub(crate) fn result(value: &Value, seen: impl FnOnce(&str)) -> Reply {
    let parts = || value["content"].as_array().into_iter().flatten();
    let text: Vec<_> = parts().filter_map(|p| p["text"].as_str()).collect();
    let text = text.join("\n");
    seen(&text);
    let mut text = scrub::scrub(&text).into_owned();
    if text.len() > TEXT {
        text.truncate(text.floor_char_boundary(TEXT));
        text += "\n[cut here; ask for less, such as fewer controls]";
    }
    Reply {
        ok: value["isError"] != true,
        text,
        images: parts()
            .filter(|p| p["type"] == "image")
            .filter_map(|p| p["data"].as_str())
            .filter(|data| picture(data).is_some())
            .map(str::to_owned)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_keeps_its_text_and_its_pictures() {
        let value = json!({"content":[{"type":"text","text":"1 button OK"},
            {"type":"image","mimeType":"image/png","data":"iVBORw0="},
            {"type":"image","mimeType":"image/svg+xml","data":"PHN2Zz4="}],"isError":false});
        let mut scanned = String::new();
        let reply = result(&value, |t| scanned = t.to_owned());
        assert_eq!((reply.ok, reply.text.as_str()), (true, "1 button OK"));
        assert_eq!(
            (reply.images, scanned.as_str()),
            (vec!["iVBORw0=".to_owned()], "1 button OK")
        );
        let long = json!({"content":[{"type":"text","text":"é".repeat(TEXT)}],"isError":true});
        let reply = result(&long, |_| ());
        assert!(!reply.ok && reply.text.len() < TEXT + 100 && reply.text.contains("[cut here"));
    }

    #[tokio::test]
    async fn a_greeting_before_the_first_message_is_skipped() {
        let mut input = BufReader::new(&b"Welcome\r\n{\"id\":1}\n{\"id\""[..]);
        assert_eq!(message(&mut input).await.unwrap(), Some(json!({"id":1})));
        assert!(message(&mut input).await.is_err(), "half a message");
    }
}
