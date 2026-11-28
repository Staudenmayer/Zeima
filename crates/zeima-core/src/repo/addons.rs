//! Installed addons, their key-value storage and the names of their
//! keychain entries (device-local, not synced).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::not_found;
use crate::addon::{OAuthConfig, Permission};
use crate::db::Core;
use crate::{Error, Result};

/// Limits for an addon's key-value storage.
pub const KV_MAX_KEYS: i64 = 10_000;
pub const KV_MAX_VALUE_BYTES: usize = 1024 * 1024;
pub const KV_MAX_KEY_BYTES: usize = 256;
/// All values of one addon together: a store for settings and caches, not a second disk.
pub const KV_MAX_TOTAL_BYTES: i64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AddonRecord {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    pub granted: Vec<Permission>,
    /// Settings form values by key.
    pub settings: BTreeMap<String, String>,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub installed_at: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub updated_at: i64,
    /// When the add-on (`enabled`) or a yes/no setting (`setting:<key>`) was last switched on.
    #[serde(skip)]
    pub switched_on: BTreeMap<String, i64>,
}

/// What a person agreed to for one organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonOrgConsent {
    /// The address (`scheme://host:port`) it was given for.
    pub origin: String,
    /// The notes may go along.
    pub notes: bool,
}

fn from_row(r: &SqliteRow) -> Result<AddonRecord> {
    Ok(AddonRecord {
        id: r.try_get("id")?,
        version: r.try_get("version")?,
        enabled: r.try_get("enabled")?,
        granted: serde_json::from_str(&r.try_get::<String, _>("granted_json")?)?,
        settings: serde_json::from_str(&r.try_get::<String, _>("settings_json")?)?,
        installed_at: r.try_get("installed_at")?,
        updated_at: r.try_get("updated_at")?,
        switched_on: serde_json::from_str(&r.try_get::<String, _>("switched_on_json")?)?,
    })
}

impl Core {
    pub async fn list_addons(&self) -> Result<Vec<AddonRecord>> {
        let rows = sqlx::query("SELECT * FROM addon ORDER BY id")
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn get_addon(&self, id: &str) -> Result<AddonRecord> {
        let row = sqlx::query("SELECT * FROM addon WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| not_found("addon", id))?;
        from_row(&row)
    }

    /// Records an installed (or updated) addon. An update keeps the enabled
    /// flag and settings; the granted permissions are replaced.
    pub async fn save_addon(&self, id: &str, version: &str, granted: &[Permission]) -> Result<AddonRecord> {
        let now = self.now_ms();
        sqlx::query(
            "INSERT INTO addon (id, version, granted_json, installed_at, updated_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET version = excluded.version,
                granted_json = excluded.granted_json, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(version)
        .bind(serde_json::to_string(granted)?)
        .bind(now)
        .bind(now)
        .execute(self.pool())
        .await?;
        self.get_addon(id).await
    }

    pub async fn set_addon_enabled(&self, id: &str, enabled: bool) -> Result<AddonRecord> {
        let old = self.get_addon(id).await?;
        let now = self.now_ms();
        let mut switched = old.switched_on;
        if enabled && !old.enabled {
            switched.insert("enabled".into(), now);
        }
        sqlx::query("UPDATE addon SET enabled = ?, switched_on_json = ?, updated_at = ? WHERE id = ?")
            .bind(enabled)
            .bind(serde_json::to_string(&switched)?)
            .bind(now)
            .bind(id)
            .execute(self.pool())
            .await?;
        self.get_addon(id).await
    }

    pub async fn set_addon_settings(
        &self,
        id: &str,
        settings: &BTreeMap<String, String>,
    ) -> Result<AddonRecord> {
        let old = self.get_addon(id).await?;
        let now = self.now_ms();
        let mut switched = old.switched_on;
        for (key, value) in settings {
            if value == "true" && old.settings.get(key) != Some(value) {
                switched.insert(format!("setting:{key}"), now);
            }
        }
        sqlx::query("UPDATE addon SET settings_json = ?, switched_on_json = ?, updated_at = ? WHERE id = ?")
            .bind(serde_json::to_string(settings)?)
            .bind(serde_json::to_string(&switched)?)
            .bind(now)
            .bind(id)
            .execute(self.pool())
            .await?;
        self.get_addon(id).await
    }

    /// What the person entered for the add-on's accounts, by provider id. Kept across updates, removed with
    /// the add-on; never given to the add-on itself.
    pub async fn addon_oauth_config(&self, id: &str) -> Result<BTreeMap<String, OAuthConfig>> {
        let json: String = sqlx::query_scalar("SELECT oauth_config_json FROM addon WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await?
            .ok_or_else(|| not_found("addon", id))?;
        Ok(serde_json::from_str(&json)?)
    }

    /// Stores what the person entered for one provider; `None` removes it.
    pub async fn set_addon_oauth_config(
        &self,
        id: &str,
        provider_id: &str,
        config: Option<&OAuthConfig>,
    ) -> Result<()> {
        let mut tx = self.pool().begin().await?;
        let json: String = sqlx::query_scalar("SELECT oauth_config_json FROM addon WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| not_found("addon", id))?;
        let mut all: BTreeMap<String, OAuthConfig> = serde_json::from_str(&json)?;
        match config {
            Some(config) => all.insert(provider_id.to_string(), config.clone()),
            None => all.remove(provider_id),
        };
        sqlx::query("UPDATE addon SET oauth_config_json = ?, updated_at = ? WHERE id = ?")
            .bind(serde_json::to_string(&all)?)
            .bind(self.now_ms())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Removes the addon and its storage.
    pub async fn delete_addon(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM addon WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn addon_kv_get(&self, addon_id: &str, key: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT value FROM addon_kv WHERE addon_id = ? AND key = ?")
                .bind(addon_id)
                .bind(key)
                .fetch_optional(self.pool())
                .await?,
        )
    }

    /// Stores a value; `None` deletes the key.
    pub async fn addon_kv_set(&self, addon_id: &str, key: &str, value: Option<&str>) -> Result<()> {
        if key.is_empty() || key.len() > KV_MAX_KEY_BYTES {
            return Err(Error::validation("key", format!("1–{KV_MAX_KEY_BYTES} bytes")));
        }
        let Some(value) = value else {
            sqlx::query("DELETE FROM addon_kv WHERE addon_id = ? AND key = ?")
                .bind(addon_id)
                .bind(key)
                .execute(self.pool())
                .await?;
            return Ok(());
        };
        if value.len() > KV_MAX_VALUE_BYTES {
            return Err(Error::validation("value", "at most 1 MB"));
        }
        let mut tx = self.pool().begin().await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM addon_kv WHERE addon_id = ? AND key != ?")
            .bind(addon_id)
            .bind(key)
            .fetch_one(&mut *tx)
            .await?;
        if count >= KV_MAX_KEYS {
            return Err(Error::validation(
                "key",
                format!("at most {KV_MAX_KEYS} keys per addon"),
            ));
        }
        let used: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(LENGTH(CAST(value AS BLOB))), 0) FROM addon_kv WHERE addon_id = ? AND key != ?")
            .bind(addon_id)
            .bind(key)
            .fetch_one(&mut *tx)
            .await?;
        if used + value.len() as i64 > KV_MAX_TOTAL_BYTES {
            return Err(Error::validation(
                "value",
                "an addon may store at most 5 MB in all",
            ));
        }
        sqlx::query(
            "INSERT INTO addon_kv (addon_id, key, value) VALUES (?, ?, ?)
             ON CONFLICT (addon_id, key) DO UPDATE SET value = excluded.value",
        )
        .bind(addon_id)
        .bind(key)
        .bind(value)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Names of the keychain entries the addon owns, sorted.
    pub async fn addon_secret_names(&self, addon_id: &str) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT name FROM addon_secret WHERE addon_id = ? ORDER BY name")
                .bind(addon_id)
                .fetch_all(self.pool())
                .await?,
        )
    }

    /// Records whether the keychain holds the entry `name` for the addon.
    pub async fn set_addon_secret_name(&self, addon_id: &str, name: &str, present: bool) -> Result<()> {
        let sql = if present {
            "INSERT OR IGNORE INTO addon_secret (addon_id, name) VALUES (?, ?)"
        } else {
            "DELETE FROM addon_secret WHERE addon_id = ? AND name = ?"
        };
        sqlx::query(sql)
            .bind(addon_id)
            .bind(name)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Secret settings with a keychain entry (`setting:<key>`), by setting key: the address each is saved for,
    /// `None` once cleared (the entry may still await deletion).
    pub async fn addon_setting_secrets(&self, addon_id: &str) -> Result<BTreeMap<String, Option<String>>> {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT substr(name, 9), origin FROM addon_secret WHERE addon_id = ? AND substr(name, 1, 8) = 'setting:'",
        )
        .bind(addon_id)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// Organization workspaces the person allowed the add-on to receive entries of, with what each consent covers.
    pub async fn addon_org_consents(&self, addon_id: &str) -> Result<BTreeMap<String, AddonOrgConsent>> {
        let rows: Vec<(String, String, bool)> =
            sqlx::query_as("SELECT workspace_id, origin, notes FROM addon_org_consent WHERE addon_id = ?")
                .bind(addon_id)
                .fetch_all(self.pool())
                .await?;
        Ok(rows
            .into_iter()
            .map(|(workspace, origin, notes)| (workspace, AddonOrgConsent { origin, notes }))
            .collect())
    }

    /// Records (`Some`) or revokes (`None`) a consent. The add-on counts as changed.
    pub async fn set_addon_org_consent(
        &self,
        addon_id: &str,
        workspace_id: &str,
        consent: Option<&AddonOrgConsent>,
    ) -> Result<()> {
        match consent {
            Some(consent) => {
                sqlx::query(
                    "INSERT INTO addon_org_consent (addon_id, workspace_id, origin, notes) VALUES (?, ?, ?, ?)
                     ON CONFLICT (addon_id, workspace_id) DO UPDATE SET origin = excluded.origin, notes = excluded.notes",
                )
                .bind(addon_id)
                .bind(workspace_id)
                .bind(&consent.origin)
                .bind(consent.notes)
                .execute(self.pool())
                .await?;
            }
            None => {
                for sql in [
                    "DELETE FROM addon_org_consent WHERE addon_id = ? AND workspace_id = ?",
                    "DELETE FROM addon_org_linked WHERE addon_id = ? AND workspace_id = ?",
                ] {
                    sqlx::query(sql)
                        .bind(addon_id)
                        .bind(workspace_id)
                        .execute(self.pool())
                        .await?;
                }
            }
        }
        self.touch_addon(addon_id).await
    }

    /// Remembers that the add-on was given an organization's entry with one of its fields (`linked`), or that it was
    /// told the link is gone. Either way the entry stays one it knows.
    pub async fn set_addon_org_linked(
        &self,
        addon_id: &str,
        workspace_id: &str,
        entry_id: &str,
        linked: bool,
    ) -> Result<()> {
        let sql = if linked {
            "INSERT INTO addon_org_linked (addon_id, workspace_id, entry_id) VALUES (?, ?, ?)
             ON CONFLICT (addon_id, workspace_id, entry_id) DO UPDATE SET removed = 0"
        } else {
            "UPDATE addon_org_linked SET removed = 1 WHERE addon_id = ? AND workspace_id = ? AND entry_id = ?"
        };
        sqlx::query(sql)
            .bind(addon_id)
            .bind(workspace_id)
            .bind(entry_id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// `None`: the add-on never got this entry with its field. `Some(true)`: it was since told the link is gone.
    pub async fn addon_org_linked(
        &self,
        addon_id: &str,
        workspace_id: &str,
        entry_id: &str,
    ) -> Result<Option<bool>> {
        Ok(sqlx::query_scalar(
            "SELECT removed FROM addon_org_linked WHERE addon_id = ? AND workspace_id = ? AND entry_id = ?",
        )
        .bind(addon_id)
        .bind(workspace_id)
        .bind(entry_id)
        .fetch_optional(self.pool())
        .await?)
    }

    /// Moves the add-on's `updated_at`: something it is configured with changed.
    async fn touch_addon(&self, id: &str) -> Result<()> {
        sqlx::query("UPDATE addon SET updated_at = ? WHERE id = ?")
            .bind(self.now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Records a secret setting's keychain entry and the address it is saved for (`None`: not usable).
    pub async fn set_addon_setting_secret(
        &self,
        addon_id: &str,
        key: &str,
        origin: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO addon_secret (addon_id, name, origin) VALUES (?, ?, ?)
             ON CONFLICT (addon_id, name) DO UPDATE SET origin = excluded.origin",
        )
        .bind(addon_id)
        .bind(format!("setting:{key}"))
        .bind(origin)
        .execute(self.pool())
        .await?;
        self.touch_addon(addon_id).await
    }

    /// Keys starting with `prefix`, sorted.
    pub async fn addon_kv_keys(&self, addon_id: &str, prefix: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT key FROM addon_kv WHERE addon_id = ? AND substr(key, 1, length(?)) = ? ORDER BY key",
        )
        .bind(addon_id)
        .bind(prefix)
        .bind(prefix)
        .fetch_all(self.pool())
        .await?)
    }
}
