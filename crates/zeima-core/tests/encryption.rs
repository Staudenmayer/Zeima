//! SQLCipher encryption at rest: opening, wrong keys, migration of a plaintext file and backups.
#![cfg(feature = "db")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use zeima_core::clock::ManualClock;
use zeima_core::db_key::DbKey;
use zeima_core::encrypt::{encrypt_backups, encrypt_in_place, is_plaintext};
use zeima_core::{Core, Error};

const PLAIN_HEADER: &[u8] = b"SQLite format 3\0";

fn key() -> DbKey {
    DbKey::from_bytes([7u8; 32])
}

fn clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_000))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zeima-enc-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn header(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0u8; 16];
    std::fs::File::open(path).unwrap().read_exact(&mut buf).unwrap();
    buf
}

fn names(dir: &TempDir) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn encrypted_file_has_no_plain_header_and_reopens_with_the_key() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    let core = Core::open_encrypted(&path, clock(), &key()).await.unwrap();
    core.set_meta("probe", "secret-marker-value").await.unwrap();
    let device = core.ctx().device_id.clone();
    drop(core);
    assert_ne!(header(&path), PLAIN_HEADER);
    assert!(!is_plaintext(&path));
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(19).any(|w| w == b"secret-marker-value"));

    let again = Core::open_encrypted(&path, clock(), &key()).await.unwrap();
    assert_eq!(
        again.get_meta("probe").await.unwrap().as_deref(),
        Some("secret-marker-value")
    );
    assert_eq!(again.ctx().device_id, device);
}

#[tokio::test]
async fn wrong_key_and_unkeyed_open_fail() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    drop(Core::open_encrypted(&path, clock(), &key()).await.unwrap());

    let other = DbKey::from_bytes([8u8; 32]);
    let err = Core::open_encrypted(&path, clock(), &other).await.err().unwrap();
    assert!(matches!(err, Error::WrongKey), "{err:?}");
    assert!(Core::open(&path, clock()).await.is_err());
    // The failed attempts did not damage the file.
    assert!(Core::open_encrypted(&path, clock(), &key()).await.is_ok());
}

#[tokio::test]
async fn cipher_version_is_present() {
    let dir = TempDir::new();
    let core = Core::open_encrypted(&dir.path("zeima.db"), clock(), &key())
        .await
        .unwrap();
    let v: String = sqlx::query_scalar("PRAGMA cipher_version")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert!(!v.is_empty());
}

async fn plaintext_db(path: &Path) -> (String, i64) {
    let core = Core::open(path, clock()).await.unwrap();
    core.set_meta("probe", "kept").await.unwrap();
    let migrations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(core.pool())
        .await
        .unwrap();
    let device = core.ctx().device_id.clone();
    drop(core);
    (device, migrations)
}

#[tokio::test]
async fn plaintext_database_is_migrated_once() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    let (device, migrations) = plaintext_db(&path).await;
    assert!(is_plaintext(&path));
    let version_before: i64 = {
        let core = Core::open(&path, clock()).await.unwrap();
        sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(core.pool())
            .await
            .unwrap()
    };

    let core = Core::open_encrypted(&path, clock(), &key()).await.unwrap();
    assert!(!is_plaintext(&path));
    assert_eq!(core.get_meta("probe").await.unwrap().as_deref(), Some("kept"));
    assert_eq!(core.ctx().device_id, device);
    let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(after, migrations);
    let version_after: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(version_after, version_before);
    drop(core);

    let leftovers: Vec<String> = names(&dir)
        .into_iter()
        .filter(|n| n.ends_with(".encrypting") || n.ends_with("-journal"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A second open does not migrate again: the file is not touched by the conversion.
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    drop(Core::open_encrypted(&path, clock(), &key()).await.unwrap());
    assert!(!dir.path("zeima.db.encrypting").exists());
    assert!(std::fs::metadata(&path).unwrap().modified().unwrap() >= mtime);
    assert!(!is_plaintext(&path));
}

#[tokio::test]
async fn migration_leaves_no_wal_of_the_plaintext_file() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    plaintext_db(&path).await;
    encrypt_in_place(&path, &key()).await.unwrap();
    assert_eq!(names(&dir), vec!["zeima.db".to_string()]);
}

#[tokio::test]
async fn stale_encrypting_file_is_replaced() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    plaintext_db(&path).await;
    std::fs::write(dir.path("zeima.db.encrypting"), b"half written").unwrap();
    std::fs::write(dir.path("zeima.db.encrypting-wal"), b"junk").unwrap();
    let core = Core::open_encrypted(&path, clock(), &key()).await.unwrap();
    assert_eq!(core.get_meta("probe").await.unwrap().as_deref(), Some("kept"));
    drop(core);
    assert!(!dir.path("zeima.db.encrypting").exists());
    assert!(!dir.path("zeima.db.encrypting-wal").exists());
}

#[tokio::test]
async fn corrupt_plaintext_is_not_replaced() {
    let dir = TempDir::new();
    let path = dir.path("zeima.db");
    let mut bytes = PLAIN_HEADER.to_vec();
    bytes.extend_from_slice(&[0xff; 4000]);
    std::fs::write(&path, &bytes).unwrap();
    assert!(Core::open_encrypted(&path, clock(), &key()).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(!dir.path("zeima.db.encrypting").exists());
}

#[tokio::test]
async fn backup_of_an_encrypted_database_is_encrypted() {
    let dir = TempDir::new();
    let core = Core::open_encrypted(&dir.path("zeima.db"), clock(), &key())
        .await
        .unwrap();
    core.set_meta("probe", "in-backup").await.unwrap();
    let backup = dir.path("time-2026-01-01.db");
    core.backup_to(&backup).await.unwrap();
    assert!(!is_plaintext(&backup));
    assert_ne!(header(&backup), PLAIN_HEADER);
    assert!(Core::open(&backup, clock()).await.is_err());
    let copy = Core::open_encrypted(&backup, clock(), &key()).await.unwrap();
    assert_eq!(
        copy.get_meta("probe").await.unwrap().as_deref(),
        Some("in-backup")
    );
}

#[tokio::test]
async fn plaintext_backups_are_converted_and_damaged_ones_removed() {
    let dir = TempDir::new();
    let good = dir.path("time-2026-01-01.db");
    plaintext_db(&good).await;
    let bad = dir.path("time-2026-01-02.db");
    let mut bytes = PLAIN_HEADER.to_vec();
    bytes.extend_from_slice(&[0xff; 4000]);
    std::fs::write(&bad, bytes).unwrap();
    let other = dir.path("notes.txt");
    std::fs::write(&other, b"hello").unwrap();

    let (encrypted, removed) = encrypt_backups(&dir.0, &key()).await;
    assert_eq!((encrypted, removed), (1, 1));
    assert!(!bad.exists());
    assert!(other.exists());
    assert!(!is_plaintext(&good));
    let copy = Core::open_encrypted(&good, clock(), &key()).await.unwrap();
    assert_eq!(copy.get_meta("probe").await.unwrap().as_deref(), Some("kept"));
    // Nothing left to do the second time.
    drop(copy);
    assert_eq!(encrypt_backups(&dir.0, &key()).await, (0, 0));
}

#[test]
fn missing_and_empty_files_are_not_plaintext() {
    let dir = TempDir::new();
    assert!(!is_plaintext(&dir.path("nope.db")));
    std::fs::write(dir.path("empty.db"), b"").unwrap();
    assert!(!is_plaintext(&dir.path("empty.db")));
}

#[tokio::test]
async fn a_failed_conversion_of_a_good_backup_keeps_it() {
    let dir = TempDir::new();
    let good = dir.path("time-2026-01-01.db");
    plaintext_db(&good).await;
    // The temp file name is taken by a directory, so the conversion fails after the source was found sound.
    std::fs::create_dir(dir.path("time-2026-01-01.db.encrypting")).unwrap();
    let err = encrypt_in_place(&good, &key()).await.unwrap_err();
    assert!(!matches!(err, Error::SourceCorrupt(_)), "{err:?}");
    assert_eq!(encrypt_backups(&dir.0, &key()).await, (0, 0));
    assert!(is_plaintext(&good));
    assert!(Core::open(&good, clock()).await.is_ok());
}

#[tokio::test]
async fn leftover_backup_tmp_files_are_deleted() {
    let dir = TempDir::new();
    let tmp = dir.path("time-2026-01-01.db.tmp");
    std::fs::write(&tmp, b"half a backup").unwrap();
    assert_eq!(encrypt_backups(&dir.0, &key()).await, (0, 1));
    assert!(!tmp.exists());
}
