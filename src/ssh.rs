//! `vms ssh`, over the direct line (vsock): it works without any network.

use std::fs::File;
use std::io::IsTerminal;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::run::run;

/// The key from the host to the VM.
pub const KEY: &str = "/etc/vmsitter/vm_key";
/// The number of the VM on the direct line.
pub const CID: u32 = 3;
/// There when the VM has Ubuntu Desktop, whose login is `agent`. A VM with
/// Ubuntu Server from an earlier version has no such user.
pub const DESKTOP: &str = "/var/lib/vmsitter/desktop";

/// `root` is what the host itself works as.
fn args(user: &str) -> Vec<String> {
    // The line ends inside this machine, so there is no host key to check. A
    // wiped VM has a new one.
    [
        "-F",
        "/dev/null",
        "-i",
        KEY,
        "-o",
        "IdentitiesOnly=yes",
        "-o",
        &format!("ProxyCommand=socat - VSOCK-CONNECT:{CID}:22"),
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-o",
        "LogLevel=ERROR",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        &format!("{user}@vmsitter"),
    ]
    .map(String::from)
    .to_vec()
}

/// Runs one command in the VM, without asking anything.
pub fn in_vm(command: &str, limit: Duration) -> Result<String> {
    let mut all = vec!["-o".to_string(), "BatchMode=yes".to_string()];
    all.extend(args("root"));
    all.push(command.to_string());
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    run("ssh", &all, limit)
}

/// Whether SSH in the VM greets us on the direct line. No login, so it is cheap.
///
/// The connection alone says nothing: the VM's kernel and systemd accept it also
/// when nothing runs any more. The greeting comes from `sshd` itself.
pub fn answers() -> bool {
    // The VM could send without end: read no more than the greeting needs.
    run(
        "socat",
        &[
            "-t",
            "5",
            "-",
            &format!("VSOCK-CONNECT:{CID}:22,readbytes=64"),
        ],
        Duration::from_secs(10),
    )
    .is_ok_and(|said| said.starts_with("SSH-"))
}

/// Runs a script in the VM with a file as its input, and only says whether it worked.
/// What the VM prints is thrown away, so it cannot fill our memory.
pub fn feed(script: &str, input: File, limit: Duration) -> Result<()> {
    let mut child = Command::new("ssh")
        .args(["-o", "BatchMode=yes"])
        .args(args("root"))
        .arg(script)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start ssh")?;
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            bail!("the VM could not be reached, or it could not do it ({status})");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            thread::spawn(move || child.wait());
            bail!("the VM took longer than {limit:?}");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// A login by a person or an agent, so it has no time limit.
pub fn ssh() -> Result<()> {
    let mut ssh = Command::new("ssh");
    let user = if Path::new(DESKTOP).exists() {
        "agent"
    } else {
        "root"
    };
    ssh.args(args(user));
    // Commands from a pipe: without this they come after Ubuntu's welcome text.
    if !std::io::stdin().is_terminal() {
        ssh.arg("bash -l");
    }
    // Only returns when ssh cannot start.
    Err(ssh.exec()).context("cannot start ssh")
}
