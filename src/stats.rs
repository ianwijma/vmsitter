//! Collect stats in the service, and show them.

use anyhow::Result;

use crate::cli::not_built;

/// The job in the service.
pub fn run() {}

pub fn show(_csv: bool) -> Result<()> {
    not_built("vms stats")
}
