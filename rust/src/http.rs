//! Private loopback API. The file is a session capability, not an account password.
use crate::{
    mcp::MAX_FRAME,
    tools::{Session, catalog},
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hexmem::{Error, Result};
use serde_json::json;
use std::{
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use subtle::ConstantTimeEq;
use tempfile::NamedTempFile;
use tokio::sync::Semaphore;
use uuid::Uuid;

struct Local {
    session: Arc<Session>,
    file: NamedTempFile,
    token: String,
    revoked: AtomicBool,
    capacity: Semaphore,
}
impl Local {
    fn live(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let valid = std::fs::symlink_metadata(self.file.path()).is_ok_and(|meta| {
            if !meta.is_file() || meta.len() != self.token.len() as u64 {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                meta.mode() & 0o077 == 0
                    && meta.nlink() == 1
                    && self.file.as_file().metadata().is_ok_and(|original| {
                        original.dev() == meta.dev()
                            && original.ino() == meta.ino()
                            && original.uid() == meta.uid()
                    })
            }
            #[cfg(not(unix))]
            true
        });
        #[cfg(unix)]
        let valid = valid && {
            use std::os::unix::fs::FileExt;
            let mut contents = [0u8; 64];
            self.file.as_file().read_exact_at(&mut contents, 0).is_ok()
                && bool::from(contents.as_slice().ct_eq(self.token.as_bytes()))
        };
        if !valid {
            self.revoked.store(true, Ordering::Release)
        }
        valid
    }
    fn authenticate(&self, h: &HeaderMap) -> bool {
        let mut values = h.get_all(header::AUTHORIZATION).iter();
        let Some(value) = values
            .next()
            .and_then(|h| h.as_bytes().strip_prefix(b"Bearer "))
        else {
            return false;
        };
        values.next().is_none()
            && !h.contains_key(header::ORIGIN)
            && value.len() == self.token.len()
            && bool::from(value.ct_eq(self.token.as_bytes()))
            && self.live()
    }
}
fn reject(status: StatusCode) -> Response {
    (
        status,
        Json(json!({"error":status.canonical_reason().unwrap_or("unavailable")})),
    )
        .into_response()
}
async fn handle(State(local): State<Arc<Local>>, req: Request) -> Response {
    let mut response = dispatch(&local, req).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}
async fn dispatch(local: &Local, req: Request) -> Response {
    if !local.authenticate(req.headers()) {
        return reject(StatusCode::UNAUTHORIZED);
    }
    if req.method() == Method::GET {
        return Json(catalog()).into_response();
    }
    let Ok(_permit) = local.capacity.try_acquire() else {
        return reject(StatusCode::TOO_MANY_REQUESTS);
    };
    let (parts, body) = req.into_parts();
    if parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.split(';').next())
        != Some("application/json")
    {
        return reject(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let data =
        match tokio::time::timeout(Duration::from_secs(15), to_bytes(body, MAX_FRAME as usize))
            .await
        {
            Ok(Ok(data)) => data,
            Ok(Err(_)) => return reject(StatusCode::PAYLOAD_TOO_LARGE),
            Err(_) => return reject(StatusCode::REQUEST_TIMEOUT),
        };
    let Ok(args) = serde_json::from_slice(&data) else {
        return reject(StatusCode::BAD_REQUEST);
    };
    if !local.live() {
        return reject(StatusCode::UNAUTHORIZED);
    }
    let Some(name) = parts.uri.path().strip_prefix("/v3/tools/") else {
        return reject(StatusCode::NOT_FOUND);
    };
    let result = local.session.call(name, args).await;
    if !local.live() {
        return reject(StatusCode::UNAUTHORIZED);
    }
    match result {
        Ok(data) => Json(data).into_response(),
        Err(Error::NotFound) => reject(StatusCode::NOT_FOUND),
        Err(Error::Invalid(_)) => reject(StatusCode::UNPROCESSABLE_ENTITY),
        Err(Error::Conflict | Error::RefreshRequired | Error::Ambiguous) => {
            reject(StatusCode::CONFLICT)
        }
        Err(Error::OutcomeUnknown) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"outcome_unknown"})),
        )
            .into_response(),
        Err(_) => reject(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn shutdown() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {_ = term.recv()=>(), _ = tokio::signal::ctrl_c()=>()}
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
pub async fn serve(session: Session, root: &Path, port: u16) -> Result<()> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let mut file = tempfile::Builder::new()
        .prefix(".hexmem-http-")
        .tempfile_in(root)?;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    file.write_all(token.as_bytes())?;
    file.as_file().sync_all()?;
    let info = json!({"address":listener.local_addr()?.to_string(),"credential_file":file.path()});
    let session = Arc::new(session);
    let local = Arc::new(Local {
        session: Arc::clone(&session),
        file,
        token,
        revoked: AtomicBool::new(false),
        capacity: Semaphore::new(8),
    });
    if !local.live() {
        return Err(Error::Invalid("expected private credential file"));
    }
    let app = Router::new()
        .route("/v3/tools", get(handle))
        .route("/v3/tools/{name}", post(handle))
        .with_state(local);
    println!("{info}");
    std::io::stdout().flush()?;
    session
        .serve_with_indexer(async {
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown())
                .await?;
            Ok(())
        })
        .await
}
