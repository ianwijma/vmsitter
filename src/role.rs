//! Are we on the host, or inside the VM that vmsitter made?

use std::fs;

/// The product name the host gives the virtual hardware of its VM.
pub const VM_PRODUCT_NAME: &str = "vmsitter VM";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Guest,
}

impl Role {
    /// Any other machine is a host, also a VM that vmsitter did not make.
    pub fn current() -> Self {
        match fs::read_to_string("/sys/class/dmi/id/product_name") {
            Ok(name) if name.trim() == VM_PRODUCT_NAME => Self::Guest,
            _ => Self::Host,
        }
    }
}
