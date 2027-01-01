//! `vms ssh`, over the direct line (vsock): it works without any network.

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::run::run;

/// The key from the host to the VM.
pub const KEY: &str = "/etc/vmsitter/vm_key";
/// The number of the VM on the direct line.
pub const CID: u32 = 3;

fn args() -> Vec<String> {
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
        "root@vmsitter",
    ]
    .map(String::from)
    .to_vec()
}

/// Runs one command in the VM, without asking anything.
pub fn in_vm(command: &str, limit: Duration) -> Result<String> {
    let mut all = vec!["-o".to_string(), "BatchMode=yes".to_string()];
    all.extend(args());
    all.push(command.to_string());
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    run("ssh", &all, limit)
}

/// A login by a person or an agent, so it has no time limit.
pub fn ssh() -> Result<()> {
    // Only returns when ssh cannot start.
    Err(Command::new("ssh").args(args()).exec()).context("cannot start ssh")
}
