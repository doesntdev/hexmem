//! One engine per active binding. Each client owns its own stdio lifecycle.
//! The election lock covers startup only. Never replay a partially sent frame.
use super::{Binding, Local, file, root, transport};
use crate::{
    mcp::{self, Endpoint},
    setup::{
        host::Host,
        transaction::{read_text, regular, replace},
    },
};
use anyhow::{Context, Result, ensure};
use hexmem::Error;
use same_file::Handle;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::File,
    io,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{OnceCell, Semaphore},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const MAX_REPLY: u64 = 64 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Address {
    name: String,
    proof: Uuid,
    version: String,
    binding: Binding,
}

#[derive(Eq, PartialEq)]
struct Identity {
    registration: Handle,
    store: Handle,
}
impl Identity {
    fn read(host: &Host, id: &str) -> Result<Self> {
        Ok(Self {
            registration: Handle::from_path(file(host, id))?,
            store: Handle::from_path(root(host, id).join("hexmem.db"))?,
        })
    }
    fn verify(&self, host: &Host, binding: &Binding) -> Result<()> {
        ensure!(
            Binding::load(host, &binding.id)? == *binding
                && Self::read(host, &binding.id)? == *self,
            "connection changed; start a new session"
        );
        Ok(())
    }
}
struct Owner {
    local: Arc<Local>,
    task: JoinHandle<()>,
    _lease: File,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) struct Connection {
    host: Host,
    binding: Binding,
    identity: Arc<Identity>,
    owner: OnceCell<Owner>,
    cursors: Mutex<VecDeque<String>>,
}
fn open_lock(path: &Path) -> Result<File> {
    regular(path)?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

async fn peer(binding: &Binding, before: Option<String>) -> Result<transport::Stream> {
    let info: Address = serde_json::from_str(&before.context("owner not ready")?)?;
    ensure!(
        &info.binding == binding && info.version == mcp::OWNER_VERSION,
        "close other sessions to finish switching versions"
    );
    let mut peer = timeout(WAIT, transport::connect(&info.name)).await??;
    let mut proof = [0u8; 16];
    timeout(WAIT, peer.read_exact(&mut proof)).await??;
    ensure!(&proof == info.proof.as_bytes(), "unexpected local service");
    Ok(peer)
}

/// Never create locks, open a database or start an MCP executable from doctor.
pub(crate) async fn online(host: &Host, binding: &Binding) -> Result<bool> {
    let dir = root(host, &binding.id);
    let path = dir.join("client-owner.lock");
    if !regular(&path)? {
        return Ok(false);
    }
    let lease = File::options().read(true).write(true).open(path)?;
    match lease.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => {
            let content = read_text(&dir.join("client-owner.json"))?;
            timeout(Duration::from_secs(4), async {
                let mut remote = peer(binding, content).await?;
                send(&mut remote, br#"["health",{}]"#).await?;
                ensure!(receive(&mut remote, 16).await? == b"true", "access denied");
                Ok(true)
            })
            .await?
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

impl Connection {
    pub async fn attach(host: Host, binding: Binding) -> Result<Self> {
        let identity = Arc::new(Identity::read(&host, &binding.id)?);
        let session = Self {
            host,
            binding,
            identity,
            owner: OnceCell::new(),
            cursors: Mutex::default(),
        };
        // Verify existing server identity before publishing any tool list.
        drop(session.route().await?);
        Ok(session)
    }
    fn verify(&self) -> Result<()> {
        self.identity.verify(&self.host, &self.binding)
    }
    async fn route(&self) -> Result<Option<transport::Stream>> {
        self.verify()?;
        if self.owner.get().is_some() {
            return Ok(None);
        }
        let dir = root(&self.host, &self.binding.id);
        let election = dir.join("election.lock");
        let _gate = tokio::task::spawn_blocking(move || -> Result<File> {
            let f = open_lock(&election)?;
            f.lock()?;
            Ok(f)
        })
        .await??;
        self.verify()?;
        let lease = open_lock(&dir.join("client-owner.lock"))?;
        let address = dir.join("client-owner.json");
        let before = read_text(&address)?;
        match lease.try_lock() {
            Ok(()) => {
                let mut local = Local::open(self.host.clone(), self.binding.clone()).await?;
                self.verify()?;
                local.session.prime_index().await;
                self.verify()?;
                let local = Arc::new(local);
                let (listener, name) = transport::Listener::bind()?;
                let info = Address {
                    name,
                    proof: Uuid::new_v4(),
                    version: mcp::OWNER_VERSION.into(),
                    binding: self.binding.clone(),
                };
                replace(
                    &address,
                    before.as_deref(),
                    Some(&serde_json::to_string(&info)?),
                )?;
                let peers = listen(
                    listener,
                    info.proof,
                    Arc::clone(&local),
                    Arc::clone(&self.identity),
                );
                let owner = Arc::clone(&local);
                let identity = Arc::clone(&self.identity);
                let task = tokio::spawn(async move {
                    owner
                        .session
                        .serve_bound(peers, || {
                            identity.verify(&owner.host, &owner.binding).is_ok()
                        })
                        .await
                });
                self.owner
                    .set(Owner {
                        local,
                        task,
                        _lease: lease,
                    })
                    .map_err(|_| Error::Busy)?;
                Ok(None)
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                let peer = peer(&self.binding, before).await?;
                Ok(Some(peer))
            }
            Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
    async fn forward(&self, name: &str, args: Value) -> hexmem::Result<Value> {
        let Some(mut peer) = self.route().await.map_err(|_| Error::Unavailable)? else {
            let owner = self.owner.get().ok_or(Error::Unavailable)?;
            return Ok(owner.local.call(name, args).await);
        };
        let data = serde_json::to_vec(&(name, args)).map_err(|_| Error::Integrity)?;
        if data.len() as u64 > mcp::MAX_FRAME {
            return Err(Error::Invalid("request too large"));
        }
        timeout(WAIT, async {
            send(&mut peer, &data).await?;
            let answer = receive(&mut peer, MAX_REPLY).await?;
            serde_json::from_slice::<Value>(&answer)
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
        })
        .await
        .map_err(|_| Error::OutcomeUnknown)?
        .map_err(|_| Error::OutcomeUnknown)
    }
}
impl Endpoint for Connection {
    fn tools(&self) -> Value {
        if self.verify().is_err() {
            return serde_json::json!({"tools":[]});
        }
        // Evidence of actual MCP tool enumeration, not evidence of any model call.
        if self.binding.observe(&self.host).is_err() {
            eprintln!("hexmem: client status could not be recorded");
        }
        self.binding.catalog()
    }
    fn instructions(&self) -> Option<&'static str> {
        Some(self.binding.guidance())
    }
    async fn invoke(&self, name: &str, args: Value) -> Value {
        if !self.binding.allowed(name) {
            return mcp::outcome(Err(Error::NotFound));
        }
        if name == "expand"
            && !args["cursor"]
                .as_str()
                .is_some_and(|id| self.cursors.lock().is_ok_and(|v| v.iter().any(|s| s == id)))
        {
            return mcp::outcome(Err(Error::RefreshRequired));
        }
        // The other window may be in a different checkout from the owner.
        if self.owner.get().is_none()
            && matches!(name, "remember" | "revise")
            && !crate::setup::writer_ready(&self.host, &self.binding)
        {
            return mcp::outcome(Err(Error::Invalid(
                "check local overrides with hexmem doctor",
            )));
        }
        let result = match self.forward(name, args).await {
            Ok(v) => v,
            Err(e) => return mcp::outcome(Err(e)),
        };
        if name == "context"
            && result["isError"] == false
            && let Some(text) = result["content"][0]["text"].as_str()
            && let Ok(value) = serde_json::from_str::<Value>(text)
            && let Some(cursor) = value["cursor"].as_str()
            && let Ok(mut known) = self.cursors.lock()
        {
            if known.len() >= 256 {
                known.pop_front();
            }
            known.push_back(cursor.into());
        }
        result
    }
}
async fn receive(s: &mut transport::Stream, max: u64) -> io::Result<Vec<u8>> {
    let size = s.read_u64().await?;
    if size == 0 || size > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut out = vec![0; size as usize];
    s.read_exact(&mut out).await?;
    Ok(out)
}
async fn send(s: &mut transport::Stream, data: &[u8]) -> io::Result<()> {
    s.write_u64(data.len() as u64).await?;
    s.write_all(data).await?;
    s.flush().await
}
async fn serve_one(
    mut peer: transport::Stream,
    proof: Uuid,
    local: Arc<Local>,
    identity: Arc<Identity>,
) -> Result<()> {
    peer.write_all(proof.as_bytes()).await?;
    peer.flush().await?;
    let bytes = receive(&mut peer, mcp::MAX_FRAME).await?;
    let (name, args): (String, Value) = serde_json::from_slice(&bytes)?;
    ensure!(
        Identity::read(&local.host, &local.binding.id)? == *identity,
        "store changed"
    );
    if name == "health" {
        let session = &local.session;
        let need = if local.binding.enabled {
            hexmem::Rights::WRITE
        } else {
            hexmem::Rights::READ
        };
        ensure!(
            Binding::load(&local.host, &local.binding.id)? == local.binding,
            "binding changed"
        );
        session
            .engine
            .check_access(&session.actor, &session.scope, need)
            .await?;
        send(&mut peer, b"true").await?;
        return Ok(());
    }
    let reply = serde_json::to_vec(&local.call(&name, args).await)?;
    ensure!(reply.len() as u64 <= MAX_REPLY, "response too large");
    send(&mut peer, &reply).await?;
    Ok(())
}
async fn listen(
    listener: transport::Listener,
    proof: Uuid,
    local: Arc<Local>,
    identity: Arc<Identity>,
) {
    let limits = Arc::new(Semaphore::new(8));
    while let Ok(permit) = limits.clone().acquire_owned().await {
        let peer = match listener.accept().await {
            Ok(p) => p,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(_) => break,
        };
        let work = serve_one(peer, proof, local.clone(), identity.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let _ = timeout(WAIT, work).await;
        });
    }
}
