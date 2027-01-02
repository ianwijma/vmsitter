//! `vms status`. It always answers: what it cannot find out, it says. It changes nothing
//! and takes no lock, so it also works while another command waits.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use anyhow::Result;
use serde_json::Value;

use crate::control::{self, DISABLED, STOPPED, VM};
use crate::stats::utc;
use crate::{create, progress};

const ATTENTION: &str = "/run/vmsitter/attention";
const STATS: &str = "/run/vmsitter/stats.json";

const SHORT: Duration = Duration::from_secs(10);

pub fn status() -> Result<()> {
    let setup = progress::read();
    if let Some(step) = &setup {
        println!("Setup:     {step}");
    }
    let unfinished = Path::new(create::CREATING).exists();
    if unfinished && setup.is_none() {
        println!("Setup:     not finished. Run `vms setup`");
    }
    match control::state() {
        Ok(state) => {
            println!("VM:        {state}");
            match state.as_str() {
                "running" => guest(),
                "paused" => println!("Healthy:   no, it is paused"),
                _ => {}
            }
        }
        // Its definition only comes once Ubuntu is installed, and on a host from the
        // stick libvirt only once the first setup runs.
        Err(_) if unfinished || setup.is_some() || !create::is_made() => {
            println!("VM:        not made yet");
        }
        Err(error) => println!("VM:        unknown, no answer from libvirt: {error:#}"),
    }

    if Path::new(STOPPED).exists() {
        println!("Stopped:   by `vms stop`, it stays off until `vms start`");
    }
    if Path::new(DISABLED).exists() {
        println!("vmsitter:  DISABLED, it leaves the VM alone until `vms enable`");
    }
    attention();
    stats();
    Ok(())
}

/// What only the guest agent knows.
fn guest() {
    // A ping with its own time limit first, so a silent agent is not asked more.
    let ping = r#"{"execute":"guest-ping"}"#;
    if let Err(error) = control::virsh(&["qemu-agent-command", VM, ping, "--timeout", "5"], SHORT) {
        println!("Healthy:   no, the guest agent does not answer: {error:#}");
        println!("Addresses: unknown");
        return;
    }
    println!("Healthy:   yes, the guest agent answers");
    match control::virsh(&["domifaddr", VM, "--source", "agent"], SHORT) {
        Ok(table) => {
            let found = addresses(&table);
            if found.is_empty() {
                println!("Addresses: none");
            } else {
                println!("Addresses: {}", found.join(", "));
            }
        }
        Err(error) => println!("Addresses: unknown: {error:#}"),
    }
}

/// The addresses in the table of `virsh domifaddr`, without those only the VM can use.
fn addresses(table: &str) -> Vec<&str> {
    table
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().rev();
            let address = words.next()?;
            matches!(words.next()?, "ipv4" | "ipv6").then_some(address)
        })
        .filter_map(|address| address.split('/').next())
        .filter(|address| {
            !(address.starts_with("127.") || *address == "::1" || address.starts_with("fe80:"))
        })
        .collect()
}

fn attention() {
    let entries = match fs::read_dir(ATTENTION) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => return println!("Attention: cannot read {ATTENTION}: {error}"),
    };
    let mut files: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    if files.is_empty() {
        return;
    }
    files.sort();
    println!("Attention:");
    for file in files {
        let subject = file.file_name().unwrap_or_default().to_string_lossy();
        match fs::read_to_string(&file) {
            Ok(text) => println!("  {subject}: {}", text.trim()),
            Err(error) => println!("  {subject}: cannot read it: {error}"),
        }
    }
}

/// The newest values in two short lines. `vms stats` shows the rest.
fn stats() {
    let text = match fs::read_to_string(STATS) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => return println!("Stats:     cannot read {STATS}: {error}"),
    };
    let Ok(stats) = serde_json::from_str::<Value>(&text) else {
        return println!("Stats:     {STATS} is not valid");
    };
    let now = UNIX_EPOCH.elapsed().map_or(0, |time| time.as_secs());
    let time = stats["time"].as_str().unwrap_or_default();
    // Older than a few rounds: the job is not writing any more.
    if *time < *utc(now.saturating_sub(30)) {
        return println!("Stats:     nothing new since {time}. Does the service run?");
    }
    // A missing value is a `-`, never zero.
    let value = |name: &str| {
        stats[name]
            .as_f64()
            .map_or_else(|| "-".to_string(), |number| number.to_string())
    };
    println!(
        "Use:       CPU {} %, memory {} of {} MB",
        value("cpu_percent"),
        value("memory_used_mb"),
        value("memory_total_mb"),
    );
    println!(
        "Traffic:   disk read {} write {}, network in {} out {} (KiB/s). More: `vms stats`",
        value("disk_read_kib_s"),
        value("disk_write_kib_s"),
        value("net_in_kib_s"),
        value("net_out_kib_s"),
    );
}
