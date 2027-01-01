//! `vms ssh`.

use anyhow::Result;

use crate::cli::not_built;

pub fn ssh() -> Result<()> {
    not_built("vms ssh")
}
