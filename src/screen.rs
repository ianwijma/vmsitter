//! `vms screen`.

use std::time::Duration;

use anyhow::Result;

use crate::control::{VM, virsh};

/// libvirt names the file, and gives it the ending that fits the kind of picture.
pub fn screen() -> Result<()> {
    println!("Taking a picture of the screen, into this folder...");
    let said = virsh(&["screenshot", VM], Duration::from_secs(30))?;
    println!("{}", said.trim());
    Ok(())
}
