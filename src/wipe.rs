//! `vms wipe`.

use anyhow::Result;

use crate::cli::not_built;

pub fn wipe(_confirm: Option<&str>) -> Result<()> {
    not_built("vms wipe")
}
