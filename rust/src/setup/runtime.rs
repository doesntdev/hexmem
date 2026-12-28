//! Side-by-side user-local executables. The MCP command never goes through PATH.
use super::{
    host::{Host, absolute},
    transaction::{directory, regular, sync_dir},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

pub(crate) fn file_hash(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut sha = Sha256::new();
    io::copy(&mut f, &mut sha)?;
    Ok(format!("{:x}", sha.finalize()))
}

pub(super) struct Runtime {
    source: PathBuf,
    pub path: PathBuf,
    pub digest: String,
}
impl Runtime {
    pub fn preview(source: &Path, host: &Host) -> Result<Self> {
        let digest = file_hash(source)?;
        let path = host
            .data
            .join("versions")
            .join(format!("{}-{}", env!("CARGO_PKG_VERSION"), &digest[..16]))
            .join(format!("hexmem{}", std::env::consts::EXE_SUFFIX));
        ensure!(absolute(&path), "invalid runtime location");
        Ok(Self {
            source: source.to_owned(),
            path,
            digest,
        })
    }
    pub fn stage(&self, host: &Host) -> Result<()> {
        let dir = self.path.parent().context("invalid runtime location")?;
        directory(&host.data, true)?;
        directory(dir, true)?;
        if !regular(&self.path)? {
            let mut copy = tempfile::NamedTempFile::new_in(dir)?;
            io::copy(&mut File::open(&self.source)?, &mut copy)?;
            ensure!(
                file_hash(copy.path())? == self.digest,
                "runtime changed since preview"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                copy.as_file()
                    .set_permissions(std::fs::Permissions::from_mode(0o700))?;
            }
            copy.as_file().sync_all()?;
            copy.persist_noclobber(&self.path).map_err(|e| e.error)?;
            sync_dir(dir)?;
        }
        ensure!(
            regular(&self.path)? && file_hash(&self.path)? == self.digest,
            "installed runtime conflicts with downloaded bytes"
        );
        Ok(())
    }
}
