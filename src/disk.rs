//! The volume group, the pool and the VM's disk.

use anyhow::Result;

use crate::settings::Settings;

pub fn prepare(_settings: &Settings) -> Result<()> {
    println!("prepare the disk: not built yet");
    Ok(())
}
