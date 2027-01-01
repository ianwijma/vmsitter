//! `vms update` and `vms rollback`.

use anyhow::Result;

use crate::cli::not_built;

pub fn update() -> Result<()> {
    not_built("vms update")
}

pub fn rollback() -> Result<()> {
    not_built("vms rollback")
}
