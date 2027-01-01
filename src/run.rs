//! Run an outside program with a time limit. Use this for every one of them.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

/// Runs `program` and returns what it printed. Fails when it cannot start, ends
/// with an error, or is not done within `limit`.
///
/// It gets no input. On a timeout only the program itself is killed, not the
/// programs it started.
pub fn run(program: &str, args: &[&str], limit: Duration) -> Result<String> {
    start(program, args, None, limit)
}

/// Like [`run`], with `input` as what the program reads. Only for a short one: it is
/// written at once, before the output is read.
pub fn run_with_input(
    program: &str,
    args: &[&str],
    input: &str,
    limit: Duration,
) -> Result<String> {
    start(program, args, Some(input), limit)
}

fn start(program: &str, args: &[&str], input: Option<&str>, limit: Duration) -> Result<String> {
    let deadline = Instant::now() + limit;
    let mut child = Command::new(program)
        .args(args)
        .stdin(match input {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start {program}"))?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        // A program that ended already says why below.
        let _ = pipe.write_all(input.as_bytes());
    }

    // Read while it runs, otherwise a lot of output blocks the program.
    let stdout = collect(child.stdout.take());
    let stderr = collect(child.stderr.take());

    let too_slow = || anyhow!("{program} took longer than {limit:?}");
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            // A program stuck on a disk cannot be killed, so never wait for it here.
            thread::spawn(move || child.wait());
            return Err(too_slow());
        }
        thread::sleep(Duration::from_millis(20));
    };

    // Something the program started can keep the output open, so this has a limit too.
    let left = || deadline.saturating_duration_since(Instant::now());
    let stdout = stdout.recv_timeout(left()).map_err(|_| too_slow())?;
    let stderr = stderr.recv_timeout(left()).map_err(|_| too_slow())?;

    if !status.success() {
        bail!("{program} failed ({status}): {}", stderr.trim());
    }
    Ok(stdout)
}

fn collect(pipe: Option<impl Read + Send + 'static>) -> Receiver<String> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        let _ = send.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receive
}
