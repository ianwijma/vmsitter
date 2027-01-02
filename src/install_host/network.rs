//! The network, on the system of the stick: is there a cable, and internet? Writes to
//! no disk. Only after `check_from_iso`: it sets up the network of the running system.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::run::run;
use crate::settings::Settings;

const SHORT: Duration = Duration::from_secs(30);
/// What has to answer: the packages of the host, later, and Ubuntu.
const ADDRESSES: [&str; 2] = [
    "https://dl-cdn.alpinelinux.org/alpine/MIRRORS.txt",
    "https://releases.ubuntu.com/26.04/SHA256SUMS",
];

/// The wired cards. With a fixed address the first one is the one with the cable.
pub struct Cards(pub Vec<String>);

/// Fails without a cable or without internet.
pub fn check(settings: &Settings) -> Result<Cards> {
    let mut cards = wired()?;
    if cards.is_empty() {
        bail!("there is no wired network card. Wi-Fi is not supported. Nothing was changed");
    }
    // A cable needs a moment after the card is switched on.
    let cable = wait(Duration::from_secs(20), || {
        cards.iter().find(|card| has_cable(card)).cloned()
    });
    let Some(cable) = cable else {
        bail!("no network cable: plug one in. Nothing was changed");
    };
    cards.retain(|card| *card != cable);
    cards.insert(0, cable.clone());

    if let Some(address) = set(&settings.host_address) {
        fixed(settings, &cable, address)
            .context("cannot use the fixed address. Nothing was changed")?;
    }
    if wait(Duration::from_secs(30), default_route).is_none() {
        bail!(
            "no way to the internet: the network gave no address or no router. Is the cable \
             in? Nothing was changed"
        );
    }
    for address in ADDRESSES {
        let get = || {
            run(
                "wget",
                &["-q", "-T", "20", "-O", "/dev/null", address],
                Duration::from_secs(60),
            )
        };
        get().or_else(|_| get()).with_context(|| {
            format!(
                "no internet: cannot get {address}. Check the cable, and the clock of \
                 this machine in the BIOS. Nothing was changed"
            )
        })?;
    }
    Ok(Cards(cards))
}

fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn wired() -> Result<Vec<String>> {
    let mut cards = Vec::new();
    for entry in fs::read_dir("/sys/class/net").context("cannot list the network cards")? {
        let path = entry?.path();
        if path.join("device").exists()
            && !path.join("wireless").exists()
            && !path.join("phy80211").exists()
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            cards.push(name.into_owned());
        }
    }
    cards.sort();
    Ok(cards)
}

fn has_cable(card: &str) -> bool {
    let file = Path::new("/sys/class/net").join(card).join("carrier");
    fs::read_to_string(file).is_ok_and(|carrier| carrier.trim() == "1")
}

fn default_route() -> Option<String> {
    let routes = fs::read_to_string("/proc/net/route").ok()?;
    routes.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let card = fields.next()?;
        (fields.next()? == "00000000").then(|| card.to_string())
    })
}

fn wait<T>(limit: Duration, mut found: impl FnMut() -> Option<T>) -> Option<T> {
    let until = Instant::now() + limit;
    loop {
        let answer = found();
        if answer.is_some() || Instant::now() >= until {
            return answer;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// The fixed address on the running system, so that it is tried before anything is
/// erased.
fn fixed(settings: &Settings, card: &str, address: &str) -> Result<()> {
    let gateway = set(&settings.gateway).context("no gateway")?;
    let dns = set(&settings.dns).unwrap_or(gateway);
    // It would take the address away again.
    let _ = run("killall", &["udhcpc"], SHORT);
    run("ip", &["addr", "flush", "dev", card], SHORT)?;
    run("ip", &["addr", "add", address, "dev", card], SHORT)?;
    run("ip", &["link", "set", card, "up"], SHORT)?;
    run(
        "ip",
        &["route", "replace", "default", "via", gateway, "dev", card],
        SHORT,
    )?;
    fs::write("/etc/resolv.conf", format!("nameserver {dns}\n"))
        .context("cannot write /etc/resolv.conf")
}
