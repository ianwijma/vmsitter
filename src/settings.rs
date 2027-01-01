//! `/etc/vmsitter/settings.toml`. Everything is optional: setup fills it in.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/etc/vmsitter/settings.toml";

// Unknown keys are ignored, so an older version can still read newer settings.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Name of this machine, for example `otter`.
    pub host_name: Option<String>,
    /// Name of the VM on the network, for example `otter-vm`.
    pub vm_name: Option<String>,
    /// The disk for the VM and its snapshots, for example `/dev/sdb`.
    pub disk: Option<String>,
    /// The owner's public SSH keys.
    pub ssh_keys: Vec<String>,
    /// Memory for the VM, in MiB.
    pub memory_mb: Option<u64>,
    /// How long the VM may be silent before it is reset. 10 when not set.
    pub silent_minutes: Option<u64>,
}

impl Settings {
    /// Reads the settings. No file gives empty settings.
    pub fn load() -> Result<Self> {
        match fs::read_to_string(PATH) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("{PATH} is not valid")),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {PATH}")),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Path::new(PATH);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)
                .with_context(|| format!("cannot make {}", folder.display()))?;
        }
        fs::write(path, toml::to_string(self)?).with_context(|| format!("cannot write {PATH}"))
    }
}
