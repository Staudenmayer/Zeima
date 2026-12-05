//! `zeima --mcp-stdio --endpoint <path>`: the process an AI client starts.
//! It copies bytes between its stdin/stdout and the running app's local
//! socket and understands nothing of MCP. It runs before any Tauri setup and
//! must never write anything to stdout except bridged bytes.
//!
//! Keep this module free of app types: it is meant to be movable into its
//! own console-subsystem binary (see "Windows" in docs/mcp-design.md: the
//! release app is a GUI-subsystem executable, and standard handles of such a
//! process are not guaranteed to be usable when a client starts it).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const PREAMBLE_PREFIX: &str = "ZEIMA-MCP 1 ";
const REPLY_MAX: u64 = 256;
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_EVERY: Duration = Duration::from_millis(250);
pub const START_WAIT: Duration = Duration::from_secs(20);

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type Conn = Box<dyn Stream>;

#[derive(Debug, Clone)]
pub enum LaunchPolicy {
    /// Start the app (`--minimized`) when nothing listens, then retry for `wait`.
    StartApp {
        exe: PathBuf,
        wait: Duration,
    },
    Never,
}

#[derive(Debug)]
pub enum BridgeError {
    /// The app is not running and could not be started.
    NotRunning,
    /// The app refused the token (`revoked`, `unknown`, ...).
    Rejected(String),
    Protocol(String),
    Io(std::io::Error),
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("Zeima is not running and could not be started"),
            Self::Rejected(reason) => match reason.as_str() {
                "revoked" | "unknown" => f.write_str(
                    "This Zeima integration was removed; set it up again in Zeima > Settings > AI integrations",
                ),
                "busy" => f.write_str("Zeima has too many AI connections open"),
                other => write!(f, "Zeima refused the connection ({other})"),
            },
            Self::Protocol(m) => write!(f, "unexpected answer from Zeima: {m}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for BridgeError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// The listener must belong to the same user as this process: the token is sent right after connecting, and
/// whoever created the socket (or the folder it lives in) first would otherwise receive it.
#[cfg(unix)]
fn check_peer_uid(stream: &tokio::net::UnixStream, expected: u32) -> std::io::Result<()> {
    let peer = stream.peer_cred()?.uid();
    if peer == expected {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the Zeima socket belongs to another user",
        ))
    }
}

#[cfg(unix)]
async fn connect_once(endpoint: &str) -> std::io::Result<Conn> {
    let stream = tokio::net::UnixStream::connect(endpoint).await?;
    // SAFETY: getuid has no preconditions and cannot fail.
    check_peer_uid(&stream, unsafe { libc::getuid() })?;
    Ok(Box::new(stream))
}

#[cfg(all(test, unix))]
mod peer_tests {
    #[tokio::test]
    async fn only_a_listener_of_the_same_user_is_trusted() {
        let dir = std::env::temp_dir().join(format!("zm-p-{}", &zeima_core::ids::new_id()[24..]));
        zeima_core::fsperm::private_dir(&dir).unwrap();
        let path = dir.join("s.sock");
        let _listener = tokio::net::UnixListener::bind(&path).unwrap();
        let stream = tokio::net::UnixStream::connect(&path).await.unwrap();
        // SAFETY: getuid cannot fail.
        let me = unsafe { libc::getuid() };
        super::check_peer_uid(&stream, me).unwrap();
        let err = super::check_peer_uid(&stream, me + 1).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        // And the bridge refuses to hand a token to such a peer: connect_once uses the same check.
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(windows)]
async fn connect_once(endpoint: &str) -> std::io::Result<Conn> {
    use tokio::net::windows::named_pipe::ClientOptions;
    // ERROR_PIPE_BUSY: all instances are in use for a moment.
    const PIPE_BUSY: i32 = 231;
    loop {
        match ClientOptions::new().open(endpoint) {
            Ok(client) => {
                pipe_owner::check(&client)?;
                return Ok(Box::new(client));
            }
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            Err(e) => return Err(e),
        }
    }
}

/// Connects, starting the app once if nothing answers.
pub async fn connect(endpoint: &str, launch: &LaunchPolicy) -> Result<Conn, BridgeError> {
    if let Ok(conn) = connect_once(endpoint).await {
        return Ok(conn);
    }
    let LaunchPolicy::StartApp { exe, wait } = launch else {
        return Err(BridgeError::NotRunning);
    };
    // Only now: starting a second copy of a running app would raise its main window.
    spawn_app(exe).map_err(|e| {
        eprintln!("zeima: could not start {}: {e}", exe.display());
        BridgeError::NotRunning
    })?;
    let deadline = Instant::now() + *wait;
    while Instant::now() < deadline {
        tokio::time::sleep(RETRY_EVERY).await;
        if let Ok(conn) = connect_once(endpoint).await {
            return Ok(conn);
        }
    }
    Err(BridgeError::NotRunning)
}

fn spawn_app(exe: &std::path::Path) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--minimized")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: a Ctrl-C in the client's terminal must not stop the app.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0208);
    }
    cmd.spawn().map(|_| ())
}

/// Sends the preamble and reads the answer. Returns the integration's display name.
async fn handshake(conn: &mut Conn, token: &str) -> Result<(String, Vec<u8>), BridgeError> {
    conn.write_all(format!("{PREAMBLE_PREFIX}{token}\n").as_bytes())
        .await?;
    conn.flush().await?;
    let mut reader = BufReader::new(&mut *conn);
    let mut line = Vec::new();
    let read = tokio::time::timeout(REPLY_TIMEOUT, async {
        let mut limited = (&mut reader).take(REPLY_MAX);
        limited.read_until(b'\n', &mut line).await
    })
    .await;
    match read {
        Ok(Ok(n)) if n > 0 && line.last() == Some(&b'\n') => {}
        Ok(Ok(_)) => return Err(BridgeError::Protocol("no answer".into())),
        Ok(Err(e)) => return Err(e.into()),
        Err(_) => return Err(BridgeError::Protocol("timed out".into())),
    }
    // Nothing follows `OK` before the client speaks, but keep what the buffer holds just in case.
    let extra = reader.buffer().to_vec();
    let text = String::from_utf8_lossy(&line).trim_end().to_string();
    if let Some(name) = text.strip_prefix("OK") {
        return Ok((name.trim().to_string(), extra));
    }
    match text.strip_prefix("ERR ") {
        Some(reason) => Err(BridgeError::Rejected(reason.to_string())),
        None => Err(BridgeError::Protocol("unrecognized".into())),
    }
}

/// Runs the bridge until stdin ends (`Ok`) or the app closes the connection.
pub async fn run<R, W>(
    endpoint: &str,
    token: &str,
    mut stdin: R,
    mut stdout: W,
    launch: LaunchPolicy,
) -> Result<(), BridgeError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(BridgeError::Rejected("unknown".into()));
    }
    let mut conn = connect(endpoint, &launch).await?;
    let (_name, extra) = handshake(&mut conn, token).await?;
    if !extra.is_empty() {
        stdout.write_all(&extra).await?;
        stdout.flush().await?;
    }
    let (mut from_app, mut to_app) = tokio::io::split(conn);
    let upstream = async {
        let n = tokio::io::copy(&mut stdin, &mut to_app).await;
        let _ = to_app.shutdown().await;
        n
    };
    let downstream = async {
        let n = tokio::io::copy(&mut from_app, &mut stdout).await;
        let _ = stdout.flush().await;
        n
    };
    tokio::pin!(upstream, downstream);
    tokio::select! {
        r = &mut upstream => {
            // The client closed stdin: let the app's last answers through, briefly.
            r?;
            let _ = tokio::time::timeout(Duration::from_secs(1), &mut downstream).await;
            Ok(())
        }
        r = &mut downstream => {
            r?;
            Err(BridgeError::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "Zeima closed the connection",
            )))
        }
    }
}

/// What to start when the app is not running: `$APPIMAGE` on Linux (the running binary of an AppImage lives in a
/// temporary mount), else this executable.
pub fn app_executable() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(image) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(image));
    }
    std::env::current_exe()
}

struct Args {
    endpoint: String,
    launch: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut endpoint = None;
    let mut launch = true;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mcp-stdio" => {}
            "--no-launch" => launch = false,
            "--endpoint" => endpoint = Some(it.next().ok_or("--endpoint needs a value")?.clone()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        endpoint: endpoint.ok_or("--endpoint <path> is required")?,
        launch,
    })
}

/// Entry point of `zeima --mcp-stdio`. Returns the process exit code: 0 clean, 1 app unavailable or other
/// failure, 2 the app refused the token, 64 bad arguments.
pub fn mcp_bridge_main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&args) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("zeima --mcp-stdio: {msg}");
            return 64;
        }
    };
    let Some(token) = std::env::var("ZEIMA_MCP_TOKEN").ok().filter(|t| !t.is_empty()) else {
        eprintln!("zeima --mcp-stdio: ZEIMA_MCP_TOKEN is not set; set the integration up again in Zeima");
        return 2;
    };
    let launch = if args.launch {
        match app_executable() {
            Ok(exe) => LaunchPolicy::StartApp {
                exe,
                wait: START_WAIT,
            },
            Err(_) => LaunchPolicy::Never,
        }
    } else {
        LaunchPolicy::Never
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("zeima --mcp-stdio: {e}");
            return 1;
        }
    };
    let result = runtime.block_on(run(
        &args.endpoint,
        &token,
        tokio::io::stdin(),
        tokio::io::stdout(),
        launch,
    ));
    // The blocking stdin reader cannot be cancelled; do not wait for it.
    runtime.shutdown_background();
    match result {
        Ok(()) => 0,
        Err(err @ BridgeError::Rejected(_)) => {
            eprintln!("zeima --mcp-stdio: {err}");
            2
        }
        Err(err) => {
            eprintln!("zeima --mcp-stdio: {err}");
            1
        }
    }
}

/// Windows: the process serving the pipe must run as the same user as this one, else a pipe another user created
/// first under the predictable name would receive the token.
#[cfg(windows)]
mod pipe_owner {
    use std::io;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this value owns, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// The `TOKEN_USER` buffer of a process token (SID inside).
    fn token_user(process: HANDLE) -> io::Result<Vec<u64>> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: valid process handle and out pointer.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(token);
        let mut len = 0u32;
        // SAFETY: size query; a null buffer of length 0 is allowed.
        unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        // u64 elements: aligned for TOKEN_USER.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: the buffer holds at least `len` bytes.
        if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(buf)
    }

    pub fn check(pipe: &impl AsRawHandle) -> io::Result<()> {
        let mut pid = 0u32;
        // SAFETY: valid pipe handle and out pointer.
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle() as HANDLE, &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: plain call; the result is checked.
        let server = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if server.is_null() {
            return Err(io::Error::last_os_error());
        }
        let server = Handle(server);
        let theirs = token_user(server.0)?;
        // SAFETY: the current-process pseudo handle needs no closing.
        let mine = token_user(unsafe { GetCurrentProcess() })?;
        // SAFETY: both buffers were filled with a TOKEN_USER by GetTokenInformation and outlive the call.
        let same = unsafe {
            let a = &*theirs.as_ptr().cast::<TOKEN_USER>();
            let b = &*mine.as_ptr().cast::<TOKEN_USER>();
            EqualSid(a.User.Sid, b.User.Sid) != 0
        };
        if same {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the Zeima pipe belongs to another user",
            ))
        }
    }
}
