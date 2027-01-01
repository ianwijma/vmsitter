//! `vms check`.

use anyhow::Result;

use crate::cli::not_built;

pub fn check() -> Result<()> {
    not_built("vms check")
}
