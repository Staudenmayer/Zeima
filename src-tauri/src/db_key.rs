//! The key of the encrypted database: kept in the OS keychain (account `db-key`), generated on first start, and what
//! to do when it is missing, wrong or unreachable. See `zeima_core::encrypt` for the file conversion itself.
//!
//! Decisions:
//!  - a new or plaintext database with no usable keychain starts unencrypted (warning) and tries again next start,
//!  - an encrypted database whose key cannot be read is never opened unencrypted or replaced silently: either the
//!    person unlocks the keychain, or chooses "Start fresh", which moves the old file aside (never deletes it).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use zeima_core::clock::SystemClock;
use zeima_core::db_key::DbKey;
use zeima_core::{Core, Error};

use crate::secrets::SecretStore;

/// Keychain account of the database key.
const ACCOUNT: &str = "db-key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FatalKind {
    /// The database is encrypted and the key is gone or does not fit.
    KeyLost,
    /// The database is encrypted and the keychain cannot be read (locked, not running, ...).
    KeychainUnavailable,
}

#[derive(Debug)]
pub enum KeyOutcome {
    Key(DbKey),
    /// Start without encryption; the text says why (for the log).
    Plain(String),
    Fatal(FatalKind),
}

/// A file that exists, is not empty and does not start with the plain SQLite header: encrypted (or damaged).
fn is_encrypted(db_path: &Path) -> bool {
    let non_empty = std::fs::metadata(db_path).is_ok_and(|m| m.len() > 0);
    non_empty && !zeima_core::encrypt::is_plaintext(db_path)
}

fn generate() -> Result<DbKey, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers: {e}"))?;
    let key = DbKey::from_bytes(bytes);
    bytes.fill(0);
    Ok(key)
}

/// Stores a new key and reads it back; only a key the keychain really holds is returned.
fn create_and_store(store: &dyn SecretStore) -> Result<DbKey, String> {
    let key = generate()?;
    let hex = key.to_hex();
    store
        .set(ACCOUNT, &hex)
        .map_err(|e| format!("keychain write failed: {e}"))?;
    match store.get(ACCOUNT) {
        Ok(Some(back)) if back == hex => Ok(key),
        Ok(_) => Err("keychain did not keep the key".into()),
        Err(e) => Err(format!("keychain read-back failed: {e}")),
    }
}

/// Finds (or creates) the key for the database at `db_path`.
pub fn resolve_key(store: &dyn SecretStore, db_path: &Path) -> KeyOutcome {
    let encrypted = is_encrypted(db_path);
    match store.get(ACCOUNT) {
        Ok(Some(hex)) => match DbKey::from_hex(&hex) {
            Ok(key) => KeyOutcome::Key(key),
            Err(_) => KeyOutcome::Fatal(FatalKind::KeyLost),
        },
        Ok(None) if encrypted => KeyOutcome::Fatal(FatalKind::KeyLost),
        Ok(None) => match create_and_store(store) {
            Ok(key) => KeyOutcome::Key(key),
            Err(reason) => KeyOutcome::Plain(reason),
        },
        Err(_) if encrypted => KeyOutcome::Fatal(FatalKind::KeychainUnavailable),
        Err(reason) => KeyOutcome::Plain(format!("keychain unavailable: {reason}")),
    }
}

/// "Start fresh": moves the database and its write-ahead files to `zeima.db.unreadable-<timestamp>` (never deletes
/// them) and returns the new name of the main file.
pub fn move_aside(db_path: &Path, timestamp: i64) -> std::io::Result<PathBuf> {
    let name = db_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let target = |suffix: &str| db_path.with_file_name(format!("{name}.unreadable-{timestamp}{suffix}"));
    std::fs::rename(db_path, target(""))?;
    for suffix in ["-wal", "-shm"] {
        let from = db_path.with_file_name(format!("{name}{suffix}"));
        if from.exists() {
            std::fs::rename(&from, target(suffix))?;
        }
    }
    Ok(target(""))
}

/// A new key for a fresh database. The old key (if any) is kept under another account name so the moved-aside file
/// stays recoverable.
fn replace_key(store: &dyn SecretStore, timestamp: i64) -> Result<DbKey, String> {
    if let Ok(Some(old)) = store.get(ACCOUNT) {
        store
            .set(&format!("{ACCOUNT}.unreadable-{timestamp}"), &old)
            .map_err(|e| format!("could not keep the old key: {e}"))?;
    }
    create_and_store(store)
}

// --- start-up -----------------------------------------------------------------------------------------------------

struct Text {
    title: &'static str,
    keychain: &'static str,
    key_lost: &'static str,
    quit: &'static str,
    fresh: &'static str,
    failed: &'static str,
    open_failed: &'static str,
    already_running: &'static str,
}

fn text() -> Text {
    let german = sys_locale::get_locale().is_some_and(|l| l.to_lowercase().starts_with("de"));
    if german {
        Text {
            title: "Zeima: Datenbank gesperrt",
            keychain: "Die Datenbank ist verschlüsselt, aber der Schlüsselbund ist nicht erreichbar. Bitte den Schlüsselbund entsperren und Zeima neu starten.",
            key_lost: "Der Schlüssel der verschlüsselten Datenbank fehlt im Schlüsselbund oder passt nicht. Ohne ihn lässt sich die Datenbank nicht lesen.\n\n„Neu beginnen“ legt die alte Datei beiseite (sie wird nicht gelöscht) und startet mit einer leeren Datenbank.",
            quit: "Beenden",
            fresh: "Neu beginnen",
            already_running: "Zeima läuft für diesen Datenordner bereits.",
            open_failed: "Die Datenbank konnte nicht geöffnet werden.",
            failed: "Die neue Datenbank konnte nicht angelegt werden. Bitte den Schlüsselbund prüfen und Zeima neu starten.",
        }
    } else {
        Text {
            title: "Zeima: database locked",
            keychain: "The database is encrypted but the keychain cannot be reached. Please unlock your keychain and restart Zeima.",
            key_lost: "The key of the encrypted database is missing from the keychain or does not fit. Without it the database cannot be read.\n\n\"Start fresh\" moves the old file aside (it is not deleted) and starts with an empty database.",
            quit: "Quit",
            fresh: "Start fresh",
            already_running: "Zeima is already running for this data folder.",
            open_failed: "The database could not be opened.",
            failed: "The new database could not be created. Please check your keychain and restart Zeima.",
        }
    }
}

/// True when there is a display to show a dialog on.
fn can_show_dialog() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Shows the message (blocking) and ends the process.
fn fatal_exit(t: &Text, message: &str) -> ! {
    eprintln!("{}: {message}", t.title);
    if can_show_dialog() {
        let _ = std::panic::catch_unwind(|| {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title(t.title)
                .set_description(message)
                .set_buttons(rfd::MessageButtons::Ok)
                .show()
        });
    }
    std::process::exit(1);
}

/// "Quit" is the default: closing the dialog, a failure to show it or any other answer quits. Only the exact
/// "Start fresh" answer continues.
fn confirm_start_fresh(t: &Text) -> bool {
    eprintln!("{}: {}", t.title, t.key_lost);
    if !can_show_dialog() {
        return false;
    }
    let answer = std::panic::catch_unwind(|| {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(t.title)
            .set_description(t.key_lost)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(t.fresh.into(), t.quit.into()))
            .show()
    });
    matches!(answer, Ok(rfd::MessageDialogResult::Custom(ref label)) if label == t.fresh)
}

/// Opens the personal database encrypted, as far as the keychain allows; see the module comment. Ends the process
/// (after a dialog) where it must not go on.
pub fn open_database(path: &Path, store: &dyn SecretStore) -> Result<Core, Error> {
    use tauri::async_runtime::block_on;

    // Development only: a plaintext database for tools that cannot use a key (compiled out of release builds).
    #[cfg(debug_assertions)]
    if std::env::var("ZEIMA_INSECURE_PLAINTEXT_DB").as_deref() == Ok("1") {
        eprintln!("WARNING: ZEIMA_INSECURE_PLAINTEXT_DB=1, the database is not encrypted");
        return block_on(Core::open(path, Arc::new(SystemClock)));
    }

    // The caller holds the data folder's lock (`lock_data_dir`) for the whole process: nothing below runs while
    // another copy uses the folder.
    let t = text();
    let key = match resolve_key(store, path) {
        KeyOutcome::Key(key) => key,
        KeyOutcome::Plain(reason) => {
            eprintln!("WARNING: starting with an unencrypted database ({reason}); encryption is tried again at the next start");
            return block_on(Core::open(path, Arc::new(SystemClock)));
        }
        KeyOutcome::Fatal(FatalKind::KeychainUnavailable) => fatal_exit(&t, t.keychain),
        KeyOutcome::Fatal(FatalKind::KeyLost) => return start_fresh_or_quit(&t, path, store),
    };
    match block_on(Core::open_encrypted(path, Arc::new(SystemClock), &key)) {
        Ok(core) => {
            encrypt_backups(path, &key);
            Ok(core)
        }
        Err(Error::WrongKey) => start_fresh_or_quit(&t, path, store),
        // The conversion of a plaintext database failed (damaged file, full disk, a scanner holding the file...):
        // the file is still the plaintext one, so open it as before (the integrity check and its dialog still run)
        // and try again at the next start.
        Err(err) if zeima_core::encrypt::is_plaintext(path) => {
            eprintln!("WARNING: encrypting the database failed ({err}); starting unencrypted, trying again at the next start");
            block_on(Core::open(path, Arc::new(SystemClock)))
        }
        Err(err) => Err(err),
    }
}

/// Result of [`lock_data_dir`].
pub enum DataDirLock {
    /// This process owns the folder; keep the file open for as long as the process runs.
    Held(std::fs::File),
    /// Another process (a running copy of the app) holds it.
    Busy,
    /// The lock file cannot be made or locked: go on without it (the lock guards a race, it must not stop the app).
    Unavailable,
}

/// Tries to take the exclusive lock on `<data folder>/.zeima-open.lock` without waiting. Must be the first thing
/// that touches the folder: the database, its key, its backups and the single-instance check all depend on it.
pub fn lock_data_dir(dir: &Path) -> DataDirLock {
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join(".zeima-open.lock"))
    else {
        return DataDirLock::Unavailable;
    };
    match file.try_lock() {
        Ok(()) => DataDirLock::Held(file),
        Err(std::fs::TryLockError::WouldBlock) => DataDirLock::Busy,
        Err(std::fs::TryLockError::Error(_)) => DataDirLock::Unavailable,
    }
}

/// A second copy for the same (test) data folder: say so and end the process.
pub fn already_running() -> ! {
    let t = text();
    eprintln!("{}", t.already_running);
    if can_show_dialog() {
        let _ = std::panic::catch_unwind(|| {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Info)
                .set_title("Zeima")
                .set_description(t.already_running)
                .set_buttons(rfd::MessageButtons::Ok)
                .show()
        });
    }
    std::process::exit(1);
}

/// Tells the person that the database could not be opened at all (shown before the process ends).
pub fn report_failure(message: &str) {
    let t = text();
    if can_show_dialog() {
        let _ = std::panic::catch_unwind(|| {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title(t.title)
                .set_description(format!("{}\n\n{message}", t.open_failed))
                .set_buttons(rfd::MessageButtons::Ok)
                .show()
        });
    }
}

fn start_fresh_or_quit(t: &Text, path: &Path, store: &dyn SecretStore) -> Result<Core, Error> {
    use tauri::async_runtime::block_on;
    if !confirm_start_fresh(t) {
        std::process::exit(1);
    }
    let timestamp = chrono::Utc::now().timestamp();
    if let Err(err) = move_aside(path, timestamp) {
        fatal_exit(t, &format!("{}\n\n{err}", t.failed));
    }
    let key = match replace_key(store, timestamp) {
        Ok(key) => key,
        Err(err) => fatal_exit(t, &format!("{}\n\n{err}", t.failed)),
    };
    let core = block_on(Core::open_encrypted(path, Arc::new(SystemClock), &key))?;
    encrypt_backups(path, &key);
    Ok(core)
}

/// Backups made by older versions are plaintext copies of the whole database: encrypt them (damaged ones go).
fn encrypt_backups(db_path: &Path, key: &DbKey) {
    let Some(dir) = db_path.parent().map(|p| p.join("backups")) else {
        return;
    };
    let (encrypted, removed) =
        tauri::async_runtime::block_on(zeima_core::encrypt::encrypt_backups(&dir, key));
    if encrypted + removed > 0 {
        eprintln!("backups: {encrypted} encrypted, {removed} damaged ones removed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecrets;

    /// A keychain that always fails.
    struct Failing;
    impl SecretStore for Failing {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Err("locked".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Err("locked".into())
        }
    }

    /// Reads fine but never keeps what is written.
    struct Forgetful;
    impl SecretStore for Forgetful {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// Reads fine, but writing fails.
    struct ReadOnly;
    impl SecretStore for ReadOnly {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("denied".into())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("zeima-dbkey-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn plaintext_file(dir: &Dir) -> PathBuf {
        let p = dir.0.join("zeima.db");
        let mut bytes = b"SQLite format 3\0".to_vec();
        bytes.extend_from_slice(&[0; 100]);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn encrypted_file(dir: &Dir) -> PathBuf {
        let p = dir.0.join("zeima.db");
        std::fs::write(&p, [0x5au8; 4096]).unwrap();
        p
    }

    #[test]
    fn existing_valid_key_is_used() {
        let dir = Dir::new("valid");
        let store = MemorySecrets::default();
        store.set(ACCOUNT, &"ab".repeat(32)).unwrap();
        for path in [dir.0.join("none.db"), encrypted_file(&dir)] {
            match resolve_key(&store, &path) {
                KeyOutcome::Key(k) => assert_eq!(k.to_hex(), "ab".repeat(32)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn invalid_stored_key_is_key_lost() {
        let dir = Dir::new("invalid");
        let store = MemorySecrets::default();
        store.set(ACCOUNT, "not hex").unwrap();
        assert!(matches!(
            resolve_key(&store, &dir.0.join("none.db")),
            KeyOutcome::Fatal(FatalKind::KeyLost)
        ));
    }

    #[test]
    fn missing_key_for_encrypted_db_is_key_lost_and_nothing_is_written() {
        let dir = Dir::new("lost");
        let store = MemorySecrets::default();
        let path = encrypted_file(&dir);
        assert!(matches!(
            resolve_key(&store, &path),
            KeyOutcome::Fatal(FatalKind::KeyLost)
        ));
        assert_eq!(store.get(ACCOUNT).unwrap(), None);
    }

    #[test]
    fn missing_key_for_new_or_plaintext_db_creates_one() {
        let dir = Dir::new("create");
        for path in [dir.0.join("none.db"), plaintext_file(&dir)] {
            let store = MemorySecrets::default();
            let KeyOutcome::Key(key) = resolve_key(&store, &path) else {
                panic!("expected a key");
            };
            assert_eq!(key.to_hex().len(), 64);
            assert_eq!(
                store.get(ACCOUNT).unwrap().as_deref(),
                Some(key.to_hex().as_str())
            );
            // The second start finds the same key.
            let KeyOutcome::Key(again) = resolve_key(&store, &path) else {
                panic!("expected a key");
            };
            assert_eq!(again.to_hex(), key.to_hex());
        }
    }

    #[test]
    fn keys_are_random() {
        let dir = Dir::new("random");
        let a = MemorySecrets::default();
        let b = MemorySecrets::default();
        let (KeyOutcome::Key(ka), KeyOutcome::Key(kb)) = (
            resolve_key(&a, &dir.0.join("x.db")),
            resolve_key(&b, &dir.0.join("x.db")),
        ) else {
            panic!()
        };
        assert_ne!(ka.to_hex(), kb.to_hex());
    }

    #[test]
    fn keychain_error_depends_on_the_database() {
        let dir = Dir::new("err");
        assert!(matches!(
            resolve_key(&Failing, &encrypted_file(&dir)),
            KeyOutcome::Fatal(FatalKind::KeychainUnavailable)
        ));
        assert!(matches!(
            resolve_key(&Failing, &plaintext_file(&dir)),
            KeyOutcome::Plain(_)
        ));
        assert!(matches!(
            resolve_key(&Failing, &dir.0.join("none.db")),
            KeyOutcome::Plain(_)
        ));
    }

    #[test]
    fn a_key_that_cannot_be_stored_or_read_back_means_plain() {
        let dir = Dir::new("rb");
        let path = dir.0.join("none.db");
        assert!(matches!(resolve_key(&Forgetful, &path), KeyOutcome::Plain(_)));
        assert!(matches!(resolve_key(&ReadOnly, &path), KeyOutcome::Plain(_)));
    }

    #[test]
    fn move_aside_keeps_every_file() {
        let dir = Dir::new("aside");
        let path = encrypted_file(&dir);
        std::fs::write(dir.0.join("zeima.db-wal"), b"w").unwrap();
        std::fs::write(dir.0.join("zeima.db-shm"), b"s").unwrap();
        let moved = move_aside(&path, 42).unwrap();
        assert_eq!(moved.file_name().unwrap(), "zeima.db.unreadable-42");
        assert!(!path.exists());
        assert!(moved.exists());
        assert!(dir.0.join("zeima.db.unreadable-42-wal").exists());
        assert!(dir.0.join("zeima.db.unreadable-42-shm").exists());
    }

    #[test]
    fn a_failed_conversion_falls_back_to_the_plaintext_database() {
        let dir = Dir::new("fallback");
        let path = dir.0.join("zeima.db");
        drop(tauri::async_runtime::block_on(Core::open(&path, Arc::new(SystemClock))).unwrap());
        // Makes the conversion fail (its temp file name is taken by a folder).
        std::fs::create_dir(dir.0.join("zeima.db.encrypting")).unwrap();
        let store = MemorySecrets::default();
        let core = open_database(&path, &store).expect("falls back instead of failing");
        drop(core);
        assert!(zeima_core::encrypt::is_plaintext(&path));
        // The next start, with the obstacle gone, encrypts it.
        std::fs::remove_dir(dir.0.join("zeima.db.encrypting")).unwrap();
        drop(open_database(&path, &store).unwrap());
        assert!(!zeima_core::encrypt::is_plaintext(&path));
    }

    #[test]
    fn the_data_dir_lock_is_exclusive() {
        let dir = Dir::new("lock");
        let first = lock_data_dir(&dir.0);
        assert!(matches!(first, DataDirLock::Held(_)));
        // A second handle, even in this process, is refused while the first is open.
        assert!(matches!(lock_data_dir(&dir.0), DataDirLock::Busy));
        drop(first);
        assert!(matches!(lock_data_dir(&dir.0), DataDirLock::Held(_)));
        // No folder, no lock file: the app goes on without.
        assert!(matches!(
            lock_data_dir(&dir.0.join("missing")),
            DataDirLock::Unavailable
        ));
    }

    #[test]
    fn replace_key_keeps_the_old_one() {
        let store = MemorySecrets::default();
        store.set(ACCOUNT, &"cd".repeat(32)).unwrap();
        let key = replace_key(&store, 7).unwrap();
        assert_ne!(key.to_hex(), "cd".repeat(32));
        assert_eq!(
            store.get(ACCOUNT).unwrap().as_deref(),
            Some(key.to_hex().as_str())
        );
        assert_eq!(
            store.get("db-key.unreadable-7").unwrap().as_deref(),
            Some("cd".repeat(32).as_str())
        );
    }
}
