//! Secrets a person types into an add-on's `secret` settings. A secret is saved for the address of the setting it
//! is `bound_to` (scheme, host and port) and is given to the add-on only while that setting still leads there.
//!
//! The value lives in the keychain only (`setting:<key>`, with the address); the database records that it is set,
//! the address, and the entry's name so that uninstalling deletes it. It is never part of the settings, the
//! plugin config or anything returned to the web view.

use serde::{Deserialize, Serialize};
use zeima_core::addon::{address_origin, is_private_host, AddonManifest, SettingType};
use zeima_core::{AddonRecord, Core};

use crate::secrets::{entry_name, Secrets};

/// Largest secret a person can enter.
pub const MAX_VALUE_BYTES: usize = 4 * 1024;

/// The keychain value.
#[derive(Serialize, Deserialize)]
struct Stored {
    v: u8,
    /// `scheme://host:port` the secret was saved for.
    origin: String,
    secret: String,
}

pub fn secret_name(key: &str) -> String {
    format!("setting:{key}")
}

/// The setting `key` is bound to, if `key` is a secret setting.
pub fn bound_to<'a>(manifest: &'a AddonManifest, key: &str) -> Option<&'a str> {
    manifest
        .settings
        .iter()
        .find(|f| f.key == key && f.kind == SettingType::Secret)?
        .bound_to
        .as_deref()
}

/// Why no secret can be saved for (or sent to) an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressProblem {
    /// No usable address.
    Missing,
    /// `http` to a host that is not one the person typed on their own network.
    Insecure,
}

/// Where the address in setting `host_key` leads with the saved `record`, if a secret may go there.
pub fn origin_of(
    manifest: &AddonManifest,
    record: &AddonRecord,
    host_key: &str,
) -> Result<String, AddressProblem> {
    let values = crate::addons::config(manifest, &record.settings);
    let address = values.get(host_key).ok_or(AddressProblem::Missing)?;
    let origin = address_origin(address).ok_or(AddressProblem::Missing)?;
    if let Some(rest) = origin.strip_prefix("http://") {
        let host = rest.rsplit_once(':').map_or(rest, |(host, _)| host);
        let typed = crate::addons::private_hosts(manifest, &record.settings);
        if !(is_private_host(host) && typed.iter().any(|t| t == host)) {
            return Err(AddressProblem::Insecure);
        }
    }
    Ok(origin)
}

/// The origin each of the add-on's secret settings currently leads to.
pub fn origins(
    manifest: &AddonManifest,
    record: &AddonRecord,
) -> std::collections::BTreeMap<String, Option<String>> {
    manifest
        .settings
        .iter()
        .filter(|f| f.kind == SettingType::Secret)
        .filter_map(|f| {
            let origin = origin_of(manifest, record, f.bound_to.as_deref()?).ok();
            Some((f.key.clone(), origin))
        })
        .collect()
}

/// A value a person entered, without surrounding space.
pub fn check_value(value: &str) -> Result<&str, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        Err("is required")
    } else if value.len() > MAX_VALUE_BYTES {
        Err("is too long")
    } else if value.chars().any(char::is_control) {
        // It ends up in a request header.
        Err("must be a single line")
    } else {
        Ok(value)
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

/// Saves `value` for `origin`.
pub async fn store(
    core: &Core,
    secrets: &Secrets,
    addon_id: &str,
    key: &str,
    origin: &str,
    value: &str,
) -> Result<(), String> {
    let stored = serde_json::to_string(&Stored {
        v: 1,
        origin: origin.into(),
        secret: value.into(),
    })
    .map_err(|e| e.to_string())?;
    // Not usable while it is written; the name is recorded first so that nothing is left behind.
    core.set_addon_setting_secret(addon_id, key, None)
        .await
        .map_err(|e| e.to_string())?;
    let (secrets, entry) = (secrets.clone(), entry_name(addon_id, &secret_name(key)));
    blocking(move || secrets.set(&entry, &stored)).await?;
    core.set_addon_setting_secret(addon_id, key, Some(origin))
        .await
        .map_err(|e| e.to_string())
}

/// Forgets a secret. It is unusable even if the keychain refuses to delete it (then its name stays recorded).
pub async fn clear(core: &Core, secrets: &Secrets, addon_id: &str, key: &str) -> Result<(), String> {
    let recorded = core
        .addon_setting_secrets(addon_id)
        .await
        .map_err(|e| e.to_string())?;
    if !recorded.contains_key(key) {
        return Ok(());
    }
    core.set_addon_setting_secret(addon_id, key, None)
        .await
        .map_err(|e| e.to_string())?;
    let (secrets, entry) = (secrets.clone(), entry_name(addon_id, &secret_name(key)));
    blocking(move || secrets.delete(&entry)).await?;
    core.set_addon_secret_name(addon_id, &secret_name(key), false)
        .await
        .map_err(|e| e.to_string())
}

/// The secret, if it was saved for `origin` (database and keychain agree). Blocks on the keychain.
pub fn read(
    secrets: &Secrets,
    addon_id: &str,
    key: &str,
    recorded: Option<&str>,
    origin: &str,
) -> Result<Option<String>, String> {
    if recorded != Some(origin) {
        return Ok(None);
    }
    let Some(text) = secrets.get(&entry_name(addon_id, &secret_name(key)))? else {
        return Ok(None);
    };
    Ok(serde_json::from_str::<Stored>(&text)
        .ok()
        .filter(|s| s.v == 1 && s.origin == origin)
        .map(|s| s.secret))
}
