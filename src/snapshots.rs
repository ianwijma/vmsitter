//! Snapshots, and the job in the service that makes them and watches the pool.

use anyhow::Result;

use crate::cli::not_built;

/// The job in the service.
pub fn daily() {}

pub fn list() -> Result<()> {
    not_built("vms snapshots")
}

pub fn create(_reason: Option<&str>) -> Result<()> {
    not_built("vms snapshot")
}

pub fn restore(_number: u64) -> Result<()> {
    not_built("vms restore")
}

pub fn delete(_number: u64) -> Result<()> {
    not_built("vms delete")
}
