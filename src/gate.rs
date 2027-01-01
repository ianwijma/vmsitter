//! The host's side of `vms` inside the VM.
//!
//! It answers two requests on the direct line, and keeps the program in the VM the
//! same as ours.
//!
//! Everything that comes from the VM is untrusted. A request is one short line, either
//! `stats` or `snapshot <reason>`. The reason is only ever text. Nothing here may end
//! the service, and nothing writes to the log per request, so a loop cannot fill the disk.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use vsock::{VMADDR_CID_ANY, VsockListener, VsockStream};

use crate::control::{self, DISABLED};
use crate::run::run as run_program;
use crate::{create, lock, ssh, stats};

/// Where the host listens on the direct line.
pub const PORT: u32 = 5252;
const PROGRAM: &str = "/usr/local/bin/vmsitter";
/// What `vms snapshot` printed. A file, so it goes on when the service is restarted.
const OUTPUT: &str = "/run/vmsitter/gate.out";

const MAX_REQUEST: usize = 512;
const MAX_CONNECTIONS: usize = 8;
/// For the VM to send its request, and to take the answer.
const TALK: Duration = Duration::from_secs(5);
const SNAPSHOT: Duration = Duration::from_secs(5 * 60);
/// So a loop in the VM cannot keep the host busy, or grow LVM's own archive forever.
const MOST: usize = 5;
const PER: Duration = Duration::from_secs(10 * 60);
const RETRY: Duration = Duration::from_secs(10);

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
static MADE: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

/// The job in the service.
pub fn run() {
    let keeper = thread::Builder::new().name("program".into());
    if let Err(error) = keeper.spawn(keep_current) {
        eprintln!("vms: requests from the VM: cannot keep its program current: {error}");
    }

    // Tried again for as long as it takes: the module can be missing for a while.
    let mut problem = String::new();
    loop {
        if let Err(error) = listen() {
            report(&mut problem, "requests from the VM", &error);
        }
        thread::sleep(RETRY);
    }
}

fn listen() -> Result<()> {
    let listener = VsockListener::bind_with_cid_port(VMADDR_CID_ANY, PORT)
        .context("cannot listen on the direct line")?;
    loop {
        let (stream, peer) = listener.accept().context("cannot accept")?;
        // Only our VM. Dropping the connection closes it.
        if peer.cid() != ssh::CID {
            continue;
        }
        if CONNECTIONS.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            send(&stream, &refusal("the host is busy. Try again in a moment"));
            CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let spawned = thread::Builder::new().spawn(move || {
            handle(&stream);
            CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

enum Request {
    Stats,
    Snapshot(String),
}

fn parse(line: &[u8]) -> Option<Request> {
    if line == b"stats" {
        return Some(Request::Stats);
    }
    let rest = line.strip_prefix(b"snapshot")?;
    if !rest.is_empty() && !rest.starts_with(b" ") {
        return None;
    }
    // Plain text: nothing that steers a terminal or turns the line around.
    let text: String = String::from_utf8_lossy(rest)
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .collect();
    // Marked, so it cannot pass for a snapshot of the host or the daily one.
    Some(Request::Snapshot(match text.trim() {
        "" => "from the VM".to_string(),
        text => format!("VM: {}", text.chars().take(76).collect::<String>()),
    }))
}

fn handle(stream: &VsockStream) {
    let Some(line) = read_line(stream) else {
        return send(stream, &refusal("no request, or a too long one"));
    };
    let Some(request) = parse(&line) else {
        return send(
            stream,
            &refusal("only `vms stats` and `vms snapshot` work inside the VM"),
        );
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return send(
            stream,
            &refusal("the host is busy with another request. Try again in a moment"),
        );
    }
    let answer = match request {
        Request::Stats => numbers(),
        Request::Snapshot(reason) => snapshot(&reason),
    };
    // Before sending: a slow reader in the VM must not keep others out.
    BUSY.store(false, Ordering::SeqCst);
    send(
        stream,
        &answer.unwrap_or_else(|error| refusal(&format!("{error:#}"))),
    );
}

/// The first line, if it is short enough and here in time.
fn read_line(mut stream: &VsockStream) -> Option<Vec<u8>> {
    let deadline = Instant::now() + TALK;
    let mut line = Vec::new();
    let mut part = [0; MAX_REQUEST];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let read = stream.read(&mut part).ok()?;
        if read == 0 {
            return None;
        }
        line.extend_from_slice(part.get(..read)?);
        let end = line.iter().position(|&byte| byte == b'\n');
        if end.unwrap_or(line.len()) > MAX_REQUEST {
            return None;
        }
        if let Some(end) = end {
            line.truncate(end);
            return Some(line);
        }
    }
}

/// Sends what it can within the time limit. A VM that does not listen is its own loss.
fn send(mut stream: &VsockStream, answer: &Value) {
    let text = answer.to_string();
    let mut rest = text.as_bytes();
    let deadline = Instant::now() + TALK;
    while !rest.is_empty() {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return;
        };
        if stream
            .set_write_timeout(Some(left.max(Duration::from_millis(1))))
            .is_err()
        {
            return;
        }
        match stream.write(rest) {
            Ok(0) | Err(_) => return,
            Ok(sent) => rest = rest.get(sent..).unwrap_or_default(),
        }
    }
}

fn refusal(why: &str) -> Value {
    json!({ "ok": false, "text": why })
}

/// Both forms at once, so the request needs no options.
fn numbers() -> Result<Value> {
    Ok(json!({ "ok": true, "text": stats::answer(false)?, "csv": stats::answer(true)? }))
}

/// Runs `vms snapshot`, which takes the lock and prints, and returns what it said.
fn snapshot(reason: &str) -> Result<Value> {
    let Ok(mut made) = MADE.lock() else {
        bail!("the host cannot count the snapshots");
    };
    // The limit first: a loop over it must not even touch the main lock, or the
    // guard would think someone is changing the VM.
    made.retain(|at| at.elapsed() < PER);
    if made.len() >= MOST {
        let wait = made
            .first()
            .map_or(PER, |at| PER.saturating_sub(at.elapsed()));
        bail!(
            "at most {MOST} snapshots in 10 minutes. Try again in {} seconds",
            wait.as_secs() + 1
        );
    }
    // A command on the host may hold the lock for minutes. Do not queue behind it.
    // The lock is let go at once: `vms snapshot` takes it itself.
    if lock::try_lock()?.is_none() {
        bail!("the host is busy changing the VM. Try again in a few minutes");
    }
    made.push(Instant::now());
    drop(made);

    let output = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(OUTPUT)
        .with_context(|| format!("cannot write {OUTPUT}"))?;
    let mut child = Command::new(PROGRAM)
        // After `--` a reason can never be read as an option.
        .args(["snapshot", "--", reason])
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        // A restart of the service must not cut a snapshot in half.
        .process_group(0)
        .spawn()
        .context("cannot start vms snapshot")?;

    let deadline = Instant::now() + SNAPSHOT;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            thread::spawn(move || child.wait());
            bail!("the snapshot takes too long. Ask the owner to look at the host");
        }
        thread::sleep(Duration::from_millis(100));
    };

    let mut said = Vec::new();
    File::open(OUTPUT)
        .and_then(|file| file.take(4096).read_to_end(&mut said))
        .with_context(|| format!("cannot read {OUTPUT}"))?;
    let said = String::from_utf8_lossy(&said);
    let said = said.trim();
    Ok(json!({
        "ok": status.success(),
        "text": format!("{}\n", said.strip_prefix("vms: ").unwrap_or(said)),
    }))
}

// --- The program in the VM ---

/// Looks now and then whether the VM has our version. That covers an update, an old
/// snapshot that was put back, and a VM from before this.
fn keep_current() {
    let mut problem = String::new();
    loop {
        let wait = match look() {
            Ok(true) => Duration::from_secs(10 * 60),
            Ok(false) => RETRY * 3,
            Err(error) => {
                report(&mut problem, "putting vms in the VM", &error);
                RETRY * 3
            }
        };
        thread::sleep(wait);
    }
}

/// False when now is not the time.
fn look() -> Result<bool> {
    if Path::new(DISABLED).exists() || Path::new(create::CREATING).exists() {
        return Ok(false);
    }
    if !control::state().is_ok_and(|state| state == "running") {
        return Ok(false);
    }
    install()?;
    Ok(true)
}

/// Makes `/usr/local/bin/vmsitter` in the VM the same as ours, with the name `vms`.
pub fn install() -> Result<()> {
    let short = Duration::from_secs(30);
    let sum = run_program("sha256sum", &[PROGRAM], short)?;
    let sum = sum
        .split_whitespace()
        .next()
        .context("sha256sum printed nothing")?;
    // Beside it first, and only moved there when it is whole.
    let script = format!(
        "set -eu\n\
         file={PROGRAM}\n\
         if ! echo \"{sum}  $file\" | sha256sum -c --status 2>/dev/null; then\n\
         new=$file.new.$$\n\
         trap 'rm -f \"$new\"' EXIT\n\
         cat >\"$new\"\n\
         echo \"{sum}  $new\" | sha256sum -c --status\n\
         chmod 755 \"$new\"\n\
         mv -f \"$new\" \"$file\"\n\
         fi\n\
         ln -sfn vmsitter /usr/local/bin/vms\n"
    );
    let program = File::open(PROGRAM).with_context(|| format!("cannot open {PROGRAM}"))?;
    ssh::feed(&script, program, Duration::from_secs(120))
}

/// Prints a problem once, not again and again.
fn report(last: &mut String, what: &str, error: &anyhow::Error) {
    let text = format!("{error:#}");
    if *last != text {
        eprintln!("vms: {what}: {text}");
        *last = text;
    }
}
