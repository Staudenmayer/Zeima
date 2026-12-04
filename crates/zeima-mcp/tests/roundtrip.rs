//! In-process MCP round trip: rmcp client <-> ZeimaServer over a duplex stream.

mod common;

use std::sync::Arc;

use common::*;
use rmcp::{
    model::{CallToolRequestParams, ClientConfig, Implementation, ProtocolVersion},
    service::RunningService,
    ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt,
};
use serde_json::json;
use zeima_mcp::*;

struct Client(ProtocolVersion);

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        let mut c = ClientConfig::default();
        c.protocol_version = self.0.clone();
        c.client_info = Implementation::new("test-client", "0.0.0");
        c
    }
}

const T0: i64 = 1_796_284_800_000;

async fn connect(
    version: ProtocolVersion,
    gate: FakeGate,
) -> (
    RunningService<RoleClient, Client>,
    Arc<FakeBackend>,
    Arc<FakeGate>,
) {
    let backend = Arc::new(FakeBackend::new(vec![
        entry("e1", T0, 60, "one"),
        entry("e2", T0 + 3_600_000, 30, "two"),
    ]));
    let gate = Arc::new(gate);
    let server = ZeimaServer::new(
        backend.clone(),
        gate.clone(),
        ConnCtx {
            integration_id: "int1".into(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    let (c, s) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let running = server.serve(s).await.expect("server init");
        let _ = running.waiting().await;
    });
    let client = if version == ProtocolVersion::V_2026_07_28 {
        // 2026-07-28 has no initialize handshake: the client discovers instead.
        Client(version)
            .serve_with_lifecycle(
                c,
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .expect("client discover")
    } else {
        Client(version).serve(c).await.expect("client init")
    };
    (client, backend, gate)
}

fn args(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    v.as_object().unwrap().clone()
}

async fn roundtrip(version: ProtocolVersion) {
    let (client, backend, gate) = connect(version.clone(), FakeGate::allow()).await;
    assert_eq!(
        client.peer_info().unwrap().server_info.as_ref().unwrap().name,
        "zeima"
    );

    assert_eq!(client.peer_info().unwrap().protocol_version, version);

    // list tools
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), registry().len());
    let del = tools.iter().find(|t| t.name == "delete_entries").unwrap();
    assert_eq!(del.annotations.as_ref().unwrap().destructive_hint, Some(true));
    assert!(del.output_schema.is_some());
    let ctx = tools.iter().find(|t| t.name == "get_context").unwrap();
    assert_eq!(ctx.annotations.as_ref().unwrap().read_only_hint, Some(true));

    // allowed read
    let r = client
        .call_tool(
            CallToolRequestParams::new("list_entries")
                .with_arguments(args(json!({"from":"2026-12-03","to":"2026-12-03"}))),
        )
        .await
        .unwrap();
    assert_ne!(r.is_error, Some(true));
    let sc = r.structured_content.unwrap();
    assert_eq!(sc["entries"].as_array().unwrap().len(), 2);
    assert_eq!(sc["entries"][0]["id"], "e2");
    assert!(!r.content.is_empty());

    // ask -> approved
    *gate.answer.lock().unwrap() = GateOutcome::Proceed {
        asked: true,
        visible: ResourceSet::ALL,
    };
    let r = client
        .call_tool(
            CallToolRequestParams::new("update_entry")
                .with_arguments(args(json!({"id":"e1","note":"edited"}))),
        )
        .await
        .unwrap();
    assert_ne!(r.is_error, Some(true));
    assert_eq!(backend.entries.lock().unwrap()[0].note, "edited");

    // ask -> denied by the user
    *gate.answer.lock().unwrap() = GateOutcome::Denied {
        reason: DenyReason::User,
    };
    let r = client
        .call_tool(
            CallToolRequestParams::new("update_entry").with_arguments(args(json!({"id":"e1","note":"nope"}))),
        )
        .await
        .unwrap();
    assert_eq!(r.is_error, Some(true));
    assert_eq!(backend.entries.lock().unwrap()[0].note, "edited");

    // denied delete (policy)
    *gate.answer.lock().unwrap() = GateOutcome::Denied {
        reason: DenyReason::Policy,
    };
    let r = client
        .call_tool(
            CallToolRequestParams::new("delete_entries").with_arguments(args(json!({"ids":["e1","e2"]}))),
        )
        .await
        .unwrap();
    assert_eq!(r.is_error, Some(true));
    let msg = serde_json::to_string(&r.content).unwrap();
    assert!(msg.contains("do not allow"), "{msg}");
    assert_eq!(backend.entries.lock().unwrap().len(), 2);
    assert!(backend.calls().iter().all(|c| c != "delete_entries"));

    // unknown tool is a protocol error
    assert!(client
        .call_tool(CallToolRequestParams::new("nope"))
        .await
        .is_err());

    // audit trail
    let audit: Vec<_> = gate.audit().into_iter().map(|(t, o, _)| (t, o)).collect();
    assert_eq!(
        audit,
        vec![
            ("list_entries", AuditOutcome::Allowed),
            ("update_entry", AuditOutcome::Approved),
            ("update_entry", AuditOutcome::DeniedUser),
            ("delete_entries", AuditOutcome::DeniedPolicy),
        ]
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn round_trip_protocol_2026_07_28() {
    roundtrip(ProtocolVersion::V_2026_07_28).await;
}

#[tokio::test]
async fn round_trip_protocol_2025_11_25() {
    roundtrip(ProtocolVersion::V_2025_11_25).await;
}
