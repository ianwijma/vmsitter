//! `vms setup`: prepare the host, prepare the disk, make the VM.

use anyhow::Result;

use crate::settings::Settings;
use crate::{create, disk};

pub fn setup(yes: bool) -> Result<()> {
    let mut settings = Settings::load()?;
    prepare_host(&mut settings, yes)?;
    disk::prepare(&settings)?;
    create::make_vm(&settings)
}

/// A part that is not built yet says so and does not fail.
fn prepare_host(_settings: &mut Settings, _yes: bool) -> Result<()> {
    println!("prepare the host: not built yet");
    Ok(())
}
