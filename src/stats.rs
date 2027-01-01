//! Collect stats in the service, and show them.
//!
//! The job writes the newest values to `stats.json` every 5 seconds, and one line per
//! minute to a file per day. `vms stats` only reads those, so it is quick and never
//! waits for the VM. A value that could not be measured is empty, never zero.
//!
//! CPU, disk and network come from libvirt. Memory, stall and programs come from inside
//! the VM, through the guest agent. Everything the VM says is untrusted.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::control::{self, VM};

/// The newest values. `vms status` shows it as it is.
const NOW: &str = "/run/vmsitter/stats.json";
/// One file per day (UTC) with one line per minute.
const HISTORY: &str = "/var/lib/vmsitter/stats";
const KEEP_DAYS: u64 = 30;

const EVERY: Duration = Duration::from_secs(5);
const PROGRAMS_EVERY: Duration = Duration::from_secs(30);
/// For one call to libvirt. It may be stuck.
const LIMIT: Duration = Duration::from_secs(5);
/// For our command in the VM to finish.
const GUEST_WAIT: Duration = Duration::from_secs(3);

/// The measured values, in the order of the columns on disk.
const NAMES: [&str; 10] = [
    "cpu_percent",
    "memory_used_mb",
    "memory_total_mb",
    "disk_read_kib_s",
    "disk_write_kib_s",
    "net_in_kib_s",
    "net_out_kib_s",
    "stall_cpu_percent",
    "stall_memory_percent",
    "stall_disk_percent",
];
const CPU: usize = 0;
const MEMORY_USED: usize = 1;
const MEMORY_TOTAL: usize = 2;
/// Disk read and write, network in and out: in this order from here.
const FIRST_RATE: usize = 3;
const FIRST_STALL: usize = 7;

type Values = [Option<f64>; NAMES.len()];

/// The job in the service.
pub fn run() {
    let mut job = Job::default();
    loop {
        let start = Instant::now();
        job.round();
        thread::sleep(EVERY.saturating_sub(start.elapsed()));
    }
}

#[derive(Default)]
struct Job {
    /// The counters of the round before, to make rates of them.
    counters: Option<(Instant, Counters)>,
    /// A command in the VM that did not finish in time.
    pending: Option<(i64, Instant)>,
    /// When the programs were last asked, and the CPU time each had used then.
    programs_at: Option<Instant>,
    ticks: HashMap<(u64, u64), u64>,
    by_cpu: Vec<Program>,
    by_memory: Vec<Program>,
    /// The minute we are in, and its samples.
    minute: Option<u64>,
    samples: Vec<Values>,
}

impl Job {
    fn round(&mut self) {
        let mut values: Values = [None; NAMES.len()];
        let stats = control::virsh(
            &[
                "domstats",
                VM,
                "--nowait",
                "--state",
                "--cpu-total",
                "--vcpu",
                "--block",
                "--interface",
            ],
            LIMIT,
        )
        .ok()
        .map(|text| Counters::read(&text));

        let at = Instant::now();
        let state = stats.as_ref().and_then(|counters| counters.state);
        let running = state == Some(1);
        let cpus = stats.as_ref().and_then(|counters| counters.cpus);

        match (running, stats) {
            (true, Some(new)) => {
                if let Some((then, old)) = &self.counters {
                    let seconds = at.duration_since(*then).as_secs_f64();
                    let rate = |new: Option<u64>, old: Option<u64>| {
                        // A smaller number means the VM started again in between.
                        Some(new?.checked_sub(old?)? as f64 / seconds)
                    };
                    values[CPU] = rate(new.cpu_ns, old.cpu_ns)
                        .zip(cpus)
                        .map(|(ns, cpus)| (ns / 1e7 / cpus as f64).min(100.0));
                    for (index, (new, old)) in new.bytes.iter().zip(old.bytes).enumerate() {
                        values[FIRST_RATE + index] = rate(*new, old).map(|bytes| bytes / 1024.0);
                    }
                }
                self.counters = Some((at, new));
                self.ask_the_guest(cpus, &mut values);
            }
            _ => {
                self.counters = None;
                self.pending = None;
                self.programs_at = None;
                self.by_cpu.clear();
                self.by_memory.clear();
            }
        }

        let Ok(now) = UNIX_EPOCH.elapsed().map(|since| since.as_secs()) else {
            return;
        };
        if let Err(error) = self.write_now(now, state, &values) {
            eprintln!("stats: {error:#}");
        }

        let minute = now / 60;
        if let Some(last) = self.minute
            && last != minute
        {
            if let Err(error) = save_minute(last * 60, &average(&self.samples)) {
                eprintln!("stats: {error:#}");
            }
            self.samples.clear();
        }
        self.minute = Some(minute);
        self.samples.push(values);
    }

    /// Memory and stall, and every 30 seconds the programs.
    fn ask_the_guest(&mut self, cpus: Option<u64>, values: &mut Values) {
        let programs = self
            .programs_at
            .is_none_or(|at| at.elapsed() >= PROGRAMS_EVERY);
        let mut script = String::from(
            "grep -sE '^(MemTotal:|MemAvailable:|some )' \
             /proc/meminfo /proc/pressure/cpu /proc/pressure/memory /proc/pressure/io",
        );
        if programs {
            script.push_str("; cat /proc/[0-9]*/stat 2>/dev/null");
        }
        let Some(output) = self.in_guest(&script) else {
            // Old lists would look like new ones.
            self.by_cpu.clear();
            self.by_memory.clear();
            return;
        };

        read_memory_and_stall(&output, values);
        if programs {
            self.read_programs(&output, cpus);
        }
    }

    /// Runs a shell script in the VM. `None` when the guest agent is silent or slow.
    fn in_guest(&mut self, script: &str) -> Option<String> {
        // Fetching the result is what makes the agent forget a command.
        if let Some((pid, since)) = self.pending {
            let done = agent(json!({"execute": "guest-exec-status", "arguments": {"pid": pid}}))
                .is_some_and(|answer| answer["exited"] == true);
            if !done && since.elapsed() < Duration::from_secs(60) {
                return None;
            }
            self.pending = None;
        }

        // `timeout` in the VM, so commands do not pile up in one that is stuck.
        let started = agent(json!({"execute": "guest-exec", "arguments": {
            "path": "timeout",
            "arg": ["10", "sh", "-c", script],
            "capture-output": true,
        }}))?;
        let pid = started["pid"].as_i64()?;
        let start = Instant::now();
        // Kept until the result is fetched, also when a question below gets no answer.
        self.pending = Some((pid, start));
        while start.elapsed() < GUEST_WAIT {
            thread::sleep(Duration::from_millis(100));
            let answer = agent(json!({"execute": "guest-exec-status", "arguments": {"pid": pid}}))?;
            if answer["exited"] == true {
                self.pending = None;
                let output = STANDARD.decode(answer["out-data"].as_str()?).ok()?;
                return Some(String::from_utf8_lossy(&output).into_owned());
            }
        }
        None
    }

    fn read_programs(&mut self, output: &str, cpus: Option<u64>) {
        let seconds = self.programs_at.map(|at| at.elapsed().as_secs_f64());
        let mut ticks = HashMap::new();
        let mut programs = Vec::new();
        for line in output.lines() {
            let Some(found) = Stat::read(line) else {
                continue;
            };
            // Percent of the whole VM. The kernel counts in 100ths of a second.
            let cpu_percent = seconds.zip(cpus).map(|(seconds, cpus)| {
                let before = self.ticks.get(&found.id).copied().unwrap_or(0);
                let used = found.ticks.saturating_sub(before);
                (used as f64 / seconds / cpus as f64).min(100.0)
            });
            ticks.insert(found.id, found.ticks);
            programs.push(Program {
                name: found.name,
                cpu_percent,
                // Pages of 4 KiB.
                memory_mb: found.pages / 256,
            });
        }
        self.ticks = ticks;
        self.programs_at = Some(Instant::now());

        programs.sort_by_key(|program| std::cmp::Reverse(program.memory_mb));
        self.by_memory = programs.iter().take(3).cloned().collect();
        programs.retain(|program| program.cpu_percent.is_some_and(|cpu| cpu >= 0.1));
        programs.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        programs.truncate(3);
        self.by_cpu = programs;
    }

    /// A new file, then a rename: a reader never sees half of it.
    fn write_now(&self, now: u64, state: Option<u64>, values: &Values) -> Result<()> {
        let mut fields = Map::new();
        fields.insert("time".into(), json!(utc(now)));
        fields.insert("vm".into(), json!(state.map(state_name)));
        for (name, value) in NAMES.iter().zip(values) {
            fields.insert((*name).into(), json!(value.map(round)));
        }
        let list = |programs: &[Program]| {
            Value::from(programs.iter().map(Program::json).collect::<Vec<_>>())
        };
        fields.insert("programs_by_cpu".into(), list(&self.by_cpu));
        fields.insert("programs_by_memory".into(), list(&self.by_memory));

        // One line per field, so it stays short and readable in `vms status`.
        let lines: Vec<String> = fields
            .iter()
            .map(|(name, value)| format!("  \"{name}\": {value}"))
            .collect();
        let text = format!("{{\n{}\n}}\n", lines.join(",\n"));

        let new = format!("{NOW}.new");
        fs::create_dir_all("/run/vmsitter").context("cannot make /run/vmsitter")?;
        fs::write(&new, text)
            .and_then(|()| fs::rename(&new, NOW))
            .with_context(|| format!("cannot write {NOW}"))
    }
}

/// One command to the guest agent, and what it returns.
fn agent(command: Value) -> Option<Value> {
    let command = command.to_string();
    let answer = control::virsh(
        &["qemu-agent-command", VM, &command, "--timeout", "3"],
        LIMIT,
    )
    .ok()?;
    let mut answer: Value = serde_json::from_str(&answer).ok()?;
    answer.get_mut("return").map(Value::take)
}

/// What libvirt counts for the VM.
#[derive(Default)]
struct Counters {
    state: Option<u64>,
    cpus: Option<u64>,
    cpu_ns: Option<u64>,
    /// All disks together read and written, all network cards together in and out.
    bytes: [Option<u64>; 4],
}

impl Counters {
    /// Reads what `virsh domstats` prints: lines like `block.0.rd.bytes=123`.
    fn read(text: &str) -> Self {
        let mut counters = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.trim().split_once('=') else {
                continue;
            };
            let Ok(value) = value.parse::<u64>() else {
                continue;
            };
            let index = match key {
                "state.state" => {
                    counters.state = Some(value);
                    continue;
                }
                "vcpu.current" => {
                    counters.cpus = Some(value).filter(|cpus| *cpus > 0);
                    continue;
                }
                "cpu.time" => {
                    counters.cpu_ns = Some(value);
                    continue;
                }
                _ if key.starts_with("block.") && key.ends_with(".rd.bytes") => 0,
                _ if key.starts_with("block.") && key.ends_with(".wr.bytes") => 1,
                // For our kind of network card these are as the VM sees them.
                _ if key.starts_with("net.") && key.ends_with(".rx.bytes") => 2,
                _ if key.starts_with("net.") && key.ends_with(".tx.bytes") => 3,
                _ => continue,
            };
            counters.bytes[index] = Some(counters.bytes[index].unwrap_or(0).saturating_add(value));
        }
        counters
    }
}

fn state_name(state: u64) -> &'static str {
    match state {
        1 => "running",
        3 => "paused",
        4 => "shutting down",
        5 => "shut off",
        6 => "crashed",
        _ => "other",
    }
}

/// Reads the output of `grep`: lines like `/proc/meminfo:MemTotal: 123 kB`.
fn read_memory_and_stall(output: &str, values: &mut Values) {
    let (mut total, mut available) = (None, None);
    for line in output.lines() {
        let Some((file, text)) = line.split_once(':') else {
            continue;
        };
        let mut words = text.split_whitespace();
        match (file, words.next()) {
            ("/proc/meminfo", Some(name)) => {
                let kib = words.next().and_then(|word| word.parse::<u64>().ok());
                match name {
                    "MemTotal:" => total = kib,
                    "MemAvailable:" => available = kib,
                    _ => {}
                }
            }
            // How much of the last 10 seconds something had to wait.
            (_, Some("some")) => {
                let index = match file {
                    "/proc/pressure/cpu" => 0,
                    "/proc/pressure/memory" => 1,
                    "/proc/pressure/io" => 2,
                    _ => continue,
                };
                values[FIRST_STALL + index] = words
                    .find_map(|word| word.strip_prefix("avg10="))
                    .and_then(|number| number.parse().ok())
                    // The VM could also say `NaN`.
                    .filter(|number: &f64| number.is_finite());
            }
            _ => {}
        }
    }
    values[MEMORY_TOTAL] = total.map(|kib| (kib / 1024) as f64);
    values[MEMORY_USED] = total
        .zip(available)
        .map(|(total, available)| (total.saturating_sub(available) / 1024) as f64);
}

/// One line of `/proc/<pid>/stat`.
struct Stat {
    /// Number and start time: a number alone can be used again.
    id: (u64, u64),
    name: String,
    ticks: u64,
    pages: u64,
}

impl Stat {
    fn read(line: &str) -> Option<Self> {
        // `12 (a name) S 1 ...`. The name can hold spaces and brackets.
        let (pid, rest) = line.split_once(" (")?;
        let (name, rest) = rest.rsplit_once(") ")?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
        Some(Self {
            id: (pid.parse().ok()?, number(19)?),
            // It goes to a terminal, so nothing that could steer one.
            name: name.chars().filter(|c| !c.is_control()).take(30).collect(),
            ticks: number(11)?.saturating_add(number(12)?),
            pages: number(21)?,
        })
    }
}

#[derive(Clone)]
struct Program {
    name: String,
    cpu_percent: Option<f64>,
    memory_mb: u64,
}

impl Program {
    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "cpu_percent": self.cpu_percent.map(round),
            "memory_mb": self.memory_mb,
        })
    }
}

fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// The average of each value, over the samples that have it.
fn average(samples: &[Values]) -> Values {
    std::array::from_fn(|index| {
        let found: Vec<f64> = samples.iter().filter_map(|values| values[index]).collect();
        (!found.is_empty()).then(|| found.iter().sum::<f64>() / found.len() as f64)
    })
}

/// Adds one line to the file of that day, and deletes days that are too old.
fn save_minute(time: u64, values: &Values) -> Result<()> {
    let mut line = utc(time);
    for value in values {
        line.push(',');
        if let Some(value) = value {
            let _ = write!(line, "{}", round(*value));
        }
    }
    line.push('\n');

    fs::create_dir_all(HISTORY).with_context(|| format!("cannot make {HISTORY}"))?;
    let path = day_file(time);
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .with_context(|| format!("cannot write {path}"))?;

    let oldest = day_file(time.saturating_sub((KEEP_DAYS - 1) * 86400));
    for entry in fs::read_dir(HISTORY)?.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|end| end == "csv") && path.as_path() < Path::new(&oldest) {
            fs::remove_file(&path).with_context(|| format!("cannot delete {}", path.display()))?;
        }
    }
    Ok(())
}

fn day_file(time: u64) -> String {
    let time = utc(time);
    let day = time.split('T').next().unwrap_or_default();
    format!("{HISTORY}/{day}.csv")
}

/// Seconds since 1970 as `2026-12-31T23:59:59Z`.
pub fn utc(time: u64) -> String {
    // The usual way from a day number to a date, counting years from March.
    let days = time / 86400 + 719_468;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    let year = year_of_era + days / 146_097 * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time % 86400 / 3600,
        time % 3600 / 60,
        time % 60
    )
}

pub fn show(csv: bool) -> Result<()> {
    print!("{}", answer(csv)?);
    Ok(())
}

/// What `vms stats` says. Apart from printing, so the service can send it into the VM.
pub fn answer(csv: bool) -> Result<String> {
    let now = UNIX_EPOCH.elapsed()?.as_secs();
    let rows = last_hour(now)?;
    if csv {
        let mut text = format!("time,{}\n", NAMES.join(","));
        for row in rows {
            text.push_str(&row);
            text.push('\n');
        }
        return Ok(text);
    }

    let mut text = newest(now)?;
    text.push_str("\nLast hour, one line per minute (times are UTC):\n");
    if rows.is_empty() {
        text.push_str("  nothing yet\n");
        return Ok(text);
    }
    text.push_str(
        "  time   CPU%  memory MB  disk read/write KiB/s  network in/out KiB/s  \
         stall CPU/memory/disk %\n",
    );
    for row in rows {
        let mut fields = row.split(',');
        let time = fields
            .next()
            .and_then(|time| time.get(11..16))
            .unwrap_or("?");
        let mut values = fields.map(|field| if field.is_empty() { "-" } else { field });
        let mut next = || values.next().unwrap_or("-");
        let [cpu, used, _total, read, write, into, out] = std::array::from_fn(|_| next());
        let [stall_cpu, stall_memory, stall_disk] = std::array::from_fn(|_| next());
        let disk = format!("{read} / {write}");
        let network = format!("{into} / {out}");
        let _ = writeln!(
            text,
            "  {time}  {cpu:>4}  {used:>9}  {disk:>21}  {network:>20}  \
             {stall_cpu} / {stall_memory} / {stall_disk}"
        );
    }
    Ok(text)
}

/// The minute lines of the last hour, oldest first.
fn last_hour(now: u64) -> Result<Vec<String>> {
    let since = now.saturating_sub(3600);
    let mut files = vec![day_file(since), day_file(now)];
    files.dedup();

    let (since, until) = (utc(since), utc(now));
    let mut rows = Vec::new();
    for file in files {
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("cannot read {file}")),
        };
        rows.extend(
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|row| {
                    // A power cut can leave a line that is not whole.
                    let mut fields = row.split(',');
                    let time = fields.next().unwrap_or_default();
                    fields.count() == NAMES.len() && *time >= *since && *time <= *until
                })
                .map(str::to_owned),
        );
    }
    Ok(rows)
}

/// The newest values, for people.
fn newest(now: u64) -> Result<String> {
    let text = match fs::read_to_string(NOW) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok("Now: nothing yet. Does the service run?\n".into());
        }
        Err(error) => return Err(error).with_context(|| format!("cannot read {NOW}")),
    };
    let stats: Value =
        serde_json::from_str(&text).with_context(|| format!("{NOW} is not valid"))?;
    let time = stats["time"].as_str().unwrap_or_default();
    // Older than a few rounds: the job is not writing any more.
    if *time < *utc(now.saturating_sub(30)) {
        return Ok(format!(
            "Now: nothing new since {time}. Does the service run?\n"
        ));
    }

    let value = |value: &Value| match value.as_f64() {
        Some(number) => number.to_string(),
        None => "-".into(),
    };
    let [
        cpu,
        used,
        total,
        read,
        write,
        into,
        out,
        stall_cpu,
        stall_memory,
        stall_disk,
    ] = NAMES.map(|name| value(&stats[name]));
    let mut text = format!(
        "Now ({} UTC), the VM is {}\n\
         \x20 CPU      {cpu} %\n\
         \x20 Memory   {used} of {total} MB used\n\
         \x20 Disk     read {read} KiB/s, write {write} KiB/s\n\
         \x20 Network  in {into} KiB/s, out {out} KiB/s\n\
         \x20 Stall    CPU {stall_cpu} %, memory {stall_memory} %, disk {stall_disk} %\n",
        time.get(11..19).unwrap_or("?"),
        stats["vm"].as_str().unwrap_or("unknown"),
    );
    for (field, title) in [
        ("programs_by_cpu", "Most CPU"),
        ("programs_by_memory", "Most memory"),
    ] {
        let Some(programs) = stats[field].as_array().filter(|list| !list.is_empty()) else {
            continue;
        };
        let _ = writeln!(text, "{title}:");
        for program in programs {
            let _ = writeln!(
                text,
                "  {:<30} {:>5} % CPU  {:>6} MB",
                program["name"].as_str().unwrap_or("?"),
                value(&program["cpu_percent"]),
                value(&program["memory_mb"]),
            );
        }
    }
    Ok(text)
}
