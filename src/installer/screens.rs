//! The steps, one question at a time. Made for the Linux console: 16 colours, few
//! characters, 80 columns and 25 lines.

use std::io::{self, Write};

use anyhow::{Result, bail};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use super::{
    Answers, GB, KeysFrom, Stick, TOOLS, Target, address, check_network, check_password, describe,
    github_keys, key_name, public_key, size, spaces, vm_bytes,
};

const WIDTH: usize = 66;
const MARGIN: &str = "  ";

const PLAIN: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
// Light grey. The dark grey (90) is hard to read on the console.
const SOFT: &str = "\x1b[37m";
const BLUE: &str = "\x1b[94m";
const WARN: &str = "\x1b[1;93m";
const HERE: &str = "\x1b[44;1;97m";

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Name,
    Network,
    Disk,
    Space,
    Keys,
    Password,
    Tools,
    Check,
}

impl Step {
    /// Disk and SSH keys are not always asked, so they share a number.
    fn number(self) -> u8 {
        match self {
            Step::Name => 1,
            Step::Network => 2,
            Step::Disk | Step::Space => 3,
            Step::Keys | Step::Password => 4,
            Step::Tools => 5,
            Step::Check => 6,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Step::Name => "Name",
            Step::Network => "Network",
            Step::Disk => "Disk",
            Step::Space => "Space",
            Step::Keys => "SSH keys",
            Step::Password => "Password",
            Step::Tools => "Tools",
            Step::Check => "Check",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Step::Name | Step::Keys => "Enter: next  ·  Esc: back",
            Step::Network | Step::Password => "Up and down: move  ·  Enter: next  ·  Esc: back",
            Step::Disk | Step::Space => "Arrows: choose  ·  Enter: next  ·  Esc: back",
            Step::Tools => "Space bar: on or off  ·  Enter: next  ·  Esc: back",
            Step::Check => "Left and right: choose  ·  Enter: press  ·  Esc: back",
        }
    }
}

enum Move {
    Stay,
    Next,
    Back,
}

/// Where the cursor is, and what is wrong. Fresh on every step.
#[derive(Default)]
struct Cursor {
    at: usize,
    error: String,
    /// The password, typed a second time.
    again: String,
}

/// Puts the terminal back as it was.
struct Raw;

impl Raw {
    fn on() -> Result<Self> {
        terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // Nothing to do about an error here.
        let _ = terminal::disable_raw_mode();
        print!("{PLAIN}\x1b[2J\x1b[H\x1b[?25h");
        let _ = io::stdout().flush();
    }
}

/// Goes through the steps until "Erase and install".
pub fn walk(stick: &Stick, targets: &[Target]) -> Result<Answers> {
    let mut answers = Answers::new(stick, targets)?;
    let steps: Vec<Step> = [
        Step::Name,
        Step::Network,
        Step::Disk,
        Step::Space,
        Step::Keys,
        Step::Password,
        Step::Tools,
        Step::Check,
    ]
    .into_iter()
    .filter(|&step| match step {
        Step::Disk => targets.len() > 1,
        Step::Keys => stick.keys.is_empty(),
        _ => true,
    })
    .collect();

    let _raw = Raw::on()?;
    let mut at = 0;
    let mut cursor = enter(steps[at], &mut answers, targets);
    loop {
        let step = steps[at];
        draw(step, &cursor, &answers, stick, targets)?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            bail!("stopped. Nothing was changed");
        }
        let next = if key.code == KeyCode::Esc {
            // A password that was not typed twice could hold a typo.
            if step == Step::Password && answers.password != cursor.again {
                answers.password.clear();
            }
            Move::Back
        } else {
            handle(step, key, &mut cursor, &mut answers, stick, targets)?
        };
        match next {
            Move::Stay => continue,
            Move::Next if step == Step::Check => return Ok(answers),
            Move::Next => at += 1,
            Move::Back => at = at.saturating_sub(1),
        }
        cursor = enter(steps[at], &mut answers, targets);
    }
}

/// Where the cursor starts on a step.
fn enter(step: Step, answers: &mut Answers, targets: &[Target]) -> Cursor {
    let mut cursor = Cursor::default();
    match step {
        Step::Network => cursor.at = usize::from(answers.fixed),
        Step::Disk => cursor.at = answers.disk,
        Step::Space => {
            let choices = spaces(targets[answers.disk].disk.size);
            // The chosen size may not fit on the disk that is chosen now.
            if !choices.iter().any(|&(gb, _)| gb == answers.host_gb) {
                answers.host_gb = choices
                    .iter()
                    .map(|&(gb, _)| gb)
                    .filter(|&gb| gb <= 32)
                    .max()
                    .unwrap_or(choices[0].0);
            }
        }
        Step::Password => cursor.again = answers.password.clone(),
        // Always on "Back", so that pressing Enter again and again erases nothing.
        Step::Name | Step::Keys | Step::Tools | Step::Check => {}
    }
    cursor
}

/// Typing in a field. Only the characters of a US keyboard.
fn edit(value: &mut String, key: KeyEvent, longest: usize) {
    match key.code {
        KeyCode::Backspace => {
            value.pop();
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => value.clear(),
        KeyCode::Char(c) if (c == ' ' || c.is_ascii_graphic()) && value.len() < longest => {
            value.push(c);
        }
        _ => {}
    }
}

fn handle(
    step: Step,
    key: KeyEvent,
    cursor: &mut Cursor,
    answers: &mut Answers,
    stick: &Stick,
    targets: &[Target],
) -> Result<Move> {
    cursor.error.clear();
    let up = matches!(key.code, KeyCode::Up | KeyCode::BackTab);
    let down = matches!(key.code, KeyCode::Down | KeyCode::Tab);
    let enter = key.code == KeyCode::Enter;
    match step {
        Step::Name => {
            if !enter {
                edit(&mut answers.host_name, key, 63);
            } else if let Err(error) = answers.check_names() {
                cursor.error = error.to_string();
            } else {
                return Ok(Move::Next);
            }
        }
        Step::Network => return Ok(network(key, cursor, answers)),
        Step::Disk | Step::Space => {
            let choices = spaces(targets[answers.disk].disk.size);
            let (count, at) = if step == Step::Disk {
                (targets.len(), answers.disk)
            } else {
                let at = choices.iter().position(|&(gb, _)| gb == answers.host_gb);
                (choices.len(), at.unwrap_or(0))
            };
            let at = if up || key.code == KeyCode::Left {
                at.saturating_sub(1)
            } else if down || key.code == KeyCode::Right {
                (at + 1).min(count - 1)
            } else {
                at
            };
            if step == Step::Disk {
                answers.disk = at;
            } else {
                answers.host_gb = choices[at].0;
            }
            if enter {
                return Ok(Move::Next);
            }
        }
        Step::Keys => {
            if !enter {
                let before = answers.typed_keys.clone();
                edit(&mut answers.typed_keys, key, 2000);
                // What was found belongs to what was typed before.
                if before != answers.typed_keys {
                    answers.keys.clear();
                }
            } else if !answers.keys.is_empty() {
                return Ok(Move::Next);
            } else if let Err(error) = find_keys(cursor, answers, stick, targets) {
                cursor.error = error.to_string();
            }
        }
        Step::Password => {
            if up {
                cursor.at = 0;
            } else if down {
                cursor.at = usize::from(!answers.password.is_empty());
            } else if !enter {
                let field = if cursor.at == 0 {
                    &mut answers.password
                } else {
                    &mut cursor.again
                };
                edit(field, key, 128);
            } else if let Err(error) = check_password(&answers.password) {
                cursor.error = error.to_string();
            } else if answers.password.is_empty() {
                return Ok(Move::Next);
            } else if cursor.at == 0 && answers.password != cursor.again {
                cursor.at = 1;
                cursor.again.clear();
            } else if answers.password != cursor.again {
                cursor.error = "The two are not the same. Type it again.".into();
                answers.password.clear();
                cursor.again.clear();
                cursor.at = 0;
            } else {
                return Ok(Move::Next);
            }
        }
        Step::Tools => {
            // Two columns of six.
            let half = TOOLS.len() / 2;
            match key.code {
                KeyCode::Up => cursor.at = cursor.at.saturating_sub(1),
                KeyCode::Down => cursor.at = (cursor.at + 1).min(TOOLS.len() - 1),
                KeyCode::Left if cursor.at >= half => cursor.at -= half,
                KeyCode::Right if cursor.at < half => cursor.at += half,
                KeyCode::Char(' ') => answers.tools[cursor.at] = !answers.tools[cursor.at],
                KeyCode::Enter => return Ok(Move::Next),
                _ => {}
            }
        }
        Step::Check => match key.code {
            KeyCode::Left => cursor.at = 0,
            KeyCode::Right => cursor.at = 1,
            KeyCode::Tab | KeyCode::BackTab => cursor.at = 1 - cursor.at,
            KeyCode::Enter if cursor.at == 0 => return Ok(Move::Back),
            KeyCode::Enter => return Ok(Move::Next),
            _ => {}
        },
    }
    Ok(Move::Stay)
}

/// Rows 0 and 1 are the choice, 2 to 5 the fields of fixed addresses.
fn network(key: KeyEvent, cursor: &mut Cursor, answers: &mut Answers) -> Move {
    let last = if answers.fixed { 5 } else { 1 };
    let before = cursor.at;
    match key.code {
        KeyCode::Up | KeyCode::BackTab => cursor.at = cursor.at.saturating_sub(1),
        KeyCode::Down | KeyCode::Tab => cursor.at = (cursor.at + 1).min(last),
        _ => {}
    }
    if cursor.at != before {
        fill_in(answers);
        if cursor.at < 2 {
            answers.fixed = cursor.at == 1;
        }
        return Move::Stay;
    }
    let field = match cursor.at {
        2 => Some(&mut answers.host_address),
        3 => Some(&mut answers.vm_address),
        4 => Some(&mut answers.gateway),
        5 => Some(&mut answers.dns),
        _ => None,
    };
    if key.code != KeyCode::Enter {
        if let Some(field) = field {
            edit(field, key, 18);
        }
        return Move::Stay;
    }
    if !answers.fixed {
        return Move::Next;
    }
    fill_in(answers);
    if cursor.at < 5 {
        cursor.at = (cursor.at + 1).max(2);
        return Move::Stay;
    }
    match check_network(
        &answers.host_address,
        &answers.vm_address,
        &answers.gateway,
        &answers.dns,
    ) {
        Ok(()) => Move::Next,
        Err(error) => {
            cursor.error = format!("{error:#}");
            Move::Stay
        }
    }
}

/// What can be guessed from the host's address: `/24`, the gateway and the DNS.
fn fill_in(answers: &mut Answers) {
    for value in [&mut answers.host_address, &mut answers.vm_address] {
        if value.parse::<std::net::Ipv4Addr>().is_ok() {
            value.push_str("/24");
        }
    }
    if answers.gateway.is_empty()
        && let Ok((ip, mask)) = address(&answers.host_address)
    {
        answers.gateway = std::net::Ipv4Addr::from((u32::from(ip) & mask) + 1).to_string();
    }
    if answers.dns.is_empty() {
        answers.dns = answers.gateway.clone();
    }
}

/// A public key that was typed, or the keys of a GitHub name.
fn find_keys(
    cursor: &mut Cursor,
    answers: &mut Answers,
    stick: &Stick,
    targets: &[Target],
) -> Result<()> {
    let typed = answers.typed_keys.trim().to_string();
    if typed.is_empty() {
        bail!("Type your GitHub name, or a whole public key");
    }
    if typed.contains(' ') || typed.contains("PRIVATE") {
        answers.keys = vec![public_key(&typed).map_err(anyhow::Error::msg)?];
        answers.keys_from = KeysFrom::Typed;
    } else {
        cursor.error = "Asking GitHub...".into();
        draw(Step::Keys, cursor, answers, stick, targets)?;
        cursor.error.clear();
        answers.keys = github_keys(&typed)?;
        answers.keys_from = KeysFrom::Github;
    }
    Ok(())
}

// Drawing.

/// The lines of one screen.
#[derive(Default)]
struct Screen(Vec<String>);

impl Screen {
    fn blank(&mut self) {
        self.0.push(String::new());
    }

    /// A line of one colour, cut off at the right.
    fn text(&mut self, style: &str, text: &str) {
        self.0.push(format!("{style}{}{PLAIN}", cut(text, WIDTH)));
    }

    /// A long text over more lines.
    fn wrap(&mut self, style: &str, text: &str) {
        let mut line = String::new();
        for word in text.split_whitespace() {
            if !line.is_empty() && line.len() + word.len() >= WIDTH {
                self.text(style, &line);
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line += word;
        }
        self.text(style, &line);
    }

    fn rule(&mut self) {
        self.text(SOFT, &"─".repeat(WIDTH));
    }

    /// A choice in a list, with a mark such as `(o)`.
    fn choice(&mut self, here: bool, mark: &str, on: bool, text: &str) {
        let text = cut(text, WIDTH - 5);
        if here {
            let pad = WIDTH - 5 - text.chars().count();
            self.0
                .push(format!("{HERE} {mark} {text}{}{PLAIN}", " ".repeat(pad)));
        } else {
            let colour = if on { BLUE } else { SOFT };
            self.0.push(format!(" {colour}{mark}{PLAIN} {text}"));
        }
    }

    /// A field to type in. Shows the end of a long value.
    fn field(&mut self, here: bool, label: &str, value: &str) {
        let room = WIDTH - 16;
        let skip = value.chars().count().saturating_sub(room - 1);
        let value: String = value.chars().skip(skip).collect();
        let cursor = if here { "_" } else { "" };
        let style = if here { HERE } else { BOLD };
        let shown = format!("{value}{cursor}");
        self.0.push(format!(
            "{SOFT}{label:<14}{PLAIN}{style} {shown:<room$} {PLAIN}"
        ));
    }

    /// A line of the summary.
    fn answer(&mut self, label: &str, value: &str) {
        self.0.push(format!(
            "{SOFT}{label:<12}{PLAIN}{}",
            cut(value, WIDTH - 12)
        ));
    }
}

fn cut(text: &str, width: usize) -> String {
    text.chars().take(width).collect()
}

fn draw(
    step: Step,
    cursor: &Cursor,
    answers: &Answers,
    stick: &Stick,
    targets: &[Target],
) -> Result<()> {
    let mut screen = Screen::default();
    let right = format!("Step {} of 6: {}", step.number(), step.title());
    let gap = WIDTH.saturating_sub("Install vmsitter".len() + right.len());
    screen.0.push(format!(
        "{BOLD}Install vmsitter{PLAIN}{}{SOFT}Step {} of 6: {BLUE}{}{PLAIN}",
        " ".repeat(gap),
        step.number(),
        step.title()
    ));
    screen.rule();
    screen.blank();
    body(&mut screen, step, cursor, answers, targets);

    // What the owner has to know about the stick. Not on the last step, which is
    // full enough already.
    if matches!(step, Step::Name | Step::Keys) && !stick.warnings.is_empty() {
        screen.blank();
        for warning in stick.warnings.iter().take(2) {
            screen.wrap(WARN, warning);
        }
        if let more @ 1.. = stick.warnings.len().saturating_sub(2) {
            screen.text(WARN, &format!("And {more} more like this."));
        }
    }
    if !cursor.error.is_empty() {
        screen.blank();
        screen.wrap(WARN, &cursor.error);
    }
    screen.blank();
    screen.rule();
    screen.text(SOFT, step.hint());

    let mut out = io::stdout().lock();
    write!(out, "{PLAIN}\x1b[?25l\x1b[2J\x1b[H")?;
    for line in screen.0 {
        write!(out, "{MARGIN}{line}\r\n")?;
    }
    out.flush()?;
    Ok(())
}

fn body(screen: &mut Screen, step: Step, cursor: &Cursor, answers: &Answers, targets: &[Target]) {
    let target = &targets[answers.disk];
    match step {
        Step::Name => {
            screen.text(BOLD, "What is the name of this machine?");
            screen.blank();
            screen.field(true, "Name", &answers.host_name);
            screen.blank();
            screen.text(
                SOFT,
                &format!("The VM gets the name {}.", answers.vm_name()),
            );
        }
        Step::Network => {
            screen.text(BOLD, "How do the host and the VM get their address?");
            screen.blank();
            let mark = |on| if on { "(o)" } else { "( )" };
            screen.choice(
                cursor.at == 0,
                mark(!answers.fixed),
                !answers.fixed,
                "Automatic, from your router",
            );
            screen.choice(
                cursor.at == 1,
                mark(answers.fixed),
                answers.fixed,
                "Two fixed addresses",
            );
            if answers.fixed {
                screen.blank();
                screen.field(cursor.at == 2, "Host", &answers.host_address);
                screen.field(cursor.at == 3, "VM", &answers.vm_address);
                screen.field(cursor.at == 4, "Gateway", &answers.gateway);
                screen.field(cursor.at == 5, "DNS", &answers.dns);
                screen.text(
                    SOFT,
                    "For example 192.168.1.10. /24 is added when left out.",
                );
            }
        }
        Step::Disk => {
            screen.text(BOLD, "Which disk?");
            screen.text(SOFT, "Everything on it is erased.");
            screen.blank();
            for (number, target) in targets.iter().enumerate() {
                let on = number == answers.disk;
                let mark = if on { "(o)" } else { "( )" };
                screen.choice(on, mark, on, &describe(&target.disk));
                // Not dimmed: it helps to pick the right one.
                screen.text(PLAIN, &format!("     {}", target.holds));
            }
        }
        Step::Space => {
            screen.text(BOLD, "How much disk does the host keep?");
            let all = size(target.disk.size);
            screen.text(SOFT, &format!("The VM gets the rest of your {all}."));
            screen.blank();
            for (gb, word) in spaces(target.disk.size) {
                let on = gb == answers.host_gb;
                let mark = if on { "(o)" } else { "( )" };
                let vm = format!("{} GB for the VM", vm_bytes(target.disk.size, gb) / GB);
                let host = format!("{gb} GB");
                let text = format!("{host:<10}{word:<20}{vm:>31}");
                screen.choice(on, mark, on, &text);
            }
        }
        Step::Keys => {
            screen.text(BOLD, "Who may log in over SSH?");
            screen.text(
                SOFT,
                "There are no keys on the stick. Type your GitHub name,",
            );
            screen.text(SOFT, "or a whole public key.");
            screen.blank();
            screen.field(true, "Name or key", &answers.typed_keys);
            if !answers.keys.is_empty() {
                screen.blank();
                let found = match answers.keys.len() {
                    1 => "Found 1 key. Enter: use it".to_string(),
                    count => format!("Found {count} keys. Enter: use them"),
                };
                screen.text(BOLD, &found);
                for key in answers.keys.iter().take(4) {
                    let kind = key.split(' ').next().unwrap_or("");
                    let blob = key.split(' ').nth(1).unwrap_or("");
                    let end = &blob[blob.len().saturating_sub(12)..];
                    screen.text(SOFT, &format!("{kind}  ...{end}"));
                }
            } else {
                screen.blank();
                screen.text(
                    SOFT,
                    "No internet? Type a key here, or put your .pub file in",
                );
                screen.text(SOFT, "ssh-keys on the stick and start again.");
            }
        }
        Step::Password => {
            screen.text(BOLD, "A password for logging in with the keyboard?");
            screen.text(SOFT, "Leave it empty for no login with the keyboard.");
            screen.blank();
            let stars = |value: &str| "*".repeat(value.len());
            screen.field(cursor.at == 0, "Password", &stars(&answers.password));
            if !answers.password.is_empty() {
                screen.field(cursor.at == 1, "Once more", &stars(&cursor.again));
            }
        }
        Step::Tools => {
            screen.text(BOLD, "Which tools do you want in the VM?");
            screen.blank();
            let half = TOOLS.len() / 2;
            for row in 0..half {
                let mut line = String::new();
                for number in [row, row + half] {
                    let on = answers.tools[number];
                    let mark = if on { "[x]" } else { "[ ]" };
                    let label = TOOLS[number].label;
                    if number == cursor.at {
                        line += &format!("{HERE} {mark} {label:<25}{PLAIN}  ");
                    } else {
                        let colour = if on { BLUE } else { SOFT };
                        line += &format!(" {colour}{mark}{PLAIN} {label:<25}  ");
                    }
                }
                screen.0.push(line);
            }
        }
        Step::Check => check(screen, cursor, answers, target),
    }
}

fn check(screen: &mut Screen, cursor: &Cursor, answers: &Answers, target: &Target) {
    screen.text(BOLD, "Is this right?");
    screen.blank();
    screen.answer(
        "Name",
        &format!(
            "{}, and {} for the VM",
            answers.host_name,
            answers.vm_name()
        ),
    );
    if answers.fixed {
        screen.answer("Network", &format!("host {}", answers.host_address));
        screen.answer("", &format!("VM {}", answers.vm_address));
        screen.answer(
            "",
            &format!("gateway {}, DNS {}", answers.gateway, answers.dns),
        );
    } else {
        screen.answer("Network", "automatic");
    }
    let vm = vm_bytes(target.disk.size, answers.host_gb) / GB;
    screen.answer(
        "Space",
        &format!("{} GB for the host, {vm} GB for the VM", answers.host_gb),
    );
    let count = answers.keys.len();
    let keys = match answers.keys_from {
        KeysFrom::Stick => {
            let names: Vec<String> = answers.keys.iter().map(|key| key_name(key)).collect();
            format!("{count} from the stick: {}", names.join(", "))
        }
        KeysFrom::Github => format!("{count} from GitHub: {}", answers.typed_keys.trim()),
        KeysFrom::Typed => format!("{count} typed here"),
    };
    screen.answer("SSH keys", &keys);
    let password = if answers.password.is_empty() {
        "none, so no login with the keyboard"
    } else {
        "chosen"
    };
    screen.answer("Password", password);
    let chosen = answers.tools.iter().filter(|&&on| on).count();
    screen.answer("Tools", &format!("{chosen} chosen"));
    screen.blank();

    let disk = &target.disk;
    let model = if disk.model.is_empty() {
        "Disk"
    } else {
        &disk.model
    };
    screen.wrap(
        WARN,
        &format!(
            "Will be erased: {model}, {}, {}",
            size(disk.size),
            target.holds
        ),
    );
    screen.text(
        SOFT,
        &format!("That is {}. It cannot be undone.", disk.path),
    );
    screen.blank();
    let (back, go) = if cursor.at == 0 {
        (HERE, BOLD)
    } else {
        (BOLD, HERE)
    };
    screen.0.push(format!(
        "{back}  Back  {PLAIN}    {go}  Erase and install  {PLAIN}"
    ));
}
