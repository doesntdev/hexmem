//! Account-specific ACLs for managed data and local-only Windows named pipes.
use anyhow::{Context, Result, ensure};
use interprocess::os::windows::{
    named_pipe::{
        PipeListenerOptions,
        pipe_mode::Bytes,
        tokio::{DuplexPipeStream, PipeListener},
    },
    security_descriptor::SecurityDescriptor,
};
use std::{io, path::Path};
use uuid::Uuid;
use widestring::U16CString;
use windows_permissions::{
    constants::{AceType, SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    utilities::current_process_sid,
    wrappers::{
        ConvertStringSecurityDescriptorToSecurityDescriptor, GetNamedSecurityInfo,
        SetNamedSecurityInfo,
    },
};

/// Only called for a private directory just created by HexMem, never to take
/// ownership of a directory that was already present on the machine.
pub(crate) fn make_private(path: &Path) -> Result<()> {
    let sid = current_process_sid()?;
    let sd =
        ConvertStringSecurityDescriptorToSecurityDescriptor(&format!("D:P(A;OICI;FA;;;{sid})"))?;
    let dacl = sd.dacl().context("missing user ACL")?;
    SetNamedSecurityInfo(
        path,
        SE_FILE_OBJECT,
        Info::Dacl | Info::ProtectedDacl,
        None,
        None,
        Some(dacl),
        None,
    )?;
    check_private(path)
}

pub(crate) fn check_private(path: &Path) -> Result<()> {
    let user = current_process_sid()?;
    let sd = GetNamedSecurityInfo(path, SE_FILE_OBJECT, Info::Dacl | Info::Owner)?;
    ensure!(
        sd.owner() == Some(&*user),
        "expected a user-owned HexMem folder"
    );
    let acl = sd
        .dacl()
        .context("the HexMem folder has no access controls")?;
    ensure!(
        acl.len() > 0
            && (0..acl.len()).all(|i| acl.get_ace(i).is_some_and(|a| a.ace_type()
                == AceType::ACCESS_ALLOWED_ACE_TYPE
                && a.sid() == Some(&*user))),
        "expected a private user-only HexMem folder"
    );
    Ok(())
}
pub(super) type Stream = DuplexPipeStream<Bytes>;
pub(super) struct Listener(PipeListener<Bytes, Bytes>);
fn path(name: &str) -> String {
    format!(r"\\.\pipe\hexmem-{name}")
}
impl Listener {
    pub fn bind() -> io::Result<(Self, String)> {
        let sid = current_process_sid()?;
        let sddl = U16CString::from_str(format!("D:P(A;;GA;;;{sid})"))
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        let sd = SecurityDescriptor::deserialize(&sddl)?;
        let name = Uuid::new_v4().simple().to_string();
        let pipe = path(&name);
        let listener = PipeListenerOptions::new()
            .path(Path::new(&pipe))
            .accept_remote(false)
            .security_descriptor(Some(sd))
            .create_tokio_duplex::<Bytes>()?;
        Ok((Self(listener), name))
    }
    pub async fn accept(&self) -> io::Result<Stream> {
        self.0.accept().await
    }
}
pub(super) async fn connect(name: &str) -> io::Result<Stream> {
    let uuid = Uuid::parse_str(name).map_err(|_| io::ErrorKind::InvalidInput)?;
    let pipe = path(&uuid.simple().to_string());
    Stream::connect_by_path(pipe.as_str()).await
}
