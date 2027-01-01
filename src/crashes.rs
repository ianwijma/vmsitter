//! `vms crashes`.

use anyhow::Result;

use crate::cli::not_built;

pub fn crashes(_number: Option<u64>) -> Result<()> {
    not_built("vms crashes")
}
