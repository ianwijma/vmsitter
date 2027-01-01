mod check;
mod cli;
mod control;
mod crashes;
mod create;
mod disk;
mod gate;
mod guard;
mod inside;
#[allow(dead_code)] // for later threads
mod lock;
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
            println!("\n{}", create::RestartNeeded);
            std::process::ExitCode::from(create::RestartNeeded::EXIT_CODE)
        }
        Err(error) => {
            eprintln!("vms: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
