//! The service: four jobs, each in its own thread.

use std::thread;

use anyhow::{Context, Result};

use crate::{gate, guard, snapshots, stats};

pub fn service() -> Result<()> {
    let jobs: [(&str, fn()); 4] = [
        ("guard", guard::run),
        ("stats", stats::run),
        ("snapshots", snapshots::daily),
        ("gate", gate::run),
    ];
    for (name, job) in jobs {
        thread::Builder::new()
            .name(name.into())
            .spawn(job)
            .with_context(|| format!("cannot start the job {name}"))?;
    }
    // Stay up, also while jobs are still empty.
    loop {
        thread::park();
    }
}
