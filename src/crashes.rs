//! The evidence of past crashes, and `vms crashes`.
//!
//! One folder per crash. The console, the screen and the stats come from inside the
//! VM: untrusted, so their size is limited and they are cleaned before printing.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write as _};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::control::{self, Qemu, VM};
use crate::stats;

const FOLDER: &str = "/var/lib/vmsitter/crashes";
const CONSOLE_LOG: &str = "/var/log/vmsitter-console.log";
const STATS: &str = "/run/vmsitter/stats.json";
const KEEP: usize = 20;
const CONSOLE_MOST: u64 = 32 * 1024;
const STATS_MOST: usize = 64 * 1024;

/// Saves what there is, and returns the number. A missing part is left out.
pub fn save(reason: &str, last_stats: Option<&str>) -> Result<u64> {
    let mut old = numbers()?;
    let number = old.last().map_or(1, |last| last.saturating_add(1));
    let folder = folder(number);
    fs::create_dir_all(&folder).with_context(|| format!("cannot make {}", folder.display()))?;

    let time = stats::utc(UNIX_EPOCH.elapsed()?.as_secs());
    fs::write(folder.join("reason.txt"), format!("{time}  {reason}\n"))
        .context("cannot write the reason")?;

    match console() {
        Ok(bytes) => {
            if let Err(error) = fs::write(folder.join("console.txt"), bytes) {
                eprintln!("guard: cannot save the console: {error}");
            }
        }
        Err(error) => eprintln!("guard: cannot read the console: {error:#}"),
    }

    let now = fs::read_to_string(STATS).ok();
    if let Some(stats) = last_stats.or(now.as_deref()) {
        let stats = &stats.as_bytes()[..stats.len().min(STATS_MOST)];
        if let Err(error) = fs::write(folder.join("stats.json"), stats) {
            eprintln!("guard: cannot save the stats: {error}");
        }
    }

    // Without a process there is no screen.
    if matches!(control::qemu(), Ok(Qemu::Running(_))) {
        screen(&folder);
    }

    old.push(number);
    let too_many = old.len().saturating_sub(KEEP);
    for number in &old[..too_many] {
        if let Err(error) = fs::remove_dir_all(self::folder(*number)) {
            eprintln!("guard: cannot delete crash {number}: {error}");
        }
    }
    Ok(number)
}

fn screen(folder: &std::path::Path) {
    let file = folder.join("screen");
    let Some(path) = file.to_str() else {
        return;
    };
    match control::virsh(&["screenshot", VM, path], Duration::from_secs(10)) {
        // libvirt says which kind of picture it made.
        Ok(said) => {
            let ending = if said.contains("image/png") {
                "png"
            } else {
                "ppm"
            };
            if let Err(error) = fs::rename(&file, file.with_extension(ending)) {
                eprintln!("guard: cannot name the picture: {error}");
            }
        }
        Err(error) => {
            eprintln!("guard: no picture of the screen: {error:#}");
            let _ = fs::remove_file(&file);
        }
    }
}

/// The end of the console log.
fn console() -> Result<Vec<u8>> {
    let mut file = File::open(CONSOLE_LOG)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(CONSOLE_MOST)))?;
    let mut bytes = Vec::new();
    file.take(CONSOLE_MOST).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn folder(number: u64) -> PathBuf {
    PathBuf::from(FOLDER).join(number.to_string())
}

/// The saved crashes, oldest first.
fn numbers() -> Result<Vec<u64>> {
    let entries = match fs::read_dir(FOLDER) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("cannot read {FOLDER}")),
    };
    let mut numbers: Vec<u64> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    numbers.sort_unstable();
    Ok(numbers)
}

pub fn crashes(number: Option<u64>) -> Result<()> {
    let text = match number {
        Some(number) => evidence(number)?,
        None => list()?,
    };
    // Not `println!`: it panics when the reader stops early, as with `| head`.
    match io::stdout().write_all(text.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
}

fn list() -> Result<String> {
    let numbers = numbers()?;
    if numbers.is_empty() {
        return Ok("No crashes saved.\n".into());
    }
    let mut text = String::new();
    for number in numbers {
        let reason = read(number, "reason.txt").unwrap_or_else(|| "no reason saved".into());
        writeln!(text, "{number:>4}  {}", clean(&reason).trim())?;
    }
    text.push_str("\n`vms crashes <number>` shows the evidence.\n");
    Ok(text)
}

fn evidence(number: u64) -> Result<String> {
    let folder = folder(number);
    if !folder.is_dir() {
        bail!("there is no crash {number}");
    }
    let mut text = String::new();
    for (title, file) in [
        ("Reason", "reason.txt"),
        ("Stats, the last ones before it", "stats.json"),
        ("Last console messages", "console.txt"),
    ] {
        let found = read(number, file);
        let found = found.map_or_else(|| "none".into(), |found| clean(&found));
        writeln!(text, "== {title} ==\n{}\n", found.trim_end())?;
    }
    let picture = ["screen.png", "screen.ppm"]
        .map(|name| folder.join(name))
        .into_iter()
        .find(|path| path.exists());
    let picture = picture.map_or_else(
        || "none, there was no picture to take".into(),
        |path| path.display().to_string(),
    );
    writeln!(text, "== Screen ==\n{picture}")?;
    Ok(text)
}

fn read(number: u64, file: &str) -> Option<String> {
    let bytes = fs::read(folder(number).join(file)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Takes out everything that could steer a terminal: escape sequences, other
/// control characters, and the marks that turn text around.
fn clean(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // Colours and cursor moves: `ESC [ ... letter`.
            '\u{1b}' => {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next_if(|c| matches!(c, ' '..='?')).is_some() {}
                    chars.next_if(|c| matches!(c, '@'..='~'));
                }
            }
            '\n' | '\t' => result.push(c),
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() => {}
            c => result.push(c),
        }
    }
    result
}
