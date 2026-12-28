//! Linux uses an abstract name. Other Unix systems use a short user-only path.
use std::{io, path::PathBuf};
use tokio::net::{UnixListener, UnixStream};
#[cfg(target_os = "linux")]
use uuid::Uuid;

pub(super) type Stream = UnixStream;
pub(super) struct Listener {
    inner: UnixListener,
    #[cfg(not(target_os = "linux"))]
    _dir: tempfile::TempDir,
}
fn local(stream: Stream) -> io::Result<Stream> {
    if stream.peer_cred()?.uid() == rustix::process::geteuid().as_raw() {
        Ok(stream)
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}
#[cfg(target_os = "linux")]
fn socket(name: &str) -> PathBuf {
    PathBuf::from(format!("\0hexmem-{name}"))
}
impl Listener {
    pub fn bind() -> io::Result<(Self, String)> {
        #[cfg(target_os = "linux")]
        {
            let name = Uuid::new_v4().simple().to_string();
            let inner = UnixListener::bind(socket(&name))?;
            Ok((Self { inner }, name))
        }
        #[cfg(not(target_os = "linux"))]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::Builder::new().prefix("hm-").tempdir()?;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
            let path = dir.path().canonicalize()?.join("s");
            let inner = UnixListener::bind(&path)?;
            let name = path
                .into_os_string()
                .into_string()
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            Ok((Self { inner, _dir: dir }, name))
        }
    }
    pub async fn accept(&self) -> io::Result<Stream> {
        local(self.inner.accept().await?.0)
    }
}
pub(super) async fn connect(name: &str) -> io::Result<Stream> {
    #[cfg(target_os = "linux")]
    let path = {
        Uuid::parse_str(name).map_err(|_| io::ErrorKind::InvalidInput)?;
        socket(name)
    };
    #[cfg(not(target_os = "linux"))]
    let path = {
        let p = PathBuf::from(name);
        let parent = p.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if p.file_name() != Some(std::ffi::OsStr::new("s"))
            || crate::setup::transaction::check_dir(parent, true).is_err()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        p
    };
    local(UnixStream::connect(path).await?)
}
