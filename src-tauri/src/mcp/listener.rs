//! The app side of the transport: accepts local connections, authenticates
//! them with the integration token and serves `zeima_mcp::ZeimaServer` on
//! each. Wire format (see the bridge): the client's first line is
//! `ZEIMA-MCP 1 <token>\n`, the answer `OK <name>\n` or `ERR <reason>\n`;
//! after `OK` the stream is newline-delimited JSON-RPC.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServiceExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeima_core::Core;
use zeima_mcp::{Backend, ConnCtx, Gate, ZeimaServer};

pub const PREAMBLE_PREFIX: &str = "ZEIMA-MCP 1 ";
const PREAMBLE_MAX: u64 = 256;
const PREAMBLE_TIMEOUT: Duration = Duration::from_secs(5);
/// Time a connected client has to send `initialize`.
const INIT_TIMEOUT: Duration = Duration::from_secs(30);
/// One JSON-RPC message (a line). A longer line closes the connection.
pub const MAX_LINE: usize = 1024 * 1024;
pub const MAX_CONNECTIONS: usize = 16;
pub const MAX_CONCURRENT_CALLS: usize = 8;

/// A token as handed out by [`new_token`]: `zmcp_` and 43 base64url characters.
pub fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// 256 random bits, `zmcp_<base64url>`. Shown once; only its hash is stored.
pub fn new_token() -> String {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("operating system randomness");
    format!("zmcp_{}", URL_SAFE_NO_PAD.encode(bytes))
}

fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Which integration a token belongs to. Every stored hash is compared (no early exit), in constant time.
/// `Err(true)`: known but revoked. `Err(false)`: unknown.
pub fn match_token(hashes: &[(String, [u8; 32], bool)], token: &str) -> Result<String, bool> {
    let presented = token_hash(token);
    let mut found: Option<(&str, bool)> = None;
    for (id, hash, revoked) in hashes {
        if ct_eq(hash, &presented) {
            found = Some((id, *revoked));
        }
    }
    match found {
        Some((id, false)) => Ok(id.to_string()),
        Some((_, true)) => Err(true),
        None => Err(false),
    }
}

/// An `AsyncRead` that fails once a line (bytes without a newline) grows past `max`: a peer that never sends a
/// newline must not make the reader buffer without bound, and an oversized message ends the connection.
pub struct CappedRead<R> {
    inner: R,
    line: usize,
    max: usize,
}

impl<R> CappedRead<R> {
    pub fn new(inner: R, max: usize) -> Self {
        Self { inner, line: 0, max }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for CappedRead<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) => {
                let max = self.max;
                let mut line = self.line;
                for &b in &buf.filled()[before..] {
                    if b == b'\n' {
                        line = 0;
                    } else {
                        line += 1;
                        if line > max {
                            return Poll::Ready(Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "message too long",
                            )));
                        }
                    }
                }
                self.line = line;
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

/// Live connections: the cap, and cancelling those of a revoked integration.
#[derive(Default)]
pub struct Conns {
    total: AtomicUsize,
    next: AtomicU64,
    by_integration: Mutex<HashMap<String, Vec<(u64, CancellationToken)>>>,
}

pub struct Slot {
    conns: Arc<Conns>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.conns.total.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Registration {
    conns: Arc<Conns>,
    integration: String,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut map = self
            .conns
            .by_integration
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(list) = map.get_mut(&self.integration) {
            list.retain(|(id, _)| *id != self.id);
            if list.is_empty() {
                map.remove(&self.integration);
            }
        }
    }
}

impl Conns {
    /// A place for one more connection, or `None` (busy).
    pub fn slot(self: &Arc<Self>) -> Option<Slot> {
        let n = self.total.fetch_add(1, Ordering::SeqCst);
        if n >= MAX_CONNECTIONS {
            self.total.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Slot { conns: self.clone() })
    }

    fn register(self: &Arc<Self>, integration: &str, ct: CancellationToken) -> Registration {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.by_integration
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(integration.to_string())
            .or_default()
            .push((id, ct));
        Registration {
            conns: self.clone(),
            integration: integration.to_string(),
            id,
        }
    }

    /// Closes every connection of the integration.
    pub fn close_integration(&self, integration: &str) {
        let map = self.by_integration.lock().unwrap_or_else(|e| e.into_inner());
        for (_, ct) in map.get(integration).into_iter().flatten() {
            ct.cancel();
        }
    }

    pub fn close_all(&self) {
        let map = self.by_integration.lock().unwrap_or_else(|e| e.into_inner());
        for (_, ct) in map.values().flatten() {
            ct.cancel();
        }
    }

    pub fn connected(&self) -> Vec<String> {
        let map = self.by_integration.lock().unwrap_or_else(|e| e.into_inner());
        map.keys().cloned().collect()
    }
}

/// Told when a client connects or leaves (the UI shows "connected now").
pub trait ConnEvents: Send + Sync + 'static {
    fn changed(&self, integration_id: &str);
}

pub struct Services<B: Backend, G: Gate> {
    pub core: Arc<Core>,
    pub backend: Arc<B>,
    pub gate: Arc<G>,
    pub conns: Arc<Conns>,
    pub events: Arc<dyn ConnEvents>,
}

impl<B: Backend, G: Gate> Clone for Services<B, G> {
    fn clone(&self) -> Self {
        Self {
            core: self.core.clone(),
            backend: self.backend.clone(),
            gate: self.gate.clone(),
            conns: self.conns.clone(),
            events: self.events.clone(),
        }
    }
}

/// `ZeimaServer` with a limit on calls running at once on one connection.
#[derive(Clone)]
struct ConnServer<B: Backend, G: Gate> {
    inner: ZeimaServer<B, G>,
    calls: Arc<Semaphore>,
}

impl<B: Backend, G: Gate> ServerHandler for ConnServer<B, G> {
    fn get_info(&self) -> ServerConfig {
        self.inner.get_info()
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.inner.list_tools(request, context).await
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let Ok(_permit) = self.calls.clone().try_acquire_owned() else {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "Too many requests are running at once on this connection. Wait for one to finish.",
            )])
            .into());
        };
        self.inner
            // rmcp runs every request in its own task and only signals `context.ct` when the client cancels it or
            // the connection ends; the approval wait must end then, or a stale prompt could still be allowed.
            .handle_call_until(&request.name, request.arguments, context.ct.cancelled())
            .await
            .map(Into::into)
    }
}

async fn reply<W: AsyncWrite + Unpin>(w: &mut W, line: &str) {
    let _ = w.write_all(format!("{line}\n").as_bytes()).await;
    let _ = w.flush().await;
}

/// Reads the preamble line: at most 256 bytes, 5 seconds, exact format. Returns the token.
async fn read_preamble<R: AsyncRead + Unpin>(r: &mut BufReader<R>) -> Option<String> {
    let mut line = Vec::new();
    let read = tokio::time::timeout(PREAMBLE_TIMEOUT, async {
        let mut limited = (&mut *r).take(PREAMBLE_MAX);
        limited.read_until(b'\n', &mut line).await
    })
    .await;
    if !matches!(read, Ok(Ok(n)) if n > 0) || line.last() != Some(&b'\n') {
        return None;
    }
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    let text = std::str::from_utf8(&line).ok()?;
    let token = text.strip_prefix(PREAMBLE_PREFIX)?;
    let ok = !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then(|| token.to_string())
}

/// Serves one connection until either side ends it. `slot` is the connection's place under the cap.
pub async fn serve_connection<S, B, G>(stream: S, svc: &Services<B, G>, slot: Slot)
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    B: Backend,
    G: Gate,
{
    serve_connection_with(stream, svc, slot, async {}).await;
}

/// [`serve_connection`] that awaits `gap` between the token check and the registration of the connection (tests
/// change the integration there).
pub(crate) async fn serve_connection_with<S, B, G>(
    stream: S,
    svc: &Services<B, G>,
    slot: Slot,
    gap: impl std::future::Future<Output = ()>,
) where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    B: Backend,
    G: Gate,
{
    let _slot = slot;
    let (read, mut write) = tokio::io::split(stream);
    let mut read = BufReader::new(CappedRead::new(read, MAX_LINE));
    let Some(token) = read_preamble(&mut read).await else {
        reply(&mut write, "ERR protocol").await;
        return;
    };
    let hashes = match svc.core.ai_token_hashes().await {
        Ok(h) => h,
        Err(_) => {
            reply(&mut write, "ERR internal").await;
            return;
        }
    };
    let integration_id = match match_token(&hashes, &token) {
        Ok(id) => id,
        Err(true) => {
            reply(&mut write, "ERR revoked").await;
            return;
        }
        Err(false) => {
            reply(&mut write, "ERR unknown").await;
            return;
        }
    };
    let (name, client_kind) = svc
        .core
        .ai_integration(&integration_id)
        .await
        .map(|i| (super::approvals::clean(&i.name, 80), i.client))
        .unwrap_or_default();
    reply(&mut write, &format!("OK {name}")).await;
    let _ = svc.core.ai_integration_touch(&integration_id).await;

    gap.await;
    let ct = CancellationToken::new();
    let _registration = svc.conns.register(&integration_id, ct.clone());
    svc.events.changed(&integration_id);
    // Revoked or rotated between the token check and the registration (the close of that revoke or rotation did not
    // see this connection yet): the token must still be this integration's current one, else close now.
    let still_valid = match svc.core.ai_token_hashes().await {
        Ok(hashes) => match_token(&hashes, &token).as_deref() == Ok(integration_id.as_str()),
        Err(_) => false,
    };
    if !still_valid {
        ct.cancel();
    }

    let handler = ConnServer {
        inner: ZeimaServer::new(
            svc.backend.clone(),
            svc.gate.clone(),
            ConnCtx {
                integration_id: integration_id.clone(),
                integration_name: name.clone(),
                client_kind,
            },
        ),
        calls: Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS)),
    };
    let started = tokio::time::timeout(INIT_TIMEOUT, handler.serve_with_ct((read, write), ct.clone())).await;
    if let Ok(Ok(running)) = started {
        let _ = running.waiting().await;
    }
    svc.events.changed(&integration_id);
}

/// Starts and stops the accept loop: it runs only while an integration exists that can connect.
pub struct McpHost<B: Backend, G: Gate> {
    svc: Services<B, G>,
    endpoint: String,
    listener: Mutex<Option<(u64, CancellationToken)>>,
    runs: AtomicU64,
}

impl<B: Backend, G: Gate> McpHost<B, G> {
    pub fn new(svc: Services<B, G>, endpoint: String) -> Arc<Self> {
        Arc::new(Self {
            svc,
            endpoint,
            listener: Mutex::new(None),
            runs: AtomicU64::new(0),
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn conns(&self) -> &Arc<Conns> {
        &self.svc.conns
    }

    pub fn listening(&self) -> bool {
        self.listener.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Call after integrations were created or revoked and once at start-up.
    pub async fn refresh(self: &Arc<Self>) {
        let wanted = self.svc.core.ai_active_integrations().await.unwrap_or(0) > 0;
        let mut current = self.listener.lock().unwrap_or_else(|e| e.into_inner());
        match (wanted, current.is_some()) {
            (true, false) => {
                let ct = CancellationToken::new();
                let run = self.runs.fetch_add(1, Ordering::SeqCst);
                *current = Some((run, ct.clone()));
                let host = self.clone();
                tauri::async_runtime::spawn(async move { host.accept_loop(run, ct).await });
            }
            (false, true) => {
                if let Some((_, ct)) = current.take() {
                    ct.cancel();
                }
                self.svc.conns.close_all();
            }
            _ => {}
        }
    }

    async fn accept_loop(self: Arc<Self>, run: u64, ct: CancellationToken) {
        if let Err(err) = run_accept(&self.endpoint, &self.svc, &ct).await {
            eprintln!("mcp: listener stopped: {err}");
        }
        // Ended by itself (not by `refresh`): forget it so that a later refresh can try again.
        let mut current = self.listener.lock().unwrap_or_else(|e| e.into_inner());
        if current.as_ref().is_some_and(|(r, _)| *r == run) {
            *current = None;
        }
    }
}

/// Handles one accepted stream: a place under the cap (else `ERR busy`), then [`serve_connection`].
pub fn spawn_connection<S, B, G>(stream: S, svc: &Services<B, G>)
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    B: Backend,
    G: Gate,
{
    let svc = svc.clone();
    tauri::async_runtime::spawn(async move {
        match svc.conns.slot() {
            Some(slot) => serve_connection(stream, &svc, slot).await,
            None => {
                let mut stream = stream;
                reply(&mut stream, "ERR busy").await;
            }
        }
    });
}

#[cfg(unix)]
pub(crate) async fn run_accept<B: Backend, G: Gate>(
    endpoint: &str,
    svc: &Services<B, G>,
    ct: &CancellationToken,
) -> io::Result<()> {
    use tokio::net::UnixStream;

    let path = std::path::Path::new(endpoint);
    if path.exists() {
        // Another instance owns it if it answers; otherwise the file is a leftover.
        if UnixStream::connect(path).await.is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another Zeima instance is listening",
            ));
        }
        std::fs::remove_file(path)?;
    }
    let listener = bind_owner_only(path)?;
    loop {
        tokio::select! {
            () = ct.cancelled() => break,
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                spawn_connection(stream, svc);
            }
        }
    }
    drop(listener);
    let _ = std::fs::remove_file(path);
    Ok(())
}

/// The pipe's security descriptor: a protected DACL with one ACE, generic all for exactly this SID.
#[cfg_attr(not(windows), allow(dead_code))]
fn owner_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

#[cfg(test)]
mod sddl_tests {
    #[test]
    fn the_pipe_is_open_to_exactly_one_sid() {
        let sddl = super::owner_sddl("S-1-5-21-111-222-333-1001");
        assert_eq!(sddl, "D:P(A;;GA;;;S-1-5-21-111-222-333-1001)");
        assert!(
            sddl.starts_with("D:P") && sddl.matches("(A;").count() == 1,
            "protected, one allow ACE"
        );
        assert!(
            !sddl.contains(";OW)") && !sddl.contains(";WD)"),
            "not owner-rights, not Everyone"
        );
    }
}

/// Binds the socket inside a folder that only this user can enter, so that nobody else can reach it however
/// briefly its mode is wide before the `chmod`. A folder that belongs to someone else or is open to group or others
/// is refused (nothing is changed in it, and no process-wide umask is touched).
#[cfg(unix)]
fn bind_owner_only(path: &std::path::Path) -> io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let meta = std::fs::symlink_metadata(parent)?;
    // SAFETY: getuid has no preconditions and cannot fail.
    let me = unsafe { libc::getuid() };
    if !meta.is_dir() || meta.uid() != me || meta.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a private folder of this user", parent.display()),
        ));
    }
    let listener = tokio::net::UnixListener::bind(path)?;
    // Belt and braces: the folder already keeps others out.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

#[cfg(unix)]
#[cfg(test)]
mod bind_tests {
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn the_socket_is_only_bound_in_a_private_folder_of_this_user() {
        let dir = std::env::temp_dir().join(format!("zm-b-{}", &zeima_core::ids::new_id()[24..]));
        zeima_core::fsperm::private_dir(&dir).unwrap();
        let path = dir.join("s.sock");
        let listener = super::bind_owner_only(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(listener);
        std::fs::remove_file(&path).unwrap();
        // A folder open to others is refused, and nothing is created in it.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Err(err) = super::bind_owner_only(&path) else {
            panic!("refused")
        };
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!path.exists());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(super::bind_owner_only(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(windows)]
pub(crate) async fn run_accept<B: Backend, G: Gate>(
    endpoint: &str,
    svc: &Services<B, G>,
    ct: &CancellationToken,
) -> io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let mut attrs = pipe_security::OwnerOnly::new()?;
    let mut first = true;
    loop {
        let mut options = ServerOptions::new();
        options.reject_remote_clients(true).first_pipe_instance(first);
        // SAFETY: `attrs` outlives the call and holds a valid SECURITY_ATTRIBUTES.
        let server = unsafe { options.create_with_security_attributes_raw(endpoint, attrs.as_raw()) }?;
        first = false;
        tokio::select! {
            () = ct.cancelled() => break,
            connected = server.connect() => {
                connected?;
                spawn_connection(server, svc);
            }
        }
    }
    drop(attrs);
    Ok(())
}

/// Security descriptor for the named pipe: full control for the owner only (not the default DACL, which lets
/// Everyone read).
#[cfg(windows)]
mod pipe_security {
    use std::ffi::c_void;
    use std::io;

    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// The string form of the SID of the user this process runs as.
    fn current_user_sid() -> io::Result<String> {
        // SAFETY: every pointer is valid for its call; handles and the returned string are released below.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            let got = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
            CloseHandle(token);
            if got == 0 {
                return Err(io::Error::last_os_error());
            }
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut n = 0;
            while *text.add(n) != 0 {
                n += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text.cast());
            Ok(sid)
        }
    }

    pub struct OwnerOnly {
        descriptor: PSECURITY_DESCRIPTOR,
        attrs: SECURITY_ATTRIBUTES,
    }

    // SAFETY: the descriptor is plain memory owned by this value.
    unsafe impl Send for OwnerOnly {}

    impl OwnerOnly {
        pub fn new() -> io::Result<Self> {
            // Protected DACL, one ACE: generic all for the user this process runs as (by SID: "OW", OWNER RIGHTS,
            // would also depend on who the pipe's owner turns out to be, e.g. Administrators for an elevated process).
            let sddl: Vec<u16> = super::owner_sddl(&current_user_sid()?)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: valid NUL-terminated string and out pointer.
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                descriptor,
                attrs: SECURITY_ATTRIBUTES {
                    nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: descriptor,
                    bInheritHandle: 0,
                },
            })
        }

        pub fn as_raw(&mut self) -> *mut c_void {
            (&mut self.attrs as *mut SECURITY_ATTRIBUTES).cast()
        }
    }

    impl Drop for OwnerOnly {
        fn drop(&mut self) {
            // SAFETY: allocated by the conversion function above, freed once.
            unsafe { LocalFree(self.descriptor) };
        }
    }
}
