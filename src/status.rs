//! `vms status`.

use anyhow::Result;

use crate::cli::not_built;

pub fn status() -> Result<()> {
    not_built("vms status")
}
