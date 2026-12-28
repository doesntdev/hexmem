//! Per-profile native Hermes stdio attachment, without a resident service.
//!
//! A local process can have multiple MCP clients (gateway, desktop, one-shot CLI).
//! The first one owns Turso; later clients use a single request per Unix connection.
//! Only a disconnected *next* operation may take ownership. An ambiguous write is
//! never resent. All participants belong to the same trusted OS account.
use crate::{
    mcp::{self, Endpoint},
    tools::Session,
};
use hexmem::{Config, Engine, Error, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::{OnceCell, Semaphore},
    task::JoinHandle,
    time::timeout,
};

const MAX_REPLY: u64 = 64 * 1024 * 1024;
const RPC_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Binding {
    directory: (u64, u64),
    database: (u64, u64),
}
impl Binding {
    fn read(root: &Path, uid: u32) -> Result<Self> {
        let dir = fs::symlink_metadata(root)?;
        let file = fs::symlink_metadata(root.join("hexmem.db"))?;
        if !dir.is_dir()
            || dir.uid() != uid
            || dir.mode() & 0o077 != 0
            || !file.is_file()
            || file.uid() != uid
            || file.nlink() != 1
        {
            return Err(Error::Invalid(
                "private profile directory and database required",
            ));
        }
        Ok(Self {
            directory: (dir.dev(), dir.ino()),
            database: (file.dev(), file.ino()),
        })
    }
}
struct Host {
    binding: Binding,
    root: PathBuf,
    scope: String,
    socket: PathBuf,
    uid: u32,
    owner: OnceCell<Owner>,
}
struct Owner {
    session: Arc<Session>,
    listener: JoinHandle<()>,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl Host {
    fn new(root: PathBuf, scope: String) -> Result<Self> {
        let home = PathBuf::from(
            env::var_os("HERMES_HOME").ok_or(Error::Invalid("expected Hermes profile home"))?,
        );
        let uid = rustix::process::geteuid().as_raw();
        if !home.is_absolute()
            || root != home.join("hexmem")
            || root.canonicalize()? != home.canonicalize()?.join("hexmem")
        {
            return Err(Error::Invalid("wrong HexMem directory for this profile"));
        }
        let binding = Binding::read(&root, uid)?;
        // Abstract Unix addresses disappear even after a crash. Each profile,
        // scope, data-directory identity and protocol build has its own endpoint.
        let key = format!("{uid}:{binding:?}:{}:{scope}", mcp::OWNER_VERSION);
        let socket = PathBuf::from(format!("\0hexmem-{:x}", Sha256::digest(key)));
        Ok(Self {
            binding,
            root,
            scope,
            socket,
            uid,
            owner: OnceCell::new(),
        })
    }
    async fn connect(&self) -> Result<Option<UnixStream>> {
        match UnixStream::connect(&self.socket).await {
            Ok(peer) if peer.peer_cred()?.uid() == self.uid => Ok(Some(peer)),
            Ok(_) => Err(Error::NotFound),
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
    fn verify(&self) -> Result<()> {
        if Binding::read(&self.root, self.uid)? != self.binding {
            return Err(Error::NotFound);
        }
        Ok(())
    }
    async fn route(&self) -> Result<Option<UnixStream>> {
        self.verify()?;
        if self.owner.get().is_some() {
            return Ok(None);
        }
        if let Some(peer) = self.connect().await? {
            return Ok(Some(peer));
        }
        // Elect under a short directory lock separate from the engine's lifetime lock.
        // Contenders recheck the listener under the lock before opening the engine.
        let path = self.root.clone();
        let _election = tokio::task::spawn_blocking(move || lock(&path))
            .await
            .map_err(|_| Error::Busy)??;
        if let Some(peer) = self.connect().await? {
            return Ok(Some(peer));
        }
        self.verify()?;
        let engine = Engine::open(Config::new(&self.root)).await?;
        self.verify()?;
        let actor = engine.principal("local-agent")?;
        // Confirm the host provisioned this scope, without creating or elevating a grant.
        engine
            .check_access(&actor, &self.scope, hexmem::Rights::READ)
            .await?;
        let mut session = Session {
            engine,
            actor,
            scope: self.scope.clone(),
            model: crate::blink::bundled().await,
        };
        self.verify()?;
        session.prime_index().await;
        self.verify()?;
        let session = Arc::new(session);
        let socket = UnixListener::bind(&self.socket)?;
        let peers = accept(socket, self.uid, Arc::clone(&session));
        let owner = Arc::clone(&session);
        let (root, uid, binding) = (self.root.clone(), self.uid, self.binding);
        let listener = tokio::spawn(async move {
            owner
                .serve_bound(peers, || {
                    Binding::read(&root, uid).is_ok_and(|b| b == binding)
                })
                .await
        });
        self.owner
            .set(Owner { session, listener })
            .map_err(|_| Error::Busy)?;
        Ok(None)
    }
    async fn forward(&self, name: &str, args: Value) -> Result<Value> {
        let Some(mut remote) = self.route().await? else {
            let owner = self.owner.get().ok_or(Error::Unavailable)?;
            return Ok(owner.session.invoke(name, args).await);
        };
        let data = serde_json::to_vec(&(name, args))
            .map_err(|_| Error::Invalid("invalid tool request"))?;
        if data.len() as u64 > mcp::MAX_FRAME {
            return Err(Error::Invalid("request too large"));
        }
        // Once the frame starts, even a broken connection may have committed a write.
        timeout(RPC_TIMEOUT, async {
            send(&mut remote, &data).await?;
            let result = receive(&mut remote, MAX_REPLY).await?;
            serde_json::from_slice(&result).map_err(|_| Error::Integrity)
        })
        .await
        .map_err(|_| Error::OutcomeUnknown)?
        .map_err(|_| Error::OutcomeUnknown)
    }
}
impl Endpoint for Host {
    async fn invoke(&self, name: &str, args: Value) -> Value {
        match self.forward(name, args).await {
            Ok(result) => result,
            Err(error) => mcp::outcome(Err(error)),
        }
    }
}
fn lock(path: &Path) -> Result<File> {
    let file = File::open(path)?;
    file.lock()?;
    Ok(file)
}
async fn send(peer: &mut UnixStream, bytes: &[u8]) -> Result<()> {
    peer.write_u64(bytes.len() as u64).await?;
    peer.write_all(bytes).await?;
    Ok(())
}
async fn receive(peer: &mut UnixStream, max: u64) -> Result<Vec<u8>> {
    let len = peer.read_u64().await?;
    if len == 0 || len > max {
        return Err(Error::Invalid("invalid IPC frame"));
    }
    let mut bytes = vec![0; len as usize];
    peer.read_exact(&mut bytes).await?;
    Ok(bytes)
}
async fn respond(session: &Session, mut peer: UnixStream) -> Result<()> {
    let message = receive(&mut peer, mcp::MAX_FRAME).await?;
    let (name, args): (String, Value) =
        serde_json::from_slice(&message).map_err(|_| Error::Invalid("malformed IPC request"))?;
    let reply = session.invoke(&name, args).await;
    let bytes = serde_json::to_vec(&reply).map_err(|_| Error::Integrity)?;
    if bytes.len() as u64 > MAX_REPLY {
        return Err(Error::Invalid("response too large"));
    }
    send(&mut peer, &bytes).await
}
async fn accept(listener: UnixListener, uid: u32, session: Arc<Session>) {
    let permits = Arc::new(Semaphore::new(8));
    loop {
        let Ok(permit) = permits.clone().acquire_owned().await else {
            break;
        };
        let Ok((peer, _)) = listener.accept().await else {
            break;
        };
        if !peer.peer_cred().is_ok_and(|p| p.uid() == uid) {
            continue;
        }
        let session = Arc::clone(&session);
        tokio::spawn(async move {
            let _permit = permit;
            let _ = timeout(RPC_TIMEOUT, respond(&session, peer)).await;
        });
    }
}

pub async fn serve(root: PathBuf, scope: String) -> Result<()> {
    let host = Host::new(root, scope)?;
    // Registration should fail immediately for an unavailable workspace, before
    // advertising tools. A probe connection carries no tool operation.
    drop(host.route().await?);
    mcp::serve(&host).await
}
