//! The two commands that work inside the VM. They ask the host.

use anyhow::Result;

use crate::cli::not_built;

pub fn snapshot(_reason: Option<&str>) -> Result<()> {
    not_built("vms snapshot inside the VM")
}

pub fn stats(_csv: bool) -> Result<()> {
    not_built("vms stats inside the VM")
}
