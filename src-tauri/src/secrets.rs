//! Secrets in the OS keychain (macOS Keychain, Windows Credential Manager,
//! Secret Service on Linux) for addons: their own secrets and the refresh
//! tokens of connected OAuth accounts. Nothing secret goes into SQLite.
//!
//! Calls block (and may show an unlock prompt): run them on a blocking
//! thread.

use std::sync::Arc;

/// Keychain "service" all entries are filed under.
const SERVICE: &str = "com.zeima.zeima";
/// Windows limits an entry to 2,560 bytes; longer values (some refresh
/// tokens) are split over several entries.
#[cfg(desktop)]
const CHUNK_BYTES: usize = 2_000;
/// Largest value accepted.
pub const MAX_SECRET_BYTES: usize = 8 * 1024;

/// A keychain or, in tests, a map.
pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    /// Deleting a missing entry is not an error.
    fn delete(&self, name: &str) -> Result<(), String>;
}

pub type Secrets = Arc<dyn SecretStore>;

/// Name of an addon's keychain entry; `name` is `secret:<key>` or
/// `oauth:<provider>` (see `addon_secret`).
pub fn entry_name(addon_id: &str, name: &str) -> String {
    format!("addon:{addon_id}:{name}")
}

/// The OS keychain. The first entry holds `<chunks>\n<first chunk>`, the
/// others `<name>#1`, `<name>#2`, …
pub struct Keychain;

#[cfg(desktop)]
fn entry(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(&crate::instance::keychain_service(SERVICE), name)
        .map_err(|e| format!("keychain: {e}"))
}

#[cfg(desktop)]
fn read(name: &str) -> Result<Option<String>, String> {
    match entry(name)?.get_secret() {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "keychain: not text".to_string()),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("keychain: {e}")),
    }
}

#[cfg(desktop)]
fn remove(name: &str) -> Result<(), String> {
    match entry(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("keychain: {e}")),
    }
}

#[cfg(desktop)]
fn chunk_name(name: &str, i: usize) -> String {
    format!("{name}#{i}")
}

/// Splits at char boundaries into pieces of at most `CHUNK_BYTES`.
#[cfg(desktop)]
fn chunks(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = value;
    while rest.len() > CHUNK_BYTES {
        let mut cut = CHUNK_BYTES;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out.push(rest);
    out
}

#[cfg(desktop)]
impl Keychain {
    /// Chunks stored under `name`, from its header.
    fn chunk_count(name: &str) -> Result<usize, String> {
        Ok(read(name)?
            .and_then(|v| v.split_once('\n').and_then(|(n, _)| n.parse().ok()))
            .unwrap_or(1))
    }
}

#[cfg(mobile)]
fn vault() -> &'static vault::Vault<platform::Stores> {
    static VAULT: std::sync::OnceLock<vault::Vault<platform::Stores>> = std::sync::OnceLock::new();
    VAULT.get_or_init(|| vault::Vault::new(platform::Stores, SERVICE))
}

#[cfg(mobile)]
impl SecretStore for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        vault().get(name)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if value.len() > MAX_SECRET_BYTES {
            return Err(format!("secrets are limited to {} KB", MAX_SECRET_BYTES / 1024));
        }
        vault().set(name, value)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        vault().delete(name)
    }
}

/// Android Keystore: a key that never leaves it encrypts the entries in a preferences file of the app
/// (excluded from backups, see the manifest).
#[cfg(target_os = "android")]
mod platform {
    use std::collections::HashMap;
    use std::sync::Arc;

    use android_native_keyring_store::Store;
    use keyring_core::{CredentialStore, Error};

    pub struct Stores;

    impl super::vault::Stores for Stores {
        fn open(&self, name: &str) -> Result<Arc<CredentialStore>, Error> {
            let store = Store::new_with_configuration(&HashMap::from([("name", name)]))?;
            Ok(store)
        }

        fn delete(&self, name: &str) -> Result<bool, Error> {
            Store::delete(&HashMap::from([("name", name)]))
        }

        fn exists(&self, name: &str) -> Result<bool, Error> {
            Store::exists(&HashMap::from([("name", name)]))
        }
    }
}

/// The iOS keychain: readable after the first unlock (sync in the background), never moved to another
/// device.
#[cfg(target_os = "ios")]
mod platform {
    use std::collections::HashMap;
    use std::sync::Arc;

    use apple_native_keyring_store::protected::Store;
    use keyring_core::{CredentialStore, Error};

    pub struct Stores;

    impl super::vault::Stores for Stores {
        fn open(&self, _name: &str) -> Result<Arc<CredentialStore>, Error> {
            let store = Store::new()?;
            Ok(store)
        }

        fn delete(&self, _name: &str) -> Result<bool, Error> {
            Ok(false)
        }

        // The keychain has no named stores.
        fn exists(&self, _name: &str) -> Result<bool, Error> {
            Ok(false)
        }

        fn modifiers(&self) -> Option<HashMap<&'static str, &'static str>> {
            Some(HashMap::from([(
                "access-policy",
                "after-first-unlock-this-device-only",
            )]))
        }
    }
}

/// What the mobile stores have in common, and what to do when one of them is damaged. Separate from the
/// platform code so that it is tested on the desktop.
///
/// Errors are only ever shown with `Display`: the `Debug` form of some carries the stored bytes.
#[cfg(any(mobile, test))]
mod vault {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use keyring_core::{CredentialStore, Entry, Error};

    /// Names tried when a damaged store cannot be removed.
    const NAMES: usize = 4;
    /// Further reads of an entry that does not decrypt, and the pause before each.
    const RETRIES: u32 = 2;
    const RETRY_PAUSE: Duration = Duration::from_millis(100);

    pub trait Stores: Send + Sync {
        fn open(&self, name: &str) -> Result<Arc<CredentialStore>, Error>;
        /// Removes a store with its key and entries; `false` if there was nothing to remove.
        fn delete(&self, name: &str) -> Result<bool, Error>;
        /// Whether the store was created earlier, also one whose key is gone.
        fn exists(&self, name: &str) -> Result<bool, Error>;
        fn modifiers(&self) -> Option<HashMap<&'static str, &'static str>> {
            None
        }
    }

    #[derive(Default)]
    struct Current {
        /// `None` until the stores on disk were looked at.
        index: Option<usize>,
        store: Option<Arc<CredentialStore>>,
        /// Damaged stores this process used: they cannot be removed before it ends.
        stale: Vec<Arc<CredentialStore>>,
    }

    pub struct Vault<S> {
        stores: S,
        service: &'static str,
        current: Mutex<Current>,
    }

    /// The store's name; a second store (say for the database key) takes another base name, so that
    /// discarding the account's never touches it.
    fn name_of(index: usize) -> String {
        match index {
            0 => "zeima".to_string(),
            n => format!("zeima-{}", n + 1),
        }
    }

    fn message(err: &Error) -> String {
        format!("secure storage: {err}")
    }

    impl<S: Stores> Vault<S> {
        pub fn new(stores: S, service: &'static str) -> Self {
            Self {
                stores,
                service,
                current: Default::default(),
            }
        }

        /// The store used last: a later name exists only because the earlier ones were given up.
        fn latest(&self) -> Result<usize, String> {
            for index in (0..NAMES).rev() {
                match self.stores.exists(&name_of(index)) {
                    Ok(true) | Err(Error::BadStoreFormat(_)) => return Ok(index),
                    Ok(false) => {}
                    Err(err) => return Err(message(&err)),
                }
            }
            Ok(0)
        }

        /// Removes the stores under the other names. One that is in use stays until the next start.
        fn remove_others(&self, index: usize) {
            for other in (0..NAMES).filter(|other| *other != index) {
                let _ = self.stores.delete(&name_of(other));
            }
        }

        /// The store used last, or the first one that opens from there. One whose key is gone is removed,
        /// or else left and the next name used.
        fn open(&self, current: &mut Current) -> Result<Arc<CredentialStore>, String> {
            if let Some(store) = &current.store {
                return Ok(store.clone());
            }
            let mut index = match current.index {
                Some(index) => index,
                None => self.latest()?,
            };
            while index < NAMES {
                current.index = Some(index);
                let name = name_of(index);
                let mut opened = self.stores.open(&name);
                if matches!(opened, Err(Error::BadStoreFormat(_)))
                    && matches!(self.stores.delete(&name), Ok(true))
                {
                    opened = self.stores.open(&name);
                }
                match opened {
                    Ok(store) => {
                        current.store = Some(store.clone());
                        self.remove_others(index);
                        return Ok(store);
                    }
                    Err(Error::BadStoreFormat(_)) => index += 1,
                    // Anything else may pass: nothing is deleted.
                    Err(err) => return Err(message(&err)),
                }
            }
            current.index = Some(index);
            Err("secure storage: no usable store".into())
        }

        /// A store that turned out damaged while in use.
        fn discard(&self, current: &mut Current) {
            let store = current.store.take();
            let index = current.index.unwrap_or_default();
            if !matches!(self.stores.delete(&name_of(index)), Ok(true)) {
                current.stale.extend(store);
                current.index = Some(index + 1);
            }
        }

        fn entry(&self, current: &mut Current, name: &str) -> Result<Entry, String> {
            self.open(current)?
                .build(self.service, name, self.stores.modifiers().as_ref())
                .map_err(|e| message(&e))
        }

        /// Removes an entry that cannot be read any more.
        fn drop_entry(entry: &Entry) -> Result<(), String> {
            match entry.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(err) => Err(message(&err)),
            }
        }

        pub fn get(&self, name: &str) -> Result<Option<String>, String> {
            let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
            let entry = self.entry(&mut current, name)?;
            let mut read = entry.get_secret();
            // The Android store reports every failed decryption as bad data, a passing one of the
            // Keystore too.
            for _ in 0..RETRIES {
                if !matches!(read, Err(Error::BadDataFormat(..))) {
                    break;
                }
                std::thread::sleep(RETRY_PAUSE);
                read = entry.get_secret();
            }
            match read {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(value) => Ok(Some(value)),
                    Err(_) => Self::drop_entry(&entry).map(|()| None),
                },
                Err(Error::NoEntry) => Ok(None),
                // Kept, in case it can be read later; the next sign-in overwrites it.
                Err(Error::BadDataFormat(..)) => Ok(None),
                Err(Error::BadStoreFormat(_)) => {
                    self.discard(&mut current);
                    Ok(None)
                }
                Err(err) => Err(message(&err)),
            }
        }

        pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
            let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
            match self.entry(&mut current, name)?.set_secret(value.as_bytes()) {
                Ok(()) => Ok(()),
                Err(Error::BadStoreFormat(_)) => {
                    self.discard(&mut current);
                    self.entry(&mut current, name)?
                        .set_secret(value.as_bytes())
                        .map_err(|e| message(&e))
                }
                Err(err) => Err(message(&err)),
            }
        }

        pub fn delete(&self, name: &str) -> Result<(), String> {
            let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
            match self.entry(&mut current, name)?.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => {}
                Err(Error::BadStoreFormat(_)) => self.discard(&mut current),
                Err(err) => return Err(message(&err)),
            }
            // A sign-out leaves the entry under no name.
            for store in &current.stale {
                if let Ok(entry) = store.build(self.service, name, self.stores.modifiers().as_ref()) {
                    Self::drop_entry(&entry)?;
                }
            }
            if let Some(index) = current.index {
                self.remove_others(index);
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use std::any::Any;
        use std::collections::HashSet;

        use keyring_core::api::{CredentialApi, CredentialStoreApi};
        use keyring_core::Credential;

        use super::*;

        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        enum Fault {
            Store,
            Data,
            Platform,
        }

        fn error(fault: Fault) -> Error {
            match fault {
                Fault::Store => Error::BadStoreFormat("Keystore key is missing".into()),
                Fault::Data => Error::BadDataFormat(b"rt-secret".to_vec(), "bad tag".into()),
                Fault::Platform => Error::PlatformFailure("keystore busy".into()),
            }
        }

        #[derive(Default)]
        struct State {
            /// (store, entry) → value.
            entries: HashMap<(String, String), Vec<u8>>,
            /// Entries that fail to read or write with this fault until deleted.
            faults: HashMap<(String, String), Fault>,
            /// Stores that fail to open.
            broken: HashMap<String, Fault>,
            undeletable: HashSet<String>,
            deleted: Vec<String>,
            /// Stores on disk.
            created: HashSet<String>,
            /// Stores this "process" has opened.
            in_use: HashSet<String>,
            /// Entries whose next reads fail with `Data` this many times.
            flaky: HashMap<(String, String), u32>,
        }

        type Shared = Arc<Mutex<State>>;

        struct FakeStore(Shared, String);
        struct FakeEntry(Shared, (String, String));

        impl std::fmt::Debug for FakeStore {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("FakeStore")
            }
        }

        impl CredentialApi for FakeEntry {
            fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
                let mut state = self.0.lock().unwrap();
                match state.faults.get(&self.1) {
                    Some(&f) if f != Fault::Data => Err(error(f)),
                    _ => {
                        state.faults.remove(&self.1);
                        state.entries.insert(self.1.clone(), secret.to_vec());
                        Ok(())
                    }
                }
            }
            fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
                let mut state = self.0.lock().unwrap();
                if let Some(left) = state.flaky.get_mut(&self.1).filter(|left| **left > 0) {
                    *left -= 1;
                    return Err(error(Fault::Data));
                }
                if let Some(&f) = state.faults.get(&self.1) {
                    return Err(error(f));
                }
                state.entries.get(&self.1).cloned().ok_or(Error::NoEntry)
            }
            fn delete_credential(&self) -> keyring_core::Result<()> {
                let mut state = self.0.lock().unwrap();
                // As in the Android store, removing needs no key.
                if let Some(&f) = state.faults.get(&self.1).filter(|f| **f == Fault::Platform) {
                    return Err(error(f));
                }
                state.faults.remove(&self.1);
                state.entries.remove(&self.1).map(drop).ok_or(Error::NoEntry)
            }
            fn get_credential(&self) -> keyring_core::Result<Option<Arc<Credential>>> {
                Ok(None)
            }
            fn get_specifiers(&self) -> Option<(String, String)> {
                None
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        impl CredentialStoreApi for FakeStore {
            fn vendor(&self) -> String {
                "fake".into()
            }
            fn id(&self) -> String {
                self.1.clone()
            }
            fn build(
                &self,
                _service: &str,
                user: &str,
                _modifiers: Option<&HashMap<&str, &str>>,
            ) -> keyring_core::Result<Entry> {
                let key = (self.1.clone(), user.to_string());
                Ok(Entry::new_with_credential(Arc::new(FakeEntry(
                    self.0.clone(),
                    key,
                ))))
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        struct Fake(Shared);

        impl Stores for Fake {
            fn open(&self, name: &str) -> Result<Arc<CredentialStore>, Error> {
                let mut state = self.0.lock().unwrap();
                if let Some(&fault) = state.broken.get(name) {
                    return Err(error(fault));
                }
                state.created.insert(name.into());
                state.in_use.insert(name.into());
                drop(state);
                Ok(Arc::new(FakeStore(self.0.clone(), name.into())))
            }
            fn delete(&self, name: &str) -> Result<bool, Error> {
                let mut state = self.0.lock().unwrap();
                // As the Android store does.
                if state.in_use.contains(name) {
                    return Err(Error::NotSupportedByStore("Store is in use".into()));
                }
                if state.undeletable.contains(name) || !state.created.contains(name) {
                    return Ok(false);
                }
                state.created.remove(name);
                state.broken.remove(name);
                state.entries.retain(|(store, _), _| store != name);
                state.faults.retain(|(store, _), _| store != name);
                state.deleted.push(name.into());
                Ok(true)
            }
            fn exists(&self, name: &str) -> Result<bool, Error> {
                Ok(self.0.lock().unwrap().created.contains(name))
            }
        }

        fn setup() -> (Vault<Fake>, Shared) {
            let state = Shared::default();
            (Vault::new(Fake(state.clone()), "svc"), state)
        }

        fn key(name: &str) -> (String, String) {
            ("zeima".into(), name.into())
        }

        /// The process ends and the app starts again.
        fn restart(state: &Shared) -> Vault<Fake> {
            state.lock().unwrap().in_use.clear();
            Vault::new(Fake(state.clone()), "svc")
        }

        /// A store on disk whose key is gone.
        fn lose_key_of_zeima(state: &Shared) {
            let mut state = state.lock().unwrap();
            state.created.insert("zeima".into());
            state.broken.insert("zeima".into(), Fault::Store);
        }

        #[test]
        fn entries_round_trip() {
            let (vault, _) = setup();
            assert_eq!(vault.get("a"), Ok(None));
            vault.set("a", "value").unwrap();
            assert_eq!(vault.get("a"), Ok(Some("value".into())));
            vault.delete("a").unwrap();
            vault.delete("a").unwrap();
            assert_eq!(vault.get("a"), Ok(None));
        }

        #[test]
        fn a_lost_key_recreates_the_store_and_reads_as_signed_out() {
            let (vault, state) = setup();
            state.lock().unwrap().entries.insert(key("a"), b"old".to_vec());
            lose_key_of_zeima(&state);
            assert_eq!(vault.get("a"), Ok(None));
            assert_eq!(state.lock().unwrap().deleted, ["zeima"]);
            vault.set("a", "new").unwrap();
            assert_eq!(vault.get("a"), Ok(Some("new".into())));
        }

        #[test]
        fn a_store_that_cannot_be_removed_is_left_for_another_name() {
            let (vault, state) = setup();
            lose_key_of_zeima(&state);
            state.lock().unwrap().undeletable.insert("zeima".into());
            vault.set("a", "v").unwrap();
            assert!(state
                .lock()
                .unwrap()
                .entries
                .contains_key(&("zeima-2".into(), "a".into())));
        }

        #[test]
        fn a_key_lost_while_in_use_is_signed_out_and_can_be_written_again() {
            let (vault, state) = setup();
            vault.set("a", "v").unwrap();
            state.lock().unwrap().faults.insert(key("a"), Fault::Store);
            assert_eq!(vault.get("a"), Ok(None));
            vault.set("a", "w").unwrap();
            assert_eq!(vault.get("a"), Ok(Some("w".into())));
        }

        #[test]
        fn an_entry_that_stays_unreadable_is_signed_out_but_kept_until_overwritten() {
            let (vault, state) = setup();
            vault.set("a", "v").unwrap();
            vault.set("b", "keep").unwrap();
            state.lock().unwrap().faults.insert(key("a"), Fault::Data);
            assert_eq!(vault.get("a"), Ok(None));
            assert!(state.lock().unwrap().entries.contains_key(&key("a")));
            assert_eq!(vault.get("b"), Ok(Some("keep".into())));
            assert!(state.lock().unwrap().deleted.is_empty());
            vault.set("a", "w").unwrap();
            assert_eq!(vault.get("a"), Ok(Some("w".into())));
        }

        #[test]
        fn a_decryption_that_fails_in_passing_is_tried_again() {
            let (vault, state) = setup();
            vault.set("a", "v").unwrap();
            for failures in [1, RETRIES] {
                state.lock().unwrap().flaky.insert(key("a"), failures);
                assert_eq!(vault.get("a"), Ok(Some("v".into())), "{failures}");
                assert!(state.lock().unwrap().entries.contains_key(&key("a")));
            }
        }

        /// The store's key is lost while the app uses it, so a second store takes over.
        fn moved_to_a_second_store() -> (Vault<Fake>, Shared) {
            let (vault, state) = setup();
            vault.set("a", "old").unwrap();
            state.lock().unwrap().faults.insert(key("a"), Fault::Store);
            assert_eq!(vault.get("a"), Ok(None));
            vault.set("a", "new").unwrap();
            lose_key_of_zeima(&state);
            (vault, state)
        }

        #[test]
        fn after_a_restart_the_later_store_is_still_the_one_used() {
            let (_, state) = moved_to_a_second_store();
            let vault = restart(&state);
            assert_eq!(vault.get("a"), Ok(Some("new".into())));
            // The abandoned one can be removed now.
            assert_eq!(state.lock().unwrap().deleted, ["zeima"]);
        }

        #[test]
        fn signing_out_removes_the_entry_under_every_name_and_no_other_store() {
            let database = ("zeima-db".to_string(), "a".to_string());
            let (vault, state) = moved_to_a_second_store();
            state.lock().unwrap().created.insert("zeima-db".into());
            state
                .lock()
                .unwrap()
                .entries
                .insert(database.clone(), b"db".to_vec());
            // In the same process: the first store is in use and cannot be removed, its entry can.
            vault.delete("a").unwrap();
            assert_eq!(
                state.lock().unwrap().entries.keys().collect::<Vec<_>>(),
                [&database]
            );
            // And after a restart.
            let (_, state) = moved_to_a_second_store();
            state.lock().unwrap().created.insert("zeima-db".into());
            state
                .lock()
                .unwrap()
                .entries
                .insert(database.clone(), b"db".to_vec());
            restart(&state).delete("a").unwrap();
            assert_eq!(
                state.lock().unwrap().entries.keys().collect::<Vec<_>>(),
                [&database]
            );
            assert!(!state.lock().unwrap().deleted.contains(&"zeima-db".into()));
        }

        #[test]
        fn a_platform_failure_deletes_nothing() {
            let (vault, state) = setup();
            vault.set("a", "v").unwrap();
            state.lock().unwrap().faults.insert(key("a"), Fault::Platform);
            for err in [
                vault.get("a").unwrap_err(),
                vault.set("a", "w").unwrap_err(),
                vault.delete("a").unwrap_err(),
            ] {
                assert!(
                    err.contains("keystore busy") && !err.contains("secret-value"),
                    "{err}"
                );
            }
            state.lock().unwrap().faults.clear();
            assert_eq!(vault.get("a"), Ok(Some("v".into())));
            assert!(state.lock().unwrap().deleted.is_empty());
            // Neither does one while opening.
            let (vault, state) = setup();
            state
                .lock()
                .unwrap()
                .broken
                .insert("zeima".into(), Fault::Platform);
            assert!(vault.get("a").is_err());
            assert!(state.lock().unwrap().deleted.is_empty());
        }
    }
}

#[cfg(desktop)]
impl SecretStore for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        let Some(head) = read(name)? else {
            return Ok(None);
        };
        let (count, first) = head
            .split_once('\n')
            .and_then(|(n, rest)| Some((n.parse::<usize>().ok()?, rest)))
            .ok_or("keychain: unknown entry format")?;
        let mut value = first.to_string();
        for i in 1..count {
            value += &read(&chunk_name(name, i))?.ok_or("keychain: entry is incomplete")?;
        }
        Ok(Some(value))
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if value.len() > MAX_SECRET_BYTES {
            return Err(format!("secrets are limited to {} KB", MAX_SECRET_BYTES / 1024));
        }
        let old = Self::chunk_count(name).unwrap_or(1);
        let parts = chunks(value);
        for (i, part) in parts.iter().enumerate().skip(1) {
            entry(&chunk_name(name, i))?
                .set_secret(part.as_bytes())
                .map_err(|e| format!("keychain: {e}"))?;
        }
        // The header last: a failed write above leaves the old value whole.
        entry(name)?
            .set_secret(format!("{}\n{}", parts.len(), parts[0]).as_bytes())
            .map_err(|e| format!("keychain: {e}"))?;
        for i in parts.len()..old {
            remove(&chunk_name(name, i))?;
        }
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        let count = Self::chunk_count(name).unwrap_or(1);
        remove(name)?;
        for i in 1..count {
            remove(&chunk_name(name, i))?;
        }
        Ok(())
    }
}

/// In-memory store for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemorySecrets(pub std::sync::Mutex<std::collections::HashMap<String, String>>);

#[cfg(test)]
impl SecretStore for MemorySecrets {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if value.len() > MAX_SECRET_BYTES {
            return Err("too long".into());
        }
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_split_at_char_boundaries() {
        assert_eq!(chunks(""), vec![""]);
        let long = "ä".repeat(CHUNK_BYTES); // 2 bytes each
        let parts = chunks(&long);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.len() <= CHUNK_BYTES));
        assert_eq!(parts.concat(), long);
    }

    /// Uses the real keychain: `cargo test -p zeima keychain -- --ignored`.
    #[test]
    #[ignore]
    fn keychain_round_trip() {
        let name = "addon:dev.zeima.test:secret:round-trip";
        let long = "x".repeat(5_000);
        Keychain.set(name, &long).unwrap();
        assert_eq!(Keychain.get(name).unwrap().as_deref(), Some(long.as_str()));
        Keychain.set(name, "short").unwrap();
        assert_eq!(Keychain.get(name).unwrap().as_deref(), Some("short"));
        assert_eq!(read(&chunk_name(name, 1)).unwrap(), None);
        Keychain.delete(name).unwrap();
        assert_eq!(Keychain.get(name).unwrap(), None);
        Keychain.delete(name).unwrap();
    }
}
