//! The commands. Each one calls one function in its own file.

use anyhow::{Result, bail};
use clap::{CommandFactory, Parser, Subcommand};

use crate::role::Role;
use crate::{
    check, control, crashes, inside, installer, screen, service, setup, snapshots, ssh, stats,
    status, update, wipe,
};

// `VMSITTER_VERSION=0.1.1 cargo build` names a build, to try `vms update` with.
const VERSION: &str = match option_env!("VMSITTER_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(name = "vms", bin_name = "vms", version = VERSION, about = "Guards one VM")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// What is missing on this machine
    Check,
    /// Install everything: shows the plan, asks, then does it
    Setup {
        /// Do not ask anything
        #[arg(long)]
        yes: bool,
    },
    /// Install this machine from the stick, step by step
    Install {
        /// Walk through the steps and only print the result
        #[arg(long = "try")]
        only_try: bool,
        /// Where the stick is mounted. Repeat for more drives with an ssh-keys folder.
        /// settings.toml is only read from the first
        #[arg(long, value_name = "FOLDER", default_value = "/media/vmsitter")]
        stick: Vec<std::path::PathBuf>,
    },
    /// Log in to the VM, over the direct line
    Ssh,
    /// Running, healthy, addresses, what needs attention
    Status,
    /// Start the VM
    Start,
    /// Stop the VM. It stays off until `start`
    Stop,
    /// Restart the VM
    Restart,
    /// Save a picture of the VM's screen
    Screen,
    /// Leave the VM alone until `enable`. The VM keeps running
    Disable,
    /// Look after the VM again
    Enable,
    /// Get the new version
    Update,
    /// Go back to the old version
    Rollback,
    /// Past crashes, or the evidence for one
    Crashes { number: Option<u64> },
    /// Now and the last hour
    Stats {
        /// Print as CSV
        #[arg(long)]
        csv: bool,
    },
    /// List the snapshots
    Snapshots,
    /// Make a snapshot
    Snapshot { reason: Option<String> },
    /// Put a snapshot back
    Restore { number: u64 },
    /// Delete a snapshot
    Delete { number: u64 },
    /// Show what a wipe would lose, and a code. With the code: wipe
    Wipe {
        /// The code from `vms wipe`, valid for 5 minutes
        #[arg(long, value_name = "CODE")]
        confirm: Option<String>,
    },
    /// Run the service (the start file does this)
    #[command(hide = true)]
    Service,
}

pub fn main() -> Result<()> {
    let Some(command) = Cli::parse().command else {
        Cli::command().print_help()?;
        return Ok(());
    };

    if Role::current() == Role::Guest {
        return match command {
            Command::Snapshot { reason } => inside::snapshot(reason.as_deref()),
            Command::Stats { csv } => inside::stats(csv),
            _ => bail!("inside the VM only `vms snapshot` and `vms stats` work"),
        };
    }

    match command {
        Command::Check => check::check(),
        Command::Setup { yes } => setup::setup(yes),
        Command::Install { only_try, stick } => installer::install(only_try, &stick),
        Command::Ssh => ssh::ssh(),
        Command::Status => status::status(),
        Command::Start => control::start(),
        Command::Stop => control::stop(),
        Command::Restart => control::restart(),
        Command::Screen => screen::screen(),
        Command::Disable => control::disable(),
        Command::Enable => control::enable(),
        Command::Update => update::update(),
        Command::Rollback => update::rollback(),
        Command::Crashes { number } => crashes::crashes(number),
        Command::Stats { csv } => stats::show(csv),
        Command::Snapshots => snapshots::list(),
        Command::Snapshot { reason } => snapshots::create(reason.as_deref()),
        Command::Restore { number } => snapshots::restore(number),
        Command::Delete { number } => snapshots::delete(number),
        Command::Wipe { confirm } => wipe::wipe(confirm.as_deref()),
        Command::Service => service::service(),
    }
}
