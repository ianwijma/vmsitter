// The ones from std end the whole program when nobody reads any more, as with
// `vms status | head`. A command that changes something must finish its work.
// Declared before the modules, so these are the ones they all use.
macro_rules! print {
    ($($args:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stdout(), $($args)*);
    }};
}
macro_rules! println {
    ($($args:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($args)*);
    }};
}
macro_rules! eprintln {
    ($($args:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($args)*);
    }};
}

mod check;
mod cli;
mod control;
mod crashes;
mod create;
mod desktop;
mod disk;
mod gate;
mod guard;
mod inside;
mod install_host;
mod installer;
#[allow(dead_code)] // for later threads
mod lock;
mod progress;
mod role;
#[allow(dead_code)] // for later threads
mod run;
mod screen;
mod service;
#[allow(dead_code)] // for later threads
mod settings;
mod setup;
mod snapshots;
mod ssh;
mod stats;
mod status;
mod update;
mod wipe;

fn main() -> std::process::ExitCode {
    match cli::main() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) if error.is::<create::RestartNeeded>() => {
            println!("\n{error}");
            std::process::ExitCode::from(create::RestartNeeded::EXIT_CODE)
        }
        Err(error) => {
            eprintln!("vms: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
