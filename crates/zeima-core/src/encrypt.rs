//! Turning a plaintext database file into an encrypted one (SQLCipher), and the checks around it.
//!
//! The original is replaced only after the encrypted copy has been written, reopened with the key and compared with
//! the source; nothing but the encrypted file is left behind (no plaintext copy).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};

use crate::db_key::DbKey;
use crate::{Error, Result};

/// The first 16 bytes of every unencrypted SQLite file.
const PLAIN_HEADER: &[u8; 16] = b"SQLite format 3\0";

fn fail(what: impl std::fmt::Display) -> Error {
    Error::Encrypt(what.to_string())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// True when the file exists and starts with the plain SQLite header. A missing or empty file is a new database,
/// and an encrypted file looks like random bytes: neither is plaintext.
pub fn is_plaintext(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 16];
    file.read_exact(&mut head).is_ok() && &head == PLAIN_HEADER
}

/// The primary SQLite result code of a database error (`sqlx` reports the extended code, e.g. 779 for
/// SQLITE_CORRUPT_INDEX; the low byte is the primary one).
fn primary_code(err: &sqlx::Error) -> Option<i32> {
    match err {
        sqlx::Error::Database(db) => db.code()?.parse::<i32>().ok().map(|c| c & 0xff),
        _ => None,
    }
}

/// SQLITE_NOTADB (26): wrong key, or not a database.
pub(crate) fn is_notadb(err: &sqlx::Error) -> bool {
    primary_code(err) == Some(26)
}

/// A problem with the source file itself: SQLITE_CORRUPT (11) or SQLITE_NOTADB (26).
fn source_error(err: sqlx::Error) -> Error {
    match primary_code(&err) {
        Some(11 | 26) => Error::SourceCorrupt(err.to_string()),
        _ => Error::Db(err),
    }
}

/// Fails with [`Error::NotSqlcipher`] when the linked SQLite has no SQLCipher. Checked on a throwaway in-memory
/// database before any file is touched, so such a build never writes a "keyed" plaintext file.
pub(crate) async fn require_sqlcipher() -> Result<()> {
    let mut conn = SqliteConnectOptions::from_str("sqlite::memory:")?
        .connect()
        .await?;
    let version: Option<String> = sqlx::query_scalar("PRAGMA cipher_version")
        .fetch_optional(&mut conn)
        .await?;
    conn.close().await?;
    if version.is_none_or(|v| v.is_empty()) {
        return Err(Error::NotSqlcipher);
    }
    Ok(())
}

async fn quick_check(conn: &mut SqliteConnection) -> Result<()> {
    let result: String = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_one(&mut *conn)
        .await
        .map_err(source_error)?;
    if result == "ok" {
        Ok(())
    } else {
        Err(Error::SourceCorrupt(format!("integrity check failed: {result}")))
    }
}

/// Number of schema objects and of applied migrations (0 when the table does not exist).
async fn shape(conn: &mut SqliteConnection) -> Result<(i64, i64)> {
    let objects: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master")
        .fetch_one(&mut *conn)
        .await?;
    let has_migrations: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(&mut *conn)
    .await?;
    let migrations = if has_migrations > 0 {
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&mut *conn)
            .await?
    } else {
        0
    };
    Ok((objects, migrations))
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(fail(format!("cannot remove {}: {e}", path.display()))),
    }
}

fn sync_file(path: &Path) -> Result<()> {
    std::fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| fail(format!("cannot sync {}: {e}", path.display())))
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::File::open(parent)
        .and_then(|d| d.sync_all())
        .map_err(|e| fail(format!("cannot sync {}: {e}", parent.display())))
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> Result<()> {
    Ok(())
}

/// Replaces the plaintext database at `path` with an encrypted copy under `key`.
///
/// Order matters: check, checkpoint and export into `<path>.encrypting`, verify that copy with the key, remove the
/// old `-wal` and `-shm` (they belong to the plaintext file), then rename over the original. A crash before the
/// rename leaves the plaintext file as it was (a stale temp file is removed the next time).
pub async fn encrypt_in_place(path: &Path, key: &DbKey) -> Result<()> {
    require_sqlcipher().await?;
    let tmp = with_suffix(path, ".encrypting");

    // (1) One unkeyed connection: the source must be sound before anything is replaced. Only failures here (and
    // nowhere later) say that the source is damaged.
    if !path.is_file() {
        return Err(fail(format!("{} does not exist", path.display())));
    }
    // `create_if_missing` is needed for the ATTACH below to create the new file; the source exists. The ATTACH
    // statement carries the key: nothing is logged.
    let mut source = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .log_statements(log::LevelFilter::Off)
        .log_slow_statements(log::LevelFilter::Off, Duration::MAX)
        .connect()
        .await
        .map_err(source_error)?;
    let (objects, migrations, user_version) = match inspect_source(&mut source).await {
        Ok(found) => found,
        Err(err) => {
            let _ = source.close().await;
            return Err(err);
        }
    };

    // (2) A temp file left by an interrupted run is garbage.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        if let Err(err) = remove_if_exists(&with_suffix(&tmp, suffix)) {
            let _ = source.close().await;
            return Err(err);
        }
    }

    // (3) + (4) Attach the encrypted target and copy everything into it. The filename is bound; the key literal is
    // built from validated hex only.
    let attach = format!("ATTACH DATABASE ? AS enc KEY \"x'{}'\"", key.to_hex());
    let exported = async {
        sqlx::query(sqlx::AssertSqlSafe(attach))
            .bind(tmp.to_string_lossy().into_owned())
            .execute(&mut source)
            .await?;
        sqlx::query("SELECT sqlcipher_export('enc')")
            .execute(&mut source)
            .await?;
        // The export does not carry the application's schema version.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "PRAGMA enc.user_version = {user_version}"
        )))
        .execute(&mut source)
        .await?;
        sqlx::query("DETACH DATABASE enc").execute(&mut source).await?;
        Ok::<(), sqlx::Error>(())
    }
    .await;
    let closed = source.close().await;
    if let Err(err) = exported.map_err(Error::from).and(closed.map_err(Error::from)) {
        remove_tmp(&tmp);
        return Err(err);
    }

    // (5) Open the copy with the key and compare it with the source.
    if let Err(err) = verify(&tmp, key, objects, migrations).await {
        remove_tmp(&tmp);
        return Err(err);
    }
    crate::fsperm::private_file(&tmp).map_err(|e| fail(format!("cannot restrict the copy: {e}")))?;
    sync_file(&tmp)?;

    // (6) The old write-ahead files belong to the plaintext file and must not meet the encrypted one.
    remove_if_exists(&with_suffix(path, "-wal"))?;
    remove_if_exists(&with_suffix(path, "-shm"))?;

    // (7) Atomic replace. On Windows a virus scanner may hold the file for a moment.
    let attempts = if cfg!(windows) { 5 } else { 1 };
    let mut last = None;
    for attempt in 0..attempts {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        match std::fs::rename(&tmp, path) {
            Ok(()) => {
                last = None;
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        return Err(fail(format!("cannot replace the database: {e}")));
    }
    sync_parent(path)
}

fn remove_tmp(tmp: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(with_suffix(tmp, suffix));
    }
}

/// Step (1): integrity, checkpoint, schema version and shape of the plaintext source.
async fn inspect_source(source: &mut SqliteConnection) -> Result<(i64, i64, i64)> {
    quick_check(source).await?;
    // Fold the write-ahead log into the main file so the export sees every committed page. A busy checkpoint
    // (another connection still using the file) would leave pages behind: give up, the plaintext file stays.
    let row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&mut *source)
        .await
        .map_err(source_error)?;
    let busy: i64 = row.try_get(0).map_err(Error::from)?;
    if busy != 0 {
        return Err(fail("the database is in use by another connection"));
    }
    let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *source)
        .await
        .map_err(source_error)?;
    let (objects, migrations) = shape(source).await.map_err(|e| match e {
        Error::Db(inner) => source_error(inner),
        other => other,
    })?;
    Ok((objects, migrations, user_version))
}

async fn verify(tmp: &Path, key: &DbKey, objects: i64, migrations: i64) -> Result<()> {
    let mut copy = SqliteConnectOptions::new()
        .filename(tmp)
        .create_if_missing(false)
        .pragma("key", key.pragma_value())
        .log_statements(log::LevelFilter::Off)
        .log_slow_statements(log::LevelFilter::Off, Duration::MAX)
        .connect()
        .await?;
    let result = async {
        // A failure here is the copy's, never the source's.
        quick_check(&mut copy).await.map_err(|e| match e {
            Error::SourceCorrupt(msg) => fail(format!("the encrypted copy is damaged: {msg}")),
            other => other,
        })?;
        let shape = shape(&mut copy).await?;
        if shape != (objects, migrations) {
            return Err(fail(format!(
                "the encrypted copy differs from the source (schema objects {} vs {objects}, migrations {} vs {migrations})",
                shape.0, shape.1
            )));
        }
        Ok(())
    }
    .await;
    let closed = copy.close().await;
    result?;
    closed?;
    Ok(())
}

/// Encrypts every plaintext `time-*.db` backup in `dir` in place. A backup that fails its integrity check (or cannot
/// be converted) is deleted: an unreadable plaintext copy of working time must not linger. Returns `(encrypted,
/// removed)`.
pub async fn encrypt_backups(dir: &Path, key: &DbKey) -> (usize, usize) {
    let mut encrypted = 0;
    let mut removed = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        // Left by a backup that crashed half-way: incomplete, and possibly a plaintext copy.
        if name.starts_with("time-") && name.ends_with(".db.tmp") {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
            continue;
        }
        if !(name.starts_with("time-") && name.ends_with(".db")) {
            continue;
        }
        if !is_plaintext(&path) {
            continue;
        }
        match encrypt_in_place(&path, key).await {
            Ok(()) => encrypted += 1,
            Err(Error::SourceCorrupt(_)) => {
                for suffix in [
                    "",
                    "-wal",
                    "-shm",
                    "-journal",
                    ".encrypting",
                    ".encrypting-wal",
                    ".encrypting-shm",
                ] {
                    let _ = std::fs::remove_file(with_suffix(&path, suffix));
                }
                removed += 1;
            }
            // Not the file's fault (disk full, ...): keep it, it is tried again at the next start.
            Err(_) => {}
        }
    }
    (encrypted, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failing verification of the new copy must not be read as "the source is damaged".
    #[tokio::test]
    async fn verify_failures_are_not_source_corruption() {
        let dir = std::env::temp_dir().join(format!("zeima-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.db");
        let other = DbKey::from_bytes([1; 32]);
        let key = DbKey::from_bytes([2; 32]);
        let core = crate::Core::open(&path, std::sync::Arc::new(crate::clock::ManualClock::new(0)))
            .await
            .unwrap();
        drop(core);
        encrypt_in_place(&path, &other).await.unwrap();
        // Wrong key: reads as NOTADB on the copy.
        let err = verify(&path, &key, 1, 1).await.unwrap_err();
        assert!(!matches!(err, Error::SourceCorrupt(_)), "{err:?}");
        // Right key, wrong shape.
        let err = verify(&path, &other, 9_999, 1).await.unwrap_err();
        assert!(!matches!(err, Error::SourceCorrupt(_)), "{err:?}");
        std::fs::remove_dir_all(dir).ok();
    }
}
