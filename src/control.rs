//! Start, stop and leave the VM alone.

use anyhow::Result;

use crate::cli::not_built;

pub fn start() -> Result<()> {
    not_built("vms start")
}

pub fn stop() -> Result<()> {
    not_built("vms stop")
}

pub fn restart() -> Result<()> {
    not_built("vms restart")
}

pub fn disable() -> Result<()> {
    not_built("vms disable")
}

pub fn enable() -> Result<()> {
    not_built("vms enable")
}
