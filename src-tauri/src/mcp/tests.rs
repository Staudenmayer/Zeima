//! Listener authentication and limits, and the whole path: rmcp client ->
//! bridge -> real Unix socket -> listener -> ZeimaServer -> temp Core.

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, ClientConfig, Implementation, ProtocolVersion};
use rmcp::{ClientHandler, ServiceExt};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

use super::approvals::{ApprovalRequest, ApprovalUi, DesktopGate};
use super::backend::tests::{fixture, Fixture, SharedHost};
use super::backend::CoreBackend;
use super::bridge::{self, BridgeError, LaunchPolicy};
use super::listener::{
    match_token, new_token, run_accept, serve_connection, serve_connection_with, token_hash, CappedRead,
    ConnEvents, Conns, Services, MAX_CONNECTIONS, MAX_LINE,
};

struct NoUi;

impl ApprovalUi for NoUi {
    fn requested(&self, _: &ApprovalRequest, _: usize) {}
    fn resolved(&self, _: &str, _: usize) {}
    fn activity(&self, _: &str) {}
}

impl ConnEvents for NoUi {
    fn changed(&self, _: &str) {}
}

type TestServices = Services<CoreBackend<SharedHost>, DesktopGate<NoUi>>;

fn services(f: &Fixture) -> TestServices {
    services_with_timeout(f, Duration::from_millis(300))
}

fn services_with_timeout(f: &Fixture, timeout: Duration) -> TestServices {
    let core = f.host.state.core.clone();
    Services {
        core: core.clone(),
        backend: Arc::new(CoreBackend::new(SharedHost(f.host.clone()))),
        gate: Arc::new(DesktopGate::with_timing(
            core,
            Arc::new(NoUi),
            timeout,
            Duration::ZERO,
        )),
        conns: Arc::new(Conns::default()),
        events: Arc::new(NoUi),
    }
}

/// An integration whose resources all get the same three decisions (read, write, delete).
async fn integration(f: &Fixture, policy: (&str, &str, &str)) -> (String, String) {
    use zeima_mcp::{Decision, PolicyMatrix, Resource, ResourcePolicy};
    let d = |s: &str| match s {
        "allow" => Decision::Allow,
        "ask" => Decision::Ask,
        _ => Decision::Deny,
    };
    let matrix = PolicyMatrix::from_cells(Resource::ALL.into_iter().map(|resource| ResourcePolicy {
        resource,
        read: d(policy.0),
        write: d(policy.1),
        delete: d(policy.2),
        always_allow_write: false,
    }));
    let token = new_token();
    let i = f
        .host
        .state
        .core
        .ai_integration_create(
            "claude_code",
            "Claude Code",
            &token_hash(&token),
            &super::approvals::cells_of(&matrix),
            super::approvals::legacy_of(&matrix),
        )
        .await
        .unwrap();
    (i.id, token)
}

/// A connection to `serve_connection` over an in-memory stream; returns the client end.
fn connect(svc: &TestServices) -> tokio::io::DuplexStream {
    let (client, server) = tokio::io::duplex(8 * 1024 * 1024);
    let svc = svc.clone();
    tokio::spawn(async move {
        let slot = svc.conns.slot().expect("slot");
        serve_connection(server, &svc, slot).await;
    });
    client
}

async fn first_line(client: &mut tokio::io::DuplexStream) -> String {
    let mut reader = BufReader::new(&mut *client);
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(30), reader.read_line(&mut line))
        .await
        .expect("an answer")
        .unwrap();
    line.trim_end().to_string()
}

#[test]
fn tokens_are_long_random_and_matched_in_constant_time() {
    let a = new_token();
    assert!(a.starts_with("zmcp_") && a.len() == 5 + 43, "{a}");
    assert_ne!(a, new_token());
    let hashes = vec![
        ("one".to_string(), token_hash("zmcp_one"), false),
        ("two".to_string(), token_hash("zmcp_two"), true),
    ];
    assert_eq!(match_token(&hashes, "zmcp_one"), Ok("one".to_string()));
    assert_eq!(match_token(&hashes, "zmcp_two"), Err(true));
    assert_eq!(match_token(&hashes, "zmcp_three"), Err(false));
    assert_eq!(match_token(&[], "x"), Err(false));
}

#[tokio::test]
async fn a_bad_token_is_rejected_and_the_connection_closed() {
    let f = fixture().await;
    let svc = services(&f);
    let (id, token) = integration(&f, ("allow", "ask", "ask")).await;

    let mut c = connect(&svc);
    c.write_all(b"ZEIMA-MCP 1 zmcp_not-a-token\n").await.unwrap();
    assert_eq!(first_line(&mut c).await, "ERR unknown");
    let mut rest = Vec::new();
    assert_eq!(
        c.read_to_end(&mut rest).await.unwrap(),
        0,
        "closed after the refusal"
    );

    // Wrong version / garbage.
    let mut c = connect(&svc);
    c.write_all(b"HELLO\n").await.unwrap();
    assert_eq!(first_line(&mut c).await, "ERR protocol");

    // Revoked.
    f.host.state.core.ai_integration_revoke(&id).await.unwrap();
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    assert_eq!(first_line(&mut c).await, "ERR revoked");
}

#[tokio::test]
async fn deleting_an_integration_closes_its_connection_and_its_token_is_unknown() {
    let f = fixture().await;
    let svc = services(&f);
    let (id, token) = integration(&f, ("allow", "ask", "ask")).await;
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    assert!(first_line(&mut c).await.starts_with("OK"));

    // What `mcp_integration_delete` does, in its order.
    let core = &f.host.state.core;
    core.ai_integration_delete(&id).await.unwrap();
    svc.conns.close_integration(&id);
    svc.gate.withdraw_integration(&id);

    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut rest))
        .await
        .expect("the live connection is closed")
        .unwrap();
    // The old token matches nothing any more (not even as "revoked").
    let hashes = core.ai_token_hashes().await.unwrap();
    assert!(hashes.iter().all(|(i, _, _)| i != &id));
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    assert_eq!(first_line(&mut c).await, "ERR unknown");
}

#[tokio::test]
async fn regenerating_rejects_the_old_token_closes_live_connections_and_accepts_the_new_one() {
    let f = fixture().await;
    let svc = services(&f);
    let (id, old) = integration(&f, ("allow", "ask", "ask")).await;
    let mut live = connect(&svc);
    live.write_all(format!("ZEIMA-MCP 1 {old}\n").as_bytes())
        .await
        .unwrap();
    assert!(first_line(&mut live).await.starts_with("OK"));

    // What `mcp_integration_regenerate` does, in its order.
    let core = &f.host.state.core;
    let new = new_token();
    core.ai_integration_set_token(&id, &token_hash(&new))
        .await
        .unwrap();
    svc.conns.close_integration(&id);
    svc.gate.withdraw_integration(&id);

    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), live.read_to_end(&mut rest))
        .await
        .expect("the live connection is closed")
        .unwrap();
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {old}\n").as_bytes())
        .await
        .unwrap();
    assert_eq!(first_line(&mut c).await, "ERR unknown");
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {new}\n").as_bytes())
        .await
        .unwrap();
    assert!(first_line(&mut c).await.starts_with("OK"));
}

#[tokio::test]
async fn a_legacy_revoked_integration_stays_rejected_until_it_is_regenerated() {
    let f = fixture().await;
    let svc = services(&f);
    let (id, token) = integration(&f, ("allow", "ask", "ask")).await;
    let core = &f.host.state.core;
    // A database from before revoking was removed: `revoked_at` is set.
    core.ai_integration_revoke(&id).await.unwrap();
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    assert_eq!(first_line(&mut c).await, "ERR revoked");
    // Regenerate re-activates it with a new token; the old token stays dead.
    let new = new_token();
    core.ai_integration_set_token(&id, &token_hash(&new))
        .await
        .unwrap();
    assert!(core.ai_integration(&id).await.unwrap().revoked_at.is_none());
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {new}\n").as_bytes())
        .await
        .unwrap();
    assert!(first_line(&mut c).await.starts_with("OK"));
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    assert_eq!(first_line(&mut c).await, "ERR unknown");
}

#[tokio::test]
async fn an_oversized_preamble_is_closed() {
    let f = fixture().await;
    let svc = services(&f);
    let mut c = connect(&svc);
    c.write_all(&vec![b'a'; 4096]).await.unwrap();
    assert_eq!(first_line(&mut c).await, "ERR protocol");
}

#[tokio::test]
async fn a_silent_connection_is_closed_after_the_preamble_timeout() {
    let f = fixture().await;
    let svc = services(&f);
    // Only now: a paused clock would run the database pool's timeouts out during set-up.
    tokio::time::pause();
    let mut c = connect(&svc);
    // Nothing is sent; the server gives up after 5 seconds (the clock is paused: it runs ahead by itself).
    assert_eq!(first_line(&mut c).await, "ERR protocol");
}

#[tokio::test]
async fn at_most_sixteen_connections() {
    let conns = Arc::new(Conns::default());
    let slots: Vec<_> = (0..MAX_CONNECTIONS).map(|_| conns.slot().unwrap()).collect();
    assert!(conns.slot().is_none());
    drop(slots);
    assert!(conns.slot().is_some());
}

#[tokio::test]
async fn an_oversized_line_closes_the_connection() {
    let (mut tx, rx) = tokio::io::duplex(2 * MAX_LINE);
    let mut capped = CappedRead::new(rx, MAX_LINE);
    tx.write_all(&vec![b'x'; MAX_LINE]).await.unwrap();
    // Exactly the cap, then a newline: fine.
    tx.write_all(b"\n").await.unwrap();
    let mut buf = vec![0u8; MAX_LINE + 1];
    capped.read_exact(&mut buf).await.unwrap();
    tx.write_all(&vec![b'y'; MAX_LINE + 1]).await.unwrap();
    let mut sink = vec![0u8; MAX_LINE + 1];
    let err = capped.read_exact(&mut sink).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn an_oversized_message_ends_an_authenticated_connection() {
    let f = fixture().await;
    let svc = services(&f);
    let (_, token) = integration(&f, ("allow", "ask", "ask")).await;
    let mut c = connect(&svc);
    c.write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    let mut reader = BufReader::new(&mut c);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("OK Claude Code"), "{line}");
    // 1 MiB + 1 byte without a newline.
    let big = vec![b'z'; MAX_LINE + 1];
    let _ = reader.get_mut().write_all(&big).await;
    let mut rest = Vec::new();
    let n = tokio::time::timeout(Duration::from_secs(5), reader.read_to_end(&mut rest))
        .await
        .expect("closed");
    assert!(n.is_ok());
}

struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        let mut c = ClientConfig::default();
        c.protocol_version = ProtocolVersion::V_2025_11_25;
        c.client_info = Implementation::new("test-client", "0.0.0");
        c
    }
}

fn args(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    v.as_object().unwrap().clone()
}

fn socket_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("zm-{}", &zeima_core::ids::new_id()[24..]));
    zeima_core::fsperm::private_dir(&dir).unwrap();
    dir
}

#[tokio::test]
async fn end_to_end_over_a_real_socket_through_the_bridge() {
    use std::os::unix::fs::PermissionsExt;

    let f = fixture().await;
    let svc = services(&f);
    let (id, token) = integration(&f, ("allow", "allow", "ask")).await;
    let dir = socket_dir();
    let endpoint = dir.join("mcp.sock").to_string_lossy().into_owned();
    let ct = CancellationToken::new();
    let accept = {
        let (endpoint, svc, ct) = (endpoint.clone(), svc.clone(), ct.clone());
        tokio::spawn(async move { run_accept(&endpoint, &svc, &ct).await })
    };
    for _ in 0..100 {
        if std::path::Path::new(&endpoint).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        std::fs::metadata(&endpoint).unwrap().permissions().mode() & 0o777,
        0o600,
        "the socket is owner-only"
    );

    // The bridge with in-memory stdin/stdout, the MCP client on the other ends.
    let (client_out, bridge_in) = tokio::io::duplex(1024 * 1024);
    let (bridge_out, client_in) = tokio::io::duplex(1024 * 1024);
    let bridge = {
        let (endpoint, token) = (endpoint.clone(), token.clone());
        tokio::spawn(async move {
            bridge::run(&endpoint, &token, bridge_in, bridge_out, LaunchPolicy::Never).await
        })
    };
    let client = Client.serve((client_in, client_out)).await.expect("client init");
    assert_eq!(
        client.peer_info().unwrap().server_info.as_ref().unwrap().name,
        "zeima"
    );

    let tools = client.list_all_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "delete_entries"));

    // A read.
    let r = client
        .call_tool(CallToolRequestParams::new("get_context"))
        .await
        .unwrap();
    assert_ne!(r.is_error, Some(true));
    let sc = r.structured_content.unwrap();
    assert_eq!(sc["workspaces"].as_array().unwrap().len(), 1);

    // A write (policy allow) lands in the database.
    let r = client
        .call_tool(
            CallToolRequestParams::new("create_entry").with_arguments(args(json!({
                "activityId": f.activity,
                "start": "2026-12-01T09:00:00+00:00",
                "end": "2026-12-01T10:30:00+00:00",
                "note": "via mcp"
            }))),
        )
        .await
        .unwrap();
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let entry_id = r.structured_content.unwrap()["id"].as_str().unwrap().to_string();
    assert!(f.host.state.core.get_entry(&entry_id).await.is_ok());
    assert!(
        f.host.changes.lock().unwrap().iter().any(|k| !k.is_empty()),
        "the UI is told"
    );
    let r = client
        .call_tool(
            CallToolRequestParams::new("list_entries")
                .with_arguments(args(json!({"from": "2026-12-01", "to": "2026-12-01"}))),
        )
        .await
        .unwrap();
    assert_eq!(
        r.structured_content.unwrap()["entries"].as_array().unwrap().len(),
        1
    );

    // A delete asks; nobody answers: denied after the (short) timeout, nothing deleted.
    let r = client
        .call_tool(
            CallToolRequestParams::new("delete_entries").with_arguments(args(json!({ "ids": [entry_id] }))),
        )
        .await
        .unwrap();
    assert_eq!(r.is_error, Some(true));
    assert!(f.host.state.core.get_entry(&entry_id).await.is_ok());

    // Audit: one row per outcome, the reads coalesced.
    let rows = f
        .host
        .state
        .core
        .ai_audit_list(Some(&id), None, 50)
        .await
        .unwrap();
    assert!(rows
        .iter()
        .any(|r| r.tool == "create_entry" && r.outcome == "allowed"));
    assert!(rows
        .iter()
        .any(|r| r.tool == "delete_entries" && r.outcome == "timeout"));
    assert!(rows
        .iter()
        .any(|r| r.tool == "get_context" && r.outcome == "allowed"));

    // Revoking closes the live connection.
    assert_eq!(svc.conns.connected(), vec![id.clone()]);
    f.host.state.core.ai_integration_revoke(&id).await.unwrap();
    svc.conns.close_integration(&id);
    let ended = tokio::time::timeout(Duration::from_secs(5), bridge)
        .await
        .expect("bridge ends")
        .unwrap();
    assert!(ended.is_err(), "the app closed the connection");
    drop(client);

    ct.cancel();
    accept.await.unwrap().unwrap();
    assert!(
        !std::path::Path::new(&endpoint).exists(),
        "the socket file is removed"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_second_listener_does_not_take_over_a_live_socket_but_replaces_a_stale_one() {
    let f = fixture().await;
    let svc = services(&f);
    let dir = socket_dir();
    let endpoint = dir.join("mcp.sock").to_string_lossy().into_owned();
    // A leftover file nobody listens on.
    std::fs::write(&endpoint, b"").unwrap();
    let ct = CancellationToken::new();
    let first = {
        let (endpoint, svc, ct) = (endpoint.clone(), svc.clone(), ct.clone());
        tokio::spawn(async move { run_accept(&endpoint, &svc, &ct).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(tokio::net::UnixStream::connect(&endpoint).await.is_ok());
    let second = run_accept(&endpoint, &svc, &CancellationToken::new()).await;
    assert_eq!(second.unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
    ct.cancel();
    first.await.unwrap().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_bridge_reports_a_missing_app_and_a_rejected_token() {
    let dir = socket_dir();
    let endpoint = dir.join("none.sock").to_string_lossy().into_owned();
    let (_a, stdin) = tokio::io::duplex(64);
    let (stdout, _b) = tokio::io::duplex(64);
    let err = bridge::run(&endpoint, "zmcp_x", stdin, stdout, LaunchPolicy::Never)
        .await
        .unwrap_err();
    assert!(matches!(err, BridgeError::NotRunning));
    // With launching: `true` starts, exits, and nothing ever listens.
    let (_a, stdin) = tokio::io::duplex(64);
    let (stdout, _b) = tokio::io::duplex(64);
    let err = bridge::run(
        &endpoint,
        "zmcp_x",
        stdin,
        stdout,
        LaunchPolicy::StartApp {
            exe: "true".into(),
            wait: Duration::from_millis(600),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, BridgeError::NotRunning));
    // A token with a newline never reaches the wire.
    let (_a, stdin) = tokio::io::duplex(64);
    let (stdout, _b) = tokio::io::duplex(64);
    let err = bridge::run(&endpoint, "a\nb", stdin, stdout, LaunchPolicy::Never)
        .await
        .unwrap_err();
    assert!(matches!(err, BridgeError::Rejected(_)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_client_that_goes_away_withdraws_its_prompt_and_nothing_runs() {
    let f = fixture().await;
    // Long timeout: only the cancellation can end the wait, and no answer is ever given.
    let svc = services_with_timeout(&f, Duration::from_secs(60));
    let (id, token) = integration(&f, ("allow", "ask", "ask")).await;
    let dir = socket_dir();
    let endpoint = dir.join("mcp.sock").to_string_lossy().into_owned();
    let ct = CancellationToken::new();
    let accept = {
        let (endpoint, svc, ct) = (endpoint.clone(), svc.clone(), ct.clone());
        tokio::spawn(async move { run_accept(&endpoint, &svc, &ct).await })
    };
    for _ in 0..100 {
        if std::path::Path::new(&endpoint).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (client_out, bridge_in) = tokio::io::duplex(1024 * 1024);
    let (bridge_out, client_in) = tokio::io::duplex(1024 * 1024);
    let bridge = {
        let (endpoint, token) = (endpoint.clone(), token.clone());
        tokio::spawn(async move {
            bridge::run(&endpoint, &token, bridge_in, bridge_out, LaunchPolicy::Never).await
        })
    };
    let client = Client.serve((client_in, client_out)).await.expect("client init");
    let activity = f.activity.clone();
    let call = tokio::spawn(async move {
        client
            .call_tool(
                CallToolRequestParams::new("create_entry").with_arguments(args(json!({
                    "activityId": activity,
                    "start": "2026-12-01T09:00:00+00:00",
                    "end": "2026-12-01T10:30:00+00:00",
                }))),
            )
            .await
    });
    wait_for(|| svc.gate.pending().len() == 1).await;

    // The AI app goes away while the prompt is on screen (dropping the client closes the connection).
    call.abort();
    let _ = call.await;
    wait_for(|| svc.gate.pending().is_empty()).await;

    let entries = || async {
        f.host
            .state
            .core
            .list_entries(zeima_core::summary::Range {
                from: 0,
                to: i64::MAX,
            })
            .await
            .unwrap()
            .len()
    };
    assert_eq!(entries().await, 0, "the write never ran");
    // Audited as cancelled (not as an approval, a denial by the person or an error).
    let mut outcome = None;
    for _ in 0..200 {
        let rows = f
            .host
            .state
            .core
            .ai_audit_list(Some(&id), None, 50)
            .await
            .unwrap();
        outcome = rows
            .iter()
            .find(|r| r.tool == "create_entry")
            .map(|r| r.outcome.clone());
        if outcome.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(outcome.as_deref(), Some("cancelled"));
    assert_eq!(entries().await, 0);

    let _ = bridge.await;
    ct.cancel();
    accept.await.unwrap().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

async fn wait_for(mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached in time");
}

#[tokio::test]
async fn a_token_rotated_while_the_connection_was_being_set_up_is_closed() {
    let f = fixture().await;
    let svc = services(&f);
    let (id, token) = integration(&f, ("allow", "ask", "ask")).await;
    let (mut client, server) = tokio::io::duplex(1024 * 1024);
    let core = f.host.state.core.clone();
    let task = {
        let (svc, id) = (svc.clone(), id.clone());
        tokio::spawn(async move {
            let slot = svc.conns.slot().expect("slot");
            // The rotation (and its close of live connections) happens before this connection is registered.
            let conns = svc.conns.clone();
            let gap = async move {
                core.ai_integration_set_token(&id, &token_hash(&new_token()))
                    .await
                    .unwrap();
                conns.close_integration(&id);
            };
            serve_connection_with(server, &svc, slot, gap).await;
        })
    };
    client
        .write_all(format!("ZEIMA-MCP 1 {token}\n").as_bytes())
        .await
        .unwrap();
    let mut reader = BufReader::new(&mut client);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("OK"), "{line}");
    // The server side ends by itself: the old token must not keep a connection.
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the connection is closed")
        .unwrap();
}

/// Counts the "activity" notifications the settings page listens to (`McpActivity`).
#[derive(Default)]
struct CountingUi(std::sync::atomic::AtomicUsize);

impl ApprovalUi for CountingUi {
    fn requested(&self, _: &ApprovalRequest, _: usize) {}
    fn resolved(&self, _: &str, _: usize) {}
    fn activity(&self, _: &str) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn real_tool_calls_appear_in_the_activity_log_in_order_and_notify_the_ui() {
    use zeima_mcp::{ConnCtx, ZeimaServer};

    let f = fixture().await;
    let core = f.host.state.core.clone();
    let (id, _) = integration(&f, ("allow", "allow", "ask")).await;
    let (other_id, _) = integration(&f, ("allow", "allow", "ask")).await;
    let ui = Arc::new(CountingUi::default());
    let gate = Arc::new(DesktopGate::with_timing(
        core.clone(),
        ui.clone(),
        Duration::from_millis(300),
        Duration::ZERO,
    ));
    let backend = Arc::new(CoreBackend::new(SharedHost(f.host.clone())));
    let server = ZeimaServer::new(
        backend.clone(),
        gate.clone(),
        ConnCtx {
            integration_id: id.clone(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    let other = ZeimaServer::new(
        backend,
        gate,
        ConnCtx {
            integration_id: other_id.clone(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    let call = |s: &'static str, a: serde_json::Value| (s, a.as_object().cloned());

    // The activities catalogue (the `list_activities` tool) returns real data.
    let (name, a) = call("list_activities", json!({}));
    let r = server.handle_call(name, a).await.unwrap();
    assert_ne!(r.is_error, Some(true));
    let listed = r.structured_content.unwrap();
    assert_eq!(listed["activities"][0]["name"], "Work");
    assert_eq!(listed["activities"][0]["id"], f.activity.as_str());

    // A write and then more reads.
    let (name, a) = call("create_task", json!({"title": "From the AI"}));
    let r = server.handle_call(name, a).await.unwrap();
    assert_ne!(r.is_error, Some(true), "{r:?}");
    for _ in 0..3 {
        server.handle_call("list_projects", None).await.unwrap();
    }
    other.handle_call("get_context", None).await.unwrap();
    assert_eq!(
        ui.0.load(std::sync::atomic::Ordering::SeqCst),
        6,
        "one event per call"
    );

    // What `mcpAuditList` returns for this integration only: newest first, reads coalesced.
    let rows = core.ai_audit_list(Some(&id), None, 20).await.unwrap();
    let got: Vec<(&str, &str, &str, u32)> = rows
        .iter()
        .map(|r| (r.tool.as_str(), r.category.as_str(), r.outcome.as_str(), r.count))
        .collect();
    assert_eq!(
        got,
        vec![
            ("list_projects", "read", "allowed", 3),
            ("create_task", "write", "allowed", 1),
            ("list_activities", "read", "allowed", 1),
        ]
    );
    assert!(rows.iter().all(|r| r.integration_id == id));
    assert!(
        rows.iter().all(|r| r.ts > 1_600_000_000_000),
        "ms, not seconds: {}",
        rows[0].ts
    );
    assert_eq!(rows[1].affected_ids.len(), 1);
    assert_eq!(rows[1].ws_id.as_deref(), Some(f.ws.id.as_str()));
    assert!(rows[1].summary.starts_with("Create the task \"From the AI\""));
    let theirs = core.ai_audit_list(Some(&other_id), None, 20).await.unwrap();
    assert_eq!(theirs.len(), 1);

    // Paging with the command's cursor (ts, id) walks the same rows once, also when they share a millisecond.
    let mut seen = Vec::new();
    let mut before: Option<(i64, String)> = None;
    loop {
        let page = core
            .ai_audit_page(Some(&id), before.as_ref().map(|(t, i)| (*t, i.as_str())), 1)
            .await
            .unwrap();
        let Some(last) = page.last() else { break };
        before = Some((last.ts, last.id.clone()));
        seen.push(page[0].tool.clone());
    }
    assert_eq!(seen, ["list_projects", "create_task", "list_activities"]);
}
