//! Puts the host on the disk, after the installer's last step.

use anyhow::{Result, bail};

use crate::disk::Disk;
use crate::settings::Settings;

/// Erases `disk` and installs the host on it, with these settings.
///
/// Every value in the settings has been checked by the installer. `password` is the
/// one for logging in with the keyboard. Without one, that login is off.
pub fn install_host(_settings: &Settings, _disk: &Disk, _password: Option<&str>) -> Result<()> {
    bail!("installing the host is not built yet. Nothing was changed")
}
