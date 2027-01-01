//! `vms update` and `vms rollback`.
//!
//! `vmsitter.old`, next to the program, is the version before. Only the program changes
//! and only our service restarts, so the VM does not notice.

use std::env;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

use crate::lock::lock;
use crate::run::run;

const PROGRAM: &str = "/usr/local/bin/vmsitter";
const OLD: &str = "/usr/local/bin/vmsitter.old";
const NEXT: &str = "/usr/local/bin/vmsitter.new";
const START_FILE: &str = "/etc/init.d/vmsitter";

const RELEASES: &str = "https://github.com/ianwijma/vmsitter/releases/latest/download";
const FILE: &str = "vmsitter-x86_64-linux";
const SUMS: &str = "SHA256SUMS";

const HEALTHY_WITHIN: Duration = Duration::from_secs(60);
/// The service has to keep running this long, so a crash loop does not count as running.
const STAYS_UP: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_secs(10);

pub fn update() -> Result<()> {
    let from = env::var("VMSITTER_DOWNLOAD").unwrap_or_default();
    let from = match from.trim_end_matches('/') {
        "" => RELEASES,
        from => from,
    };
    // Its own name, so two updates at once cannot mix their files.
    let download = format!("{PROGRAM}.download-{}", process::id());
    let result = fetch(from, &download).and_then(|new| {
        if new {
            install(&download)
        } else {
            println!("Already up to date: {}.", version(PROGRAM)?);
            Ok(())
        }
    });
    let _ = fs::remove_file(&download);
    result
}

pub fn rollback() -> Result<()> {
    let _lock = lock()?;
    let old = fs::metadata(OLD).map_err(|_| anyhow!("there is no old version to go back to"))?;
    if old.ino() == fs::metadata(PROGRAM)?.ino() {
        bail!("there is no old version to go back to");
    }
    let old_version = version(OLD)?;
    link(OLD, NEXT)?;
    switch(NEXT)?;
    if has_service() {
        restart_and_watch()
            .with_context(|| format!("went back to {old_version}, but it is not healthy"))?;
    }
    println!("Went back to {old_version}.");
    Ok(())
}

/// Puts the program from `from` in `to`. Says no when it is the one we already have.
fn fetch(from: &str, to: &str) -> Result<bool> {
    let url = format!("{from}/{SUMS}");
    let sums = wget(&url, "-", SHORT * 3)?;
    let wanted = sums
        .lines()
        .find_map(|line| {
            let (sum, name) = line.split_once(char::is_whitespace)?;
            (name.trim_start().trim_start_matches('*') == FILE).then_some(sum)
        })
        .with_context(|| format!("{url} has no checksum for {FILE}"))?;
    if checksum(PROGRAM)? == wanted {
        return Ok(false);
    }

    wget(&format!("{from}/{FILE}"), to, Duration::from_secs(600))?;
    if checksum(to)? != wanted {
        bail!("the download is damaged (wrong checksum). Nothing changed");
    }
    fs::set_permissions(to, Permissions::from_mode(0o755))?;
    // On the disk before it takes the place of the old one, also if the power fails.
    File::open(to)?.sync_all()?;
    Ok(true)
}

/// Switches to the downloaded program, and back when that one is not healthy.
fn install(download: &str) -> Result<()> {
    let new_version = version(download).context("the new version does not run. Nothing changed")?;
    // Not while something is changing the VM. The restart would cut it off.
    let _lock = lock()?;
    let old_version = version(PROGRAM)?;
    let watch = has_service();
    // Otherwise a good version would look broken.
    if watch {
        libvirt_answers().context(
            "libvirt does not answer, so a new version cannot be checked. Nothing changed",
        )?;
    }

    switch(download)?;
    if !watch {
        println!("Updated from {old_version} to {new_version}. The service is not set up here.");
        return Ok(());
    }

    println!(
        "Checking {new_version}, at most {} seconds...",
        HEALTHY_WITHIN.as_secs()
    );
    let Err(problem) = restart_and_watch() else {
        println!("Updated from {old_version} to {new_version}.");
        return Ok(());
    };
    println!("Not healthy. Going back to {old_version}...");
    link(OLD, NEXT)?;
    fs::rename(NEXT, PROGRAM).context("cannot put the old version back")?;
    restart_and_watch().with_context(|| {
        format!(
            "{new_version} failed ({problem:#}). Back on {old_version}, which is not healthy either"
        )
    })?;
    bail!("{new_version} is not healthy: {problem:#}. Back on {old_version}")
}

/// Keeps the program as the old version and puts `next` in its place. There is a program
/// at every moment.
fn switch(next: &str) -> Result<()> {
    link(PROGRAM, OLD)?;
    fs::rename(next, PROGRAM).with_context(|| format!("cannot replace {PROGRAM}"))
}

/// A second name for the same file.
fn link(file: &str, name: &str) -> Result<()> {
    let _ = fs::remove_file(name);
    fs::hard_link(file, name).with_context(|| format!("cannot make {name}"))
}

fn has_service() -> bool {
    Path::new(START_FILE).exists()
}

/// Healthy: the service runs the program as it is now, and libvirt answers.
fn restart_and_watch() -> Result<()> {
    let deadline = Instant::now() + HEALTHY_WITHIN;
    run("rc-service", &["vmsitter", "restart"], SHORT * 3)?;

    let mut running: Option<(u32, Instant)> = None;
    loop {
        let pid = service_pid();
        if pid != running.map(|(pid, _)| pid) {
            running = pid.map(|pid| (pid, Instant::now()));
        }
        let problem = match running {
            Some((_, since)) if since.elapsed() >= STAYS_UP => match libvirt_answers() {
                Ok(()) => return Ok(()),
                Err(error) => error.context("libvirt does not answer"),
            },
            _ => anyhow!("the service does not stay up"),
        };
        if Instant::now() >= deadline {
            return Err(problem);
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// The process of the service, if it runs the program that is in place now.
fn service_pid() -> Option<u32> {
    let program = fs::metadata(PROGRAM).ok()?;
    let command = format!("{PROGRAM}\0service\0");
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid = entry.file_name().to_str()?.parse().ok()?;
        let path = entry.path();
        if fs::read(path.join("cmdline")).ok()? != command.as_bytes() {
            return None;
        }
        let runs = fs::metadata(path.join("exe")).ok()?;
        (runs.dev() == program.dev() && runs.ino() == program.ino()).then_some(pid)
    })
}

fn libvirt_answers() -> Result<()> {
    run(
        "virsh",
        &["-c", "qemu:///system", "version", "--daemon"],
        SHORT,
    )?;
    Ok(())
}

/// What the program calls itself, for example `vms 0.1.0`.
fn version(program: &str) -> Result<String> {
    Ok(run(program, &["--version"], SHORT)?.trim().to_owned())
}

fn checksum(file: &str) -> Result<String> {
    let output = run("sha256sum", &[file], SHORT * 3)?;
    let sum = output.split_whitespace().next();
    Ok(sum.context("sha256sum printed nothing")?.to_owned())
}

fn wget(url: &str, to: &str, limit: Duration) -> Result<String> {
    run("wget", &["-q", "-T", "30", "-O", to, url], limit)
        .with_context(|| format!("cannot download {url}"))
}
