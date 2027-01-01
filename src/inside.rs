//! The two commands that work inside the VM. They ask the host, over the direct line.
//!
//! A snapshot freezes the file systems here while we wait for the answer, so nothing
//! may be written to disk between the request and the answer.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use vsock::{VMADDR_CID_HOST, VsockStream};

use crate::gate::PORT;

/// A snapshot gets 5 minutes on the host.
const LIMIT: Duration = Duration::from_secs(6 * 60);
const MAX_ANSWER: u64 = 1024 * 1024;

pub fn snapshot(reason: Option<&str>) -> Result<()> {
    // One line: that is the whole request.
    let reason: String = reason
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(80)
        .collect();
    let answer = ask(&format!("snapshot {reason}\n"))?;
    print(&answer, "text")
}

pub fn stats(csv: bool) -> Result<()> {
    let answer = ask("stats\n")?;
    print(&answer, if csv { "csv" } else { "text" })
}

fn print(answer: &Value, field: &str) -> Result<()> {
    let text = answer[field]
        .as_str()
        .context("the host's answer is odd. Does it run another version?")?;
    io::stdout().write_all(text.as_bytes())?;
    Ok(())
}

/// Sends one request and returns the answer of the host, if it did what was asked.
fn ask(request: &str) -> Result<Value> {
    let mut stream = VsockStream::connect_with_cid_port(VMADDR_CID_HOST, PORT)
        .context("cannot reach the host. Does its vmsitter service run?")?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    // A host that is full answers and closes without reading. Its answer counts, so
    // a failure to send is not looked at.
    let _ = stream.write_all(request.as_bytes());

    let deadline = Instant::now() + LIMIT;
    let mut answer = Vec::new();
    let mut part = [0; 4096];
    let lost = "no answer from the host (did its service restart?). \
                A snapshot may or may not have been made";
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .context(lost)?;
        stream.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let read = stream.read(&mut part).context(lost)?;
        if read == 0 {
            break;
        }
        answer.extend_from_slice(&part[..read]);
        if answer.len() as u64 > MAX_ANSWER {
            bail!("the host's answer is too long");
        }
    }

    let answer: Value = serde_json::from_slice(&answer).map_err(|_| anyhow!(lost))?;
    if answer["ok"] != true {
        bail!("{}", answer["text"].as_str().unwrap_or("it failed").trim());
    }
    Ok(answer)
}
