//! Which Zeima account an add-on's connection and consents belong to.

use std::sync::Arc;

use zeima_core::clock::ManualClock;
use zeima_core::{AddonOrgConsent, Core};

const ID: &str = "dev.example.addon";
const ALICE: &str = "https://id.example.com|alice";
const BOB: &str = "https://id.example.com|bob";

async fn installed() -> Core {
    let core = Core::open_in_memory(Arc::new(ManualClock::new(0))).await.unwrap();
    core.save_addon(ID, "1.0.0", &[]).await.unwrap();
    core
}

async fn sign_in(core: &Core, identity: Option<&str>) {
    core.set_addon_identity(identity.map(|i| (i, "name")))
        .await
        .unwrap();
}

#[tokio::test]
async fn only_the_signed_in_account_claims_and_then_only_it_is_active() {
    let core = installed().await;
    assert!(core.claim_addon(ID, None).await.unwrap());
    assert!(!core.claim_addon(ID, Some(ALICE)).await.unwrap());
    assert_eq!(core.get_addon(ID).await.unwrap().owner, None);
    sign_in(&core, Some(ALICE)).await;
    assert!(core.addon_active(ID).await.unwrap());
    // Someone who started signed out, or as another account.
    assert!(!core.claim_addon(ID, None).await.unwrap());
    assert!(!core.claim_addon(ID, Some(BOB)).await.unwrap());
    assert!(core.claim_addon(ID, Some(ALICE)).await.unwrap());
    // An update keeps the owner.
    core.save_addon(ID, "1.1.0", &[]).await.unwrap();
    assert_eq!(core.get_addon(ID).await.unwrap().owner.as_deref(), Some(ALICE));
    for other in [Some(BOB), None] {
        sign_in(&core, other).await;
        assert!(!core.addon_active(ID).await.unwrap());
        assert!(!core.claim_addon(ID, other).await.unwrap());
    }
    // Removing it is always possible, and a new install is nobody's.
    core.delete_addon(ID).await.unwrap();
    assert!(!core.addon_active(ID).await.unwrap());
    core.save_addon(ID, "1.0.0", &[]).await.unwrap();
    assert!(core.addon_active(ID).await.unwrap());
}

#[tokio::test]
async fn another_accounts_removal_of_a_workspace_keeps_the_consent() {
    let core = installed().await;
    let consent = AddonOrgConsent {
        origin: "https://jira.example.com:443".into(),
        notes: false,
    };
    core.adopt_org_workspace("ws", "org", "Acme", "alice", "Alice")
        .await
        .unwrap();
    for owner in [ALICE, BOB] {
        core.set_addon_org_consent(ID, owner, "ws", Some(&consent))
            .await
            .unwrap();
        core.set_addon_org_linked(ID, owner, "ws", "entry", true)
            .await
            .unwrap();
    }
    core.set_org_identity("ws", Some(BOB)).await.unwrap();
    // Bob's sync no longer lists it.
    sign_in(&core, Some(BOB)).await;
    assert!(core.remove_org_workspace("ws").await.unwrap());
    assert!(core.addon_org_consents(ID, BOB).await.unwrap().is_empty());
    assert_eq!(core.addon_org_linked(ID, BOB, "ws", "entry").await.unwrap(), None);
    assert_eq!(core.addon_org_consents(ID, ALICE).await.unwrap()["ws"], consent);
    assert_eq!(
        core.addon_org_linked(ID, ALICE, "ws", "entry").await.unwrap(),
        Some(false)
    );
    assert_eq!(core.org_identity("ws").await.unwrap(), None);
}

#[tokio::test]
async fn upgrading_keeps_add_ons_as_the_devices_own_and_drops_unattributed_consents() {
    let migrator = sqlx::migrate!("./migrations");
    // A folder of its own: opening makes the database's folder private.
    let dir = std::env::temp_dir().join(format!("zeima-owner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("zeima.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    // The database as the previous version left it.
    for migration in migrator.iter().filter(|m| m.version < 34) {
        sqlx::raw_sql(migration.sql.clone()).execute(&pool).await.unwrap();
    }
    sqlx::raw_sql(
        "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY, description TEXT NOT NULL,
            installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP, success BOOLEAN NOT NULL,
            checksum BLOB NOT NULL, execution_time BIGINT NOT NULL);
         INSERT INTO addon (id, version, settings_json, installed_at, updated_at)
            VALUES ('dev.example.addon', '1.0.0', '{\"base_url\":\"https://x.example\"}', 0, 0);
         INSERT INTO addon_secret (addon_id, name) VALUES ('dev.example.addon', 'setting:token');
         INSERT INTO addon_kv (addon_id, key, value) VALUES ('dev.example.addon', 'queue/e', 'x');
         INSERT INTO addon_org_consent (addon_id, workspace_id, origin) VALUES ('dev.example.addon', 'ws', 'o');
         INSERT INTO addon_org_linked (addon_id, workspace_id, entry_id) VALUES ('dev.example.addon', 'ws', 'e');",
    )
    .execute(&pool)
    .await
    .unwrap();
    for migration in migrator.iter().filter(|m| m.version < 34) {
        sqlx::query(
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
             VALUES (?, ?, 1, ?, 0)",
        )
        .bind(migration.version)
        .bind(migration.description.as_ref())
        .bind(migration.checksum.as_ref())
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let core = Core::open(&path, Arc::new(ManualClock::new(0))).await.unwrap();
    let record = core.get_addon(ID).await.unwrap();
    assert_eq!(record.owner, None);
    assert_eq!(record.settings["base_url"], "https://x.example");
    assert_eq!(core.addon_secret_names(ID).await.unwrap(), ["setting:token"]);
    assert_eq!(
        core.addon_kv_get(ID, "queue/e").await.unwrap().as_deref(),
        Some("x")
    );
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM addon_org_consent) + (SELECT count(*) FROM addon_org_linked)",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(left, 0);
    core.pool().close().await;
    let _ = std::fs::remove_dir_all(&dir);
}
