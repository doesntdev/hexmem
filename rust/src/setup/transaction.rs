//! A journal protects one target at a time. Do not store unrelated config in receipts.
use super::host::{Host, absolute};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

const MAX_TEXT: u64 = 8 * 1024 * 1024;
fn check_meta(meta: &fs::Metadata) -> Result<()> {
    ensure!(!meta.is_symlink(), "refusing symbolic links");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "refusing reparse points"
        );
    }
    Ok(())
}

fn parents(path: &Path) -> Result<()> {
    ensure!(absolute(path), "expected an absolute local path");
    for entry in path.ancestors().skip(1) {
        match fs::symlink_metadata(entry) {
            Ok(meta) => {
                check_meta(&meta)?;
                ensure!(meta.is_dir(), "not a directory: {}", entry.display());
                #[cfg(unix)]
                ensure!(
                    meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0,
                    "untrusted writable parent: {}",
                    entry.display()
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub(crate) fn regular(path: &Path) -> Result<bool> {
    parents(path)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    check_meta(&meta)?;
    ensure!(meta.is_file(), "expected a regular file");
    #[cfg(unix)]
    ensure!(
        meta.uid() == rustix::process::geteuid().as_raw()
            && meta.nlink() == 1
            && meta.mode() & 0o022 == 0,
        "not a private user-owned file: {}",
        path.display()
    );
    Ok(true)
}

pub(crate) fn check_dir(path: &Path, private: bool) -> Result<()> {
    parents(path)?;
    let meta = fs::symlink_metadata(path)?;
    check_meta(&meta)?;
    ensure!(meta.is_dir(), "invalid directory: {}", path.display());
    #[cfg(unix)]
    {
        let mask = if private { 0o077 } else { 0o022 };
        ensure!(
            meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & mask == 0,
            "expected a user-owned {}directory: {}",
            if private { "private " } else { "" },
            path.display()
        );
    }
    #[cfg(windows)]
    if private {
        crate::managed::windows::check_private(path)?;
    }
    Ok(())
}

pub(crate) fn directory(path: &Path, private: bool) -> Result<()> {
    parents(path)?;
    if !path.try_exists()? {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(path)?;
        #[cfg(windows)]
        if private {
            crate::managed::windows::make_private(path)?;
        }
    }
    check_dir(path, private)
}

pub(crate) fn read_text(path: &Path) -> Result<Option<String>> {
    if !regular(path)? {
        return Ok(None);
    }
    ensure!(
        fs::metadata(path)?.len() <= MAX_TEXT,
        "configuration exceeds 8 MiB"
    );
    Ok(Some(
        fs::read_to_string(path).context("expected UTF-8 configuration")?,
    ))
}

pub(crate) fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
pub(super) fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// The current contents are compared again after preparing the replacement. Avoid
/// clobbering a file created since review, even for other concurrent installers.
pub(crate) fn replace(path: &Path, before: Option<&str>, after: Option<&str>) -> Result<()> {
    let dir = path.parent().context("missing parent directory")?;
    directory(dir, false)?;
    let mut prepared = None;
    if let Some(text) = after {
        ensure!((text.len() as u64) <= MAX_TEXT, "configuration too large");
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        #[cfg(unix)]
        if before.is_some() {
            let mode = fs::metadata(path)?.permissions().mode() & 0o777;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
        }
        tmp.as_file().sync_all()?;
        prepared = Some(tmp);
    }
    ensure!(
        read_text(path)?.as_deref() == before,
        "changed since review: {}",
        path.display()
    );
    match prepared {
        Some(f) if before.is_none() => {
            f.persist_noclobber(path).map_err(|e| e.error)?;
        }
        Some(f) => {
            f.persist(path).map_err(|e| e.error)?;
        }
        None if before.is_some() => fs::remove_file(path)?,
        _ => {}
    }
    sync_dir(dir)?;
    ensure!(
        read_text(path)?.as_deref() == after,
        "file did not match after update: {}",
        path.display()
    );
    Ok(())
}

pub(super) struct Lock {
    data: PathBuf,
    _file: File,
}
impl Lock {
    fn journal(&self) -> PathBuf {
        self.data.join("pending.json")
    }
}
pub(super) fn acquire(host: &Host) -> Result<Lock> {
    directory(&host.data, true)?;
    let path = host.data.join("setup.lock");
    regular(&path)?;
    let mut opts = File::options();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    opts.mode(0o600);
    let file = opts.open(path)?;
    file.try_lock().context("another setup is running")?;
    Ok(Lock {
        data: host.data.clone(),
        _file: file,
    })
}

#[derive(Clone)]
pub(super) struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}
impl Change {
    pub fn new(path: &Path, before: Option<String>, after: Option<String>) -> Self {
        Self {
            path: path.to_owned(),
            before,
            after,
        }
    }
    pub fn changed(&self) -> bool {
        self.before != self.after
    }
    fn replace(&self) -> Result<()> {
        replace(&self.path, self.before.as_deref(), self.after.as_deref())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    path: PathBuf,
    before: Option<String>,
    installed: Option<String>,
}
fn save_intent(journal: &Path, items: &[Change]) -> Result<()> {
    let undo: Vec<_> = items
        .iter()
        .filter(|c| c.changed())
        .map(|c| Undo {
            path: c.path.clone(),
            before: c.before.clone(),
            installed: c.after.as_deref().map(digest),
        })
        .collect();
    replace(journal, None, Some(&serde_json::to_string(&undo)?))
}

pub(super) fn recover(lock: &Lock) -> Result<()> {
    let path = lock.journal();
    let Some(data) = read_text(&path)? else {
        return Ok(());
    };
    let undo: Vec<Undo> = serde_json::from_str(&data).context("unreadable setup journal")?;
    for u in undo.iter().rev() {
        let actual = read_text(&u.path)?;
        if actual == u.before {
            continue;
        }
        if actual.as_deref().map(digest) != u.installed {
            bail!(
                "later edits to {} prevented rollback; private recovery data: {}",
                u.path.display(),
                path.display()
            );
        }
        replace(&u.path, actual.as_deref(), u.before.as_deref())?;
    }
    replace(&path, Some(&data), None)
}

pub(super) fn validate(items: &[Change]) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for c in items {
        ensure!(
            seen.insert(&c.path),
            "duplicate edit for {}",
            c.path.display()
        );
        ensure!(
            read_text(&c.path)? == c.before,
            "changed since review: {}",
            c.path.display()
        );
    }
    Ok(())
}
pub(super) fn apply(lock: &Lock, items: &[Change]) -> Result<()> {
    validate(items)?;
    if !items.iter().any(Change::changed) {
        return Ok(());
    }
    let path = lock.journal();
    save_intent(&path, items)?;
    for c in items.iter().filter(|c| c.changed()) {
        if let Err(e) = c.replace() {
            recover(lock).context("automatic rollback needs attention")?;
            return Err(e);
        }
    }
    fs::remove_file(&path)?;
    sync_dir(&lock.data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::runtime::Runtime;
    #[test]
    fn protect_later_edits() {
        let d = tempfile::tempdir().unwrap();
        let host = Host {
            home: d.path().into(),
            data: d.path().join("private"),
        };
        let lock = acquire(&host).unwrap();
        assert!(acquire(&host).is_err());
        let a = d.path().join("first");
        let b = d.path().join("second");
        let initial = Change::new(&a, None, Some("new".into()));
        apply(&lock, &[initial]).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        let stale = Change::new(&a, Some("new".into()), Some("ours".into()));
        fs::write(&a, "edited").unwrap();
        assert!(apply(&lock, &[stale]).is_err());
        assert_eq!(fs::read_to_string(&a).unwrap(), "edited");
        let change = Change::new(&b, None, Some("partial".into()));
        let journal = lock.journal();
        save_intent(&journal, std::slice::from_ref(&change)).unwrap();
        change.replace().unwrap();
        recover(&lock).unwrap();
        assert!(!b.exists());
        save_intent(&journal, &[change]).unwrap();
        fs::write(&b, "later user edit").unwrap();
        assert!(recover(&lock).is_err());
        assert!(journal.exists());
        assert_eq!(fs::read_to_string(&b).unwrap(), "later user edit");
        assert_eq!(fs::read_to_string(&a).unwrap(), "edited");
        let fake = d.path().join("old executable");
        fs::write(&fake, b"old").unwrap();
        let exe = Runtime::preview(&fake, &host).unwrap();
        exe.stage(&host).unwrap();
        exe.stage(&host).unwrap();
        assert_eq!(fs::read(&exe.path).unwrap(), b"old");
        assert_eq!(fs::read(fake).unwrap(), b"old");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&a, d.path().join("link")).unwrap();
            assert!(read_text(&d.path().join("link")).is_err());
            fs::hard_link(&a, d.path().join("alias")).unwrap();
            assert!(read_text(&a).is_err());
        }
    }
}
