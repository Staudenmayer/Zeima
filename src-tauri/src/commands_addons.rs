//! Addon management, connected accounts, addon report exports, timeline
//! items and quick-switch suggestions.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use zeima_addon_sdk as sdk;
use zeima_core::addon::{AddonManifest, OAuthConfig, OAuthProvider, SettingType};
use zeima_core::addon_sig::SignatureCheck;
use zeima_core::entry_fields::{EntryFieldValue, EntryFields};
use zeima_core::report::ReportQuery;
use zeima_core::{AddonOrgConsent, AddonRecord, Core};

use crate::addons::{addons_dir, read_manifest, Addons, HostServices, MANIFEST_FILE};
use crate::commands::{CmdError, CmdResult};
use crate::commands_report::{ask_save_path, write_file};
use crate::oauth::{self, AddonProvider, Binding, TokenCache};
use crate::secrets::{entry_name, Keychain, Secrets};
use crate::state::AppState;

/// Largest accepted WASM module.
const MAX_WASM_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonInfo {
    pub record: AddonRecord,
    /// `None` if the installed files are missing or broken (see `error`).
    pub manifest: Option<AddonManifest>,
    pub loaded: bool,
    pub error: Option<String>,
    /// `[[oauth]]` providers with a connected account.
    pub connected: Vec<String>,
    /// An `[[oauth]]` provider lacks a client id or tenant, so it cannot be connected yet.
    pub needs_setup: bool,
    /// Who made it, as far as the app can tell.
    pub signature: SignatureCheck,
    /// Why an organization the person belongs to does not let it run (and it is not running).
    pub blocked: Option<String>,
    /// The `secret` settings; the values are never sent here.
    pub secrets: Vec<AddonSecretStatus>,
    /// It belongs to an account that is not signed in: it does not run and can only be removed.
    pub paused: bool,
}

/// Whether a secret setting has a value for the address in effect.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonSecretStatus {
    pub key: String,
    /// The host it is saved for; `None` while nothing usable is saved.
    pub saved_for: Option<String>,
}

/// `host` or `host:port` of an origin, the default port left out.
fn display_host(origin: &str) -> String {
    let (default, rest) = match origin.strip_prefix("https://") {
        Some(rest) => (":443", rest),
        None => (":80", origin.strip_prefix("http://").unwrap_or(origin)),
    };
    rest.strip_suffix(default).unwrap_or(rest).to_string()
}

async fn secret_status(
    core: &Core,
    manifest: &AddonManifest,
    record: &AddonRecord,
) -> Vec<AddonSecretStatus> {
    let recorded = core.addon_setting_secrets(&record.id).await.unwrap_or_default();
    crate::addon_secrets::origins(manifest, record)
        .into_iter()
        .map(|(key, origin)| {
            let saved = recorded.get(&key).cloned().flatten();
            AddonSecretStatus {
                saved_for: saved
                    .filter(|s| Some(s) == origin.as_ref())
                    .map(|s| display_host(&s)),
                key,
            }
        })
        .collect()
}

/// Forgets the secrets saved for an address that is no longer the one in effect.
async fn drop_stale_secrets(
    core: &Core,
    secrets: &Secrets,
    manifest: &AddonManifest,
    record: &AddonRecord,
) -> CmdResult<()> {
    let current = crate::addon_secrets::origins(manifest, record);
    for (key, saved) in core.addon_setting_secrets(&record.id).await? {
        let keep = saved.is_some() && current.get(&key) == Some(&saved);
        // A field that is no secret any more keeps its entry until uninstall: nothing reads it.
        if !keep && current.contains_key(&key) {
            if let Err(e) = crate::addon_secrets::clear(core, secrets, &record.id, &key).await {
                eprintln!("addon {}: {e}", record.id);
            }
        }
    }
    Ok(())
}

/// A package the user picked, before installing.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonPackage {
    pub path: String,
    pub manifest: AddonManifest,
    /// Version already installed, if this is an update.
    pub installed_version: Option<String>,
    /// The app is new enough (`min_app_version`).
    pub compatible: bool,
    /// Who made it.
    pub signature: SignatureCheck,
    /// Why this device may not install it (an organization's rules, or a signature that does not match).
    pub blocked: Option<String>,
}

fn io_err(e: impl ToString) -> CmdError {
    CmdError::other("io", e)
}

/// The first thing every command that takes an add-on id does: the id becomes a folder name and a keychain entry,
/// so only what the manifest rule allows gets any further.
fn ensure_addon_id(id: &str) -> CmdResult<()> {
    if zeima_core::addon::is_addon_id(id) {
        Ok(())
    } else {
        Err(invalid("not an add-on id"))
    }
}

/// Where an install is assembled before it replaces the add-on folder. The name starts with '.', which no add-on
/// id does, so it can never be the folder of an installed add-on.
fn staging_dir(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    root.join(format!(".staging-{id}"))
}

fn invalid(message: impl ToString) -> CmdError {
    CmdError {
        code: "validation".into(),
        message: message.to_string(),
        field: Some("addon".into()),
    }
}

fn other_account() -> CmdError {
    CmdError::other(
        "addon_other_account",
        "this add-on belongs to another account: sign in as that account, or remove it",
    )
}

/// Refuses an installed add-on that belongs to an account that is not signed in. Every command that uses an add-on
/// calls this; only removing it does not.
async fn ensure_active(core: &Core, id: &str) -> CmdResult<()> {
    core.get_addon(id).await?;
    if core.addon_active(id).await? {
        Ok(())
    } else {
        Err(other_account())
    }
}

/// Binds the add-on to the signed-in account as it saves a connection; `expected` is who was signed in when the
/// person started (see [`Core::claim_addon`]).
async fn claim(core: &Core, id: &str, expected: Option<&str>) -> CmdResult<()> {
    if core.claim_addon(id, expected).await? {
        Ok(())
    } else {
        Err(other_account())
    }
}

/// For [`oauth::connect`]: claims the add-on for whoever started the sign-in (`expected`) before the grant is stored;
/// the browser may answer after the account changed, and then nothing is stored. Fails with the error code.
fn claim_before_store(
    core: Arc<Core>,
    id: String,
    expected: Option<String>,
) -> impl FnOnce(&oauth::TokenResponse) -> Result<(), String> + Send + 'static {
    move |_| tauri::async_runtime::block_on(claim(&core, &id, expected.as_deref())).map_err(|e| e.code)
}

/// What to tell the person before an add-on that already holds a connection made on this device becomes the
/// signed-in account's; `None` if that is not about to happen.
async fn claim_notice(core: &Core, id: &str, de: bool) -> CmdResult<Option<String>> {
    if core.addon_identity().await?.is_none()
        || core.get_addon(id).await?.owner.is_some()
        || core.addon_secret_names(id).await?.is_empty()
    {
        return Ok(None);
    }
    let account = zeima_core::addon::display_safe(&core.addon_identity_name().await?.unwrap_or_default());
    Ok(Some(if de {
        format!("Dieses Addon hat bereits eine gespeicherte Verbindung. Sie gehört ab jetzt {account} und ist pausiert, solange dieses Konto nicht angemeldet ist.")
    } else {
        format!("This add-on already holds a saved connection. It will belong to {account} from now on and is paused while that account is not signed in.")
    }))
}

async fn info(app: &AppHandle, addons: &Addons, record: AddonRecord) -> AddonInfo {
    let manifest = addons_dir(app)
        .ok()
        .and_then(|d| read_manifest(&d.join(&record.id)).ok());
    let core = &app.state::<AppState>().core;
    let connected = core
        .addon_secret_names(&record.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|n| n.strip_prefix("oauth:").map(str::to_string))
        .collect();
    let dir = addons_dir(app).ok().map(|d| d.join(&record.id));
    let signature = dir
        .as_deref()
        .map(crate::registry::installed_signature)
        .unwrap_or_else(SignatureCheck::unsigned);
    let blocked = addons.blocked(&record.id, &signature);
    let accounts = core.addon_oauth_config(&record.id).await.unwrap_or_default();
    let needs_setup = manifest.as_ref().is_some_and(|m| {
        m.oauth.iter().any(|p| {
            let config = accounts.get(&p.id).cloned().unwrap_or_default();
            p.resolve(&config).is_err()
        })
    });
    let secrets = match &manifest {
        Some(m) => secret_status(core, m, &record).await,
        None => Vec::new(),
    };
    let info = AddonInfo {
        paused: false,
        secrets,
        needs_setup,
        signature,
        blocked,
        connected,
        loaded: addons.is_loaded(&record.id),
        error: addons.error(&record.id),
        manifest,
        record,
    };
    if core.addon_active(&info.record.id).await.unwrap_or(false) {
        info
    } else {
        paused(info)
    }
}

/// A paused add-on as the list shows it: nothing of the owner's connection or settings.
fn paused(mut info: AddonInfo) -> AddonInfo {
    info.paused = true;
    info.record.settings.clear();
    info.connected.clear();
    info.secrets.clear();
    info.needs_setup = false;
    info.loaded = false;
    info.error = None;
    info
}

// --------------------------------------------------------------------------
// Packages: a .zip with addon.toml and the module, or an addon.toml next
// to its module (handy while developing).
// --------------------------------------------------------------------------

/// What a package holds: the manifest (as written, the signature covers its bytes), the module and the
/// signature file if it has one.
pub(crate) struct Package {
    pub manifest: AddonManifest,
    pub manifest_src: Vec<u8>,
    pub wasm: Vec<u8>,
    pub signature: Option<String>,
}

/// Manifest and module bytes of a package.
pub(crate) fn read_package(path: &Path) -> Result<Package, CmdError> {
    if path.file_name().is_some_and(|n| n == MANIFEST_FILE) {
        let dir = path.parent().ok_or_else(|| invalid("no folder"))?;
        let manifest = read_manifest(dir).map_err(invalid)?;
        let wasm_path = dir.join(&manifest.wasm);
        let size = std::fs::metadata(&wasm_path)
            .map_err(|e| invalid(format!("{}: {e}", manifest.wasm)))?
            .len();
        if size > MAX_WASM_BYTES {
            return Err(invalid("the module is larger than 50 MB"));
        }
        let wasm = std::fs::read(&wasm_path).map_err(io_err)?;
        // A manifest next to its module (development) is never signed.
        let manifest_src = std::fs::read(dir.join(MANIFEST_FILE)).map_err(io_err)?;
        return Ok(Package {
            manifest,
            manifest_src,
            wasm,
            signature: None,
        });
    }

    read_zip(std::fs::File::open(path).map_err(io_err)?)
}

/// A package that is already in memory (downloaded and checked): it is parsed from those very bytes, never
/// written to a file and read back, so nothing can swap it in between.
pub(crate) fn read_package_bytes(bytes: Vec<u8>) -> Result<Package, CmdError> {
    read_zip(std::io::Cursor::new(bytes))
}

fn read_zip<R: Read + std::io::Seek>(reader: R) -> Result<Package, CmdError> {
    let mut zip = zip::ZipArchive::new(reader).map_err(|e| invalid(format!("not a zip file: {e}")))?;
    // addon.toml at the root or in one top-level folder.
    let manifest_name = (0..zip.len())
        .filter_map(|i| {
            zip.by_index(i)
                .ok()
                .and_then(|f| f.name().ok().map(|n| n.to_string()))
        })
        .filter(|n| {
            n == MANIFEST_FILE || n.matches('/').count() == 1 && n.ends_with(&format!("/{MANIFEST_FILE}"))
        })
        .min_by_key(|n| n.len())
        .ok_or_else(|| invalid(format!("{MANIFEST_FILE} not found in the package")))?;
    let prefix = manifest_name.trim_end_matches(MANIFEST_FILE).to_string();
    let mut src = String::new();
    let mut manifest_src = Vec::new();
    zip.by_name(&manifest_name)
        .map_err(io_err)?
        .take(1024 * 1024)
        .read_to_end(&mut manifest_src)
        .map_err(io_err)?;
    src.push_str(&String::from_utf8(manifest_src.clone()).map_err(|_| invalid("addon.toml is not text"))?);
    let manifest = AddonManifest::parse(&src).map_err(|e| invalid(e.to_string()))?;
    // Only the two named files are read, so nothing else in the archive
    // (paths like ../x) is ever written to disk.
    let mut entry = zip
        .by_name(&format!("{prefix}{}", manifest.wasm))
        .map_err(|_| invalid(format!("{} not found in the package", manifest.wasm)))?;
    if entry.size() > MAX_WASM_BYTES {
        return Err(invalid("the module is larger than 50 MB"));
    }
    let mut wasm = Vec::new();
    entry
        .by_ref()
        .take(MAX_WASM_BYTES + 1)
        .read_to_end(&mut wasm)
        .map_err(io_err)?;
    if !wasm.starts_with(b"\0asm") {
        return Err(invalid(format!("{} is not a WASM module", manifest.wasm)));
    }
    drop(entry);
    let mut signature = String::new();
    let signed = zip
        .by_name(&format!("{prefix}{}", zeima_core::addon_sig::SIGNATURE_FILE))
        .ok()
        .map(|f| f.take(16 * 1024).read_to_string(&mut signature).is_ok());
    Ok(Package {
        manifest,
        manifest_src,
        wasm,
        signature: signed.unwrap_or(false).then_some(signature),
    })
}

/// How many of a manifest's `allowed_hosts` the install question lists; the rest is summarized as "+N more".
const MAX_HOSTS_SHOWN: usize = 5;

/// The words of the native question: who made it, what it may do, and (for an update) what is new.
fn consent_text(
    manifest: &AddonManifest,
    signature: &SignatureCheck,
    existing: Option<&AddonRecord>,
    de: bool,
) -> String {
    use zeima_core::addon::{display_safe as safe, Permission as P};
    use zeima_core::addon_sig::SignatureStatus as S;
    let label = |p: &P| -> &'static str {
        match (p, de) {
            (P::EntriesRead, false) => "read your time entries",
            (P::EntriesRead, true) => "deine Zeiteinträge lesen",
            (P::EntriesWrite, false) => "create time entries",
            (P::EntriesWrite, true) => "Zeiteinträge anlegen",
            (P::EntryFieldsWrite, false) => "set its own fields on your time entries",
            (P::EntryFieldsWrite, true) => "seine eigenen Felder in deinen Zeiteinträgen setzen",
            (P::ProjectsRead, false) => "read your projects",
            (P::ProjectsRead, true) => "deine Projekte lesen",
            (P::ActivitiesRead, false) => "read your activities",
            (P::ActivitiesRead, true) => "deine Tätigkeiten lesen",
            (P::TagsRead, false) => "read your tags",
            (P::TagsRead, true) => "deine Tags lesen",
            (P::CostCentersRead, false) => "read your cost centers",
            (P::CostCentersRead, true) => "deine Kostenstellen lesen",
            (P::MeetingsRead, false) => "read your meetings and answers",
            (P::MeetingsRead, true) => "deine Besprechungen und Antworten lesen",
            (P::MeetingsRespond, false) => "answer meetings in your name",
            (P::MeetingsRespond, true) => "Besprechungen in deinem Namen beantworten",
            (P::PeopleRead, false) => "read names and email addresses of the people in your meetings",
            (P::PeopleRead, true) => "Namen und E-Mail-Adressen der Personen in deinen Besprechungen lesen",
            (P::AbsencesRead, false) => "read your absences",
            (P::AbsencesRead, true) => "deine Abwesenheiten lesen",
            (P::WorkRead, false) => "read your work days",
            (P::WorkRead, true) => "deine Arbeitstage lesen",
            (P::Notify, false) => "show notifications",
            (P::Notify, true) => "Benachrichtigungen anzeigen",
            (P::Network, false) => "connect to other computers on the network",
            (P::Network, true) => "sich mit anderen Computern im Netzwerk verbinden",
        }
    };
    let who = match (signature.status, &signature.signer) {
        (S::Trusted, Some(name)) => {
            if de {
                format!("Signiert von {}", safe(name))
            } else {
                format!("Signed by {}", safe(name))
            }
        }
        (S::ServerTrusted, Some(name)) => {
            if de {
                format!(
                    "Signiert von {} (vom Server der Installation bestätigt)",
                    safe(name)
                )
            } else {
                format!(
                    "Signed by {} (vouched for by this installation's server)",
                    safe(name)
                )
            }
        }
        (S::UnknownKey, _) => (if de {
            "Von einem unbekannten Herausgeber signiert"
        } else {
            "Signed by an unknown publisher"
        })
        .into(),
        _ => (if de { "Nicht signiert" } else { "Not signed" }).into(),
    };
    let mut hosts: Vec<String> = manifest
        .allowed_hosts
        .iter()
        .take(MAX_HOSTS_SHOWN)
        .map(|h| safe(h))
        .collect();
    if manifest.allowed_hosts.len() > MAX_HOSTS_SHOWN {
        let more = manifest.allowed_hosts.len() - MAX_HOSTS_SHOWN;
        hosts.push(format!("+{more} more"));
    }
    if !manifest.host_settings.is_empty() {
        hosts.push(if de {
            "(Adresse aus den Einstellungen; eine eingetragene Adresse kann im lokalen Netzwerk liegen)"
                .into()
        } else {
            "(the address in its settings; an address you type there may be on your local network)".into()
        });
    }
    let perms: Vec<String> = manifest
        .permissions
        .iter()
        .map(|p| match p {
            P::Network if !hosts.is_empty() => format!("  • {}: {}", label(p), hosts.join(", ")),
            _ => format!("  • {}", label(p)),
        })
        .collect();
    let added: Vec<&P> = existing
        .map(|r| {
            manifest
                .permissions
                .iter()
                .filter(|p| !r.granted.contains(p))
                .collect()
        })
        .unwrap_or_default();
    let mut text = format!(
        "{} {} — {}\n{who}\n\n",
        safe(&manifest.name),
        manifest.version,
        safe(&manifest.author)
    );
    let accounts: Vec<String> = manifest
        .oauth
        .iter()
        .filter_map(|p| {
            let host = p
                .token_url
                .strip_prefix("https://")
                .and_then(|r| r.split(['/', '?']).next())?;
            let mut line = format!("{} ({})", safe(&p.name), safe(host));
            if p.client_id_configurable() {
                line.push_str(if de {
                    "\n    Die App-Registrierung gibst du nach der Installation selbst ein."
                } else {
                    "\n    The app registration is entered by you after installing."
                });
            }
            Some(line)
        })
        .collect();
    text.push_str(if de {
        "Es darf:\n"
    } else {
        "It will be allowed to:\n"
    });
    text.push_str(&if perms.is_empty() {
        if de {
            "  • nichts außer dem eigenen Speicher".to_string()
        } else {
            "  • nothing beyond its own storage".to_string()
        }
    } else {
        perms.join("\n")
    });
    if !accounts.is_empty() {
        text.push_str(if de {
            "\n\nKonten, die es verbinden kann (Anmeldedaten gehen an diese Server):\n  • "
        } else {
            "\n\nAccounts it can connect (sign-in data is sent to these servers):\n  • "
        });
        text.push_str(&accounts.join("\n  • "));
    }
    let fields: Vec<String> = manifest.entry_fields.iter().map(|f| safe(&f.label)).collect();
    if !fields.is_empty() {
        text.push_str(if de {
            "\n\nEs ergänzt deine Zeiteinträge um Felder und durchsucht sie (der Suchtext geht an das Addon; die Werte werden mit den Einträgen synchronisiert):\n  • "
        } else {
            "\n\nIt adds fields to your time entries and searches them (what you type goes to the add-on; the values are synced with the entries):\n  • "
        });
        text.push_str(&fields.join("\n  • "));
    }
    if manifest.org_entries.is_some() {
        text.push_str(if de {
            "\n\nZeiteinträge deiner Organisationen, die mit seinem Feld verknüpft sind, bekommt es nur, wenn du das nach der Installation für jede Organisation einzeln erlaubst."
        } else {
            "\n\nIt gets time entries of your organizations that are linked in its field only if you allow that after installing, for each organization on its own."
        });
    }
    let asked: Vec<String> = manifest
        .settings
        .iter()
        .filter(|f| f.kind == SettingType::Secret)
        .map(|f| safe(&f.label))
        .collect();
    if !asked.is_empty() {
        text.push_str(if de {
            "\n\nGeheimnisse, die du eingeben kannst (es darf sie an die Adresse in seinen Einstellungen senden):\n  • "
        } else {
            "\n\nSecrets you can enter (it may send them to the address in its settings):\n  • "
        });
        text.push_str(&asked.join("\n  • "));
    }
    if existing.is_some() && !added.is_empty() {
        text.push_str(if de {
            "\n\nNEU in dieser Version:\n"
        } else {
            "\n\nNEW in this version:\n"
        });
        text.push_str(
            &added
                .iter()
                .map(|p| format!("  • {}", label(p)))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    text
}

/// A native yes/no. `false` for no (or if the window cannot be shown).
async fn ask_native(app: &AppHandle, title: &str, text: String, yes: &str, no: &str) -> bool {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(text)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(yes.into(), no.into()))
        .show(move |yes| {
            let _ = tx.send(yes);
        });
    rx.await.unwrap_or(false)
}

/// The install question.
async fn ask_consent(app: &AppHandle, text: String, de: bool) -> bool {
    let (title, yes, no) = if de {
        ("Addon installieren?", "Installieren", "Abbrechen")
    } else {
        ("Install addon?", "Install", "Cancel")
    };
    ask_native(app, title, text, yes, no).await
}

fn manifest_toml(manifest: &AddonManifest) -> Result<String, CmdError> {
    toml::to_string_pretty(manifest).map_err(|e| invalid(e.to_string()))
}

/// Lets the user pick a package and shows what it asks for.
#[tauri::command]
#[specta::specta]
pub async fn addon_pick(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
) -> CmdResult<Option<AddonPackage>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Zeima addon", &["zip", "zeimaaddon", "toml"])
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let package = read_package(&path)?;
    let signature = addons.signature_of(&package);
    let blocked = addons.install_blocked(&package.manifest.id, &signature);
    let manifest = package.manifest;
    let installed_version = state.core.get_addon(&manifest.id).await.ok().map(|r| r.version);
    Ok(Some(AddonPackage {
        path: path.display().to_string(),
        compatible: manifest.supports_app(&app.package_info().version.to_string()),
        installed_version,
        signature,
        blocked,
        manifest,
    }))
}

/// Installs (or updates) a package the user has consented to; it is
/// enabled right away with all requested permissions granted.
#[tauri::command]
#[specta::specta]
pub async fn addon_install(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    path: String,
) -> CmdResult<AddonInfo> {
    let package = read_package(&PathBuf::from(&path))?;
    install_package(&app, &state, &addons, package).await
}

/// Whether `a` is an older version than `b` (dot-separated numbers; a pre-release suffix is ignored).
pub(crate) fn version_older(a: &str, b: &str) -> bool {
    let nums = |v: &str| -> Vec<u64> {
        v.split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (mut x, mut y) = (nums(a), nums(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x < y
}

/// Checks a package against what this device allows and installs it (enabled, all requested
/// permissions granted).
pub(crate) async fn install_package(
    app: &AppHandle,
    state: &AppState,
    addons: &Addons,
    package: Package,
) -> CmdResult<AddonInfo> {
    let signature = addons.signature_of(&package);
    if let Some(reason) = addons.install_blocked(&package.manifest.id, &signature) {
        return Err(invalid(reason));
    }
    let Package { manifest, wasm, .. } = package;
    // An update would hand new code the owner's connection.
    if state.core.get_addon(&manifest.id).await.is_ok() {
        ensure_active(&state.core, &manifest.id).await?;
    }
    // An older build is refused: a signature says who made a package, not that it is the newest, and old builds have known flaws.
    if let Ok(installed) = state.core.get_addon(&manifest.id).await {
        if version_older(&manifest.version, &installed.version) {
            return Err(invalid(format!(
                "version {} is older than the installed {}; uninstall the add-on first to go back",
                manifest.version, installed.version
            )));
        }
    }
    // An update comes from the publisher that made the installed add-on: everything the add-on owns (its secrets, its
    // stored data, its connected accounts) is filed under its id, so a different publisher must not inherit it.
    if let Some(dir) = addons_dir(app)
        .ok()
        .map(|d| d.join(&manifest.id))
        .filter(|d| d.exists())
    {
        let installed = crate::registry::installed_signature(&dir);
        if !signature.continues(&installed) {
            return Err(invalid(
                "this package is not from the publisher of the installed add-on; uninstall the add-on first (that also deletes its saved secrets and connected accounts)",
            ));
        }
        // A connected account's token goes to the provider's token endpoint: that host may not change in an update.
        if let Ok(old) = read_manifest(&dir) {
            for p in &manifest.oauth {
                if let Some(o) = old.oauth.iter().find(|o| o.id == p.id) {
                    let host = |u: &str| {
                        u.strip_prefix("https://")
                            .and_then(|r| r.split(['/', '?']).next())
                            .map(str::to_ascii_lowercase)
                    };
                    if host(&o.token_url) != host(&p.token_url) {
                        return Err(invalid(format!(
                            "the token endpoint of account type '{}' changed; uninstall the add-on first to connect it again",
                            p.id
                        )));
                    }
                }
            }
        }
    }
    if !manifest.supports_app(&app.package_info().version.to_string()) {
        return Err(invalid(format!(
            "needs app version {} or newer",
            manifest.min_app_version.clone().unwrap_or_default()
        )));
    }
    // Consent is asked here, by the app itself, and not only in the web view: what runs on the person's machine
    // must not depend on a front end that could be tampered with (or a call that skips it). Everything the
    // manifest asks for is granted by a yes; an update lists what is new.
    let existing = state.core.get_addon(&manifest.id).await.ok();
    let language = state.settings().language();
    let question = consent_text(&manifest, &signature, existing.as_ref(), language == "de");
    if !ask_consent(app, question, language == "de").await {
        return Err(CmdError::other("cancelled", "not installed"));
    }
    let root = addons_dir(app).map_err(io_err)?;
    let target = root.join(&manifest.id);
    let staging = staging_dir(&root, &manifest.id);
    let _ = std::fs::remove_dir_all(&staging);
    let wasm_path = staging.join(&manifest.wasm);
    std::fs::create_dir_all(wasm_path.parent().unwrap_or(&staging)).map_err(io_err)?;
    std::fs::write(&wasm_path, &wasm).map_err(io_err)?;
    std::fs::write(staging.join(MANIFEST_FILE), manifest_toml(&manifest)?).map_err(io_err)?;
    crate::registry::write_signature(&staging, &signature).map_err(io_err)?;
    let old_manifest = read_manifest(&target).ok();
    let _secrets_unchanging = addons.secret_lock.lock().await;
    // While the question was open, the account may have changed.
    if existing.is_some() {
        ensure_active(&state.core, &manifest.id).await?;
    }
    addons.unload(&manifest.id);
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&staging, &target).map_err(io_err)?;

    state
        .core
        .save_addon(&manifest.id, &manifest.version, &manifest.permissions)
        .await?;
    if let Some(old) = &old_manifest {
        let services = HostServices::for_app(app);
        revoke_changed_accounts(&state.core, &services.tokens, &services.secrets, old, &manifest).await?;
    }
    let mut record = state.core.set_addon_enabled(&manifest.id, true).await?;
    // Values that were only the previous version's defaults are not the person's choice (they could name a private
    // host once the default changes).
    if let Some(old) = &old_manifest {
        let kept = crate::addons::without_old_defaults(old, &manifest, &record.settings);
        if kept != record.settings {
            record = state.core.set_addon_settings(&manifest.id, &kept).await?;
        }
    }
    // A setting that became a secret keeps no plain value.
    let mut kept = record.settings.clone();
    kept.retain(|key, _| crate::addon_secrets::bound_to(&manifest, key).is_none());
    if kept != record.settings {
        record = state.core.set_addon_settings(&manifest.id, &kept).await?;
    }
    let services = HostServices::for_app(app);
    drop_stale_secrets(&state.core, &services.secrets, &manifest, &record).await?;
    // A consent was given for the declaration it was asked with.
    let changed = old_manifest
        .as_ref()
        .is_some_and(|old| old.org_entries != manifest.org_entries);
    drop_stale_consents(&state.core, &manifest, &record, changed).await?;
    record = state.core.get_addon(&manifest.id).await?;
    addons.reload(app, &record).await;
    Ok(info(app, addons, record).await)
}

#[tauri::command]
#[specta::specta]
pub async fn addon_list(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
) -> CmdResult<Vec<AddonInfo>> {
    let mut out = Vec::new();
    for record in state.core.list_addons().await? {
        out.push(info(&app, &addons, record).await);
    }
    Ok(out)
}

#[tauri::command]
#[specta::specta]
pub async fn addon_set_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    enabled: bool,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    ensure_active(&state.core, &id).await?;
    let record = state.core.set_addon_enabled(&id, enabled).await?;
    addons.reload(&app, &record).await;
    Ok(info(&app, &addons, record).await)
}

/// Saves the settings form; the addon is reloaded with the new values.
#[tauri::command]
#[specta::specta]
pub async fn addon_save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    settings: BTreeMap<String, String>,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    let dir = addons_dir(&app).map_err(io_err)?.join(&id);
    let manifest = read_manifest(&dir).map_err(invalid)?;
    if let Some(key) = settings
        .keys()
        .find(|k| crate::addon_secrets::bound_to(&manifest, k).is_some())
    {
        return Err(CmdError {
            code: "validation".into(),
            message: "is a secret and is saved on its own".into(),
            field: Some(key.clone()),
        });
    }
    let mut clean = BTreeMap::new();
    for field in manifest.settings.iter().filter(|f| f.kind != SettingType::Secret) {
        let value = settings
            .get(&field.key)
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        let fail = |message: &str| CmdError {
            code: "validation".into(),
            message: message.into(),
            field: Some(field.key.clone()),
        };
        if value.is_empty() {
            if field.required {
                return Err(fail("is required"));
            }
            continue;
        }
        match field.kind {
            SettingType::Number if value.replace(',', ".").parse::<f64>().is_err() => {
                return Err(fail("must be a number"))
            }
            SettingType::Boolean if value != "true" && value != "false" => {
                return Err(fail("must be true or false"))
            }
            SettingType::Select if !field.options.iter().any(|o| o.value == value) => {
                return Err(fail("is not one of the options"))
            }
            _ => {}
        }
        clean.insert(field.key.clone(), value);
    }
    let secrets_unchanging = addons.secret_lock.lock().await;
    ensure_active(&state.core, &id).await?;
    let notes_were_on = notes_on(&manifest, &state.core.get_addon(&id).await?);
    let record = state.core.set_addon_settings(&id, &clean).await?;
    let services = HostServices::for_app(&app);
    drop_stale_secrets(&state.core, &services.secrets, &manifest, &record).await?;
    drop_stale_consents(&state.core, &manifest, &record, false).await?;
    if !notes_were_on && notes_on(&manifest, &record) {
        // Not held while a question is open.
        drop(secrets_unchanging);
        ask_org_notes(&app, &state, &addons, &id).await?;
    }
    let record = state.core.get_addon(&id).await?;
    addons.reload(&app, &record).await;
    tick_now(&app, &addons, &id);
    Ok(info(&app, &addons, record).await)
}

/// Removes the addon, its files, its storage and its keychain entries.
#[tauri::command]
#[specta::specta]
pub async fn addon_uninstall(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
) -> CmdResult<()> {
    ensure_addon_id(&id)?;
    let _secrets_unchanging = addons.secret_lock.lock().await;
    addons.unload(&id);
    addons.cancel_sign_in(&id);
    let dir = addons_dir(&app).map_err(io_err)?.join(&id);
    // A damaged manifest must not stop the uninstall; the recorded names are deleted then.
    let declared = read_manifest(&dir).map(|m| m.oauth).unwrap_or_default();
    let services = HostServices::for_app(&app);
    delete_secrets(&state.core, &services.tokens, &services.secrets, &id, &declared).await?;
    state.core.delete_addon(&id).await?;
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

/// Deletes the add-on's keychain entries. Accounts, declared or only recorded, are revoked: a refresh or sign-in
/// still running must not store a token afterwards, where a later add-on with the same id would find it.
async fn delete_secrets(
    core: &Core,
    tokens: &Arc<TokenCache>,
    secrets: &Secrets,
    id: &str,
    declared: &[OAuthProvider],
) -> CmdResult<()> {
    let mut accounts: BTreeSet<String> = declared.iter().map(|p| p.id.clone()).collect();
    let mut entries = Vec::new();
    for name in core.addon_secret_names(id).await? {
        match name.strip_prefix("oauth:") {
            Some(provider_id) => {
                accounts.insert(provider_id.to_string());
            }
            None => entries.push(entry_name(id, &name)),
        }
    }
    let (tokens, secrets, id) = (tokens.clone(), secrets.clone(), id.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        for provider_id in accounts {
            if let Err(e) = tokens.revoke(&id, &provider_id, secrets.as_ref()) {
                eprintln!("{e}");
            }
        }
        for entry in entries {
            if let Err(e) = secrets.delete(&entry) {
                eprintln!("{e}");
            }
        }
        tokens.forget(&id, None);
    })
    .await
    .map_err(io_err)
}

/// Signs out the accounts whose app registration an update changed.
async fn revoke_changed_accounts(
    core: &Core,
    tokens: &Arc<TokenCache>,
    secrets: &Secrets,
    old: &AddonManifest,
    new: &AddonManifest,
) -> CmdResult<()> {
    let config = core.addon_oauth_config(&new.id).await?;
    for before in &old.oauth {
        let Some(after) = new.oauth.iter().find(|p| p.id == before.id) else {
            continue;
        };
        let entered = config.get(&before.id).cloned().unwrap_or_default();
        let binding = |p: &OAuthProvider| p.resolve(&entered).ok().map(|p| Binding::of(&p));
        let was = binding(before);
        if was.is_none() || was == binding(after) {
            continue;
        }
        // The install goes on if the keychain refuses: the old token is not used with the new registration.
        match disconnect_account(core, tokens, secrets, &new.id, &before.id).await {
            Err(e) if e.code == "keychain" => eprintln!("{}", e.message),
            other => other?,
        }
    }
    Ok(())
}

/// Revokes an account's grant and records it as not connected.
async fn disconnect_account(
    core: &Core,
    tokens: &Arc<TokenCache>,
    secrets: &Secrets,
    id: &str,
    provider_id: &str,
) -> CmdResult<()> {
    let (tokens, secrets) = (tokens.clone(), secrets.clone());
    let (addon, account) = (id.to_string(), provider_id.to_string());
    tauri::async_runtime::spawn_blocking(move || tokens.revoke(&addon, &account, secrets.as_ref()))
        .await
        .map_err(io_err)?
        .map_err(|e| CmdError::other("keychain", e))?;
    core.set_addon_secret_name(id, &oauth::secret_name(provider_id), false)
        .await?;
    Ok(())
}

/// Records a finished sign-in as connected, if it is still wanted: the add-on is installed, still signs in with the
/// app registration the sign-in used, and the account was not revoked meanwhile (`revocations`, from
/// [`oauth::connect`]). Otherwise the grant is removed and the sign-in counts as cancelled.
#[allow(clippy::too_many_arguments)]
async fn finish_sign_in(
    core: &Core,
    tokens: &Arc<TokenCache>,
    secrets: &Secrets,
    dir: &std::path::Path,
    id: &str,
    signed_in: &OAuthProvider,
    revocations: u64,
    expected: Option<&str>,
) -> CmdResult<()> {
    let cancelled = || CmdError::other("cancelled", "the account changed during the sign-in");
    let name = oauth::secret_name(&signed_in.id);
    let mut current = None;
    if core.get_addon(id).await.is_ok() {
        if let Some(declared) = read_manifest(dir)
            .ok()
            .and_then(|m| m.oauth.into_iter().find(|p| p.id == signed_in.id))
        {
            let config = core
                .addon_oauth_config(id)
                .await?
                .remove(&signed_in.id)
                .unwrap_or_default();
            current = declared.resolve(&config).ok().map(|p| Binding::of(&p));
        }
    }
    // Nor if someone else is signed in by now.
    if current != Some(Binding::of(signed_in)) || !core.claim_addon(id, expected).await.unwrap_or(false) {
        let (tokens, secrets) = (tokens.clone(), secrets.clone());
        let (addon, account) = (id.to_string(), signed_in.id.clone());
        let revoked = tauri::async_runtime::spawn_blocking(move || {
            tokens.revoke_unless_revoked_since(&addon, &account, revocations, secrets.as_ref())
        })
        .await
        .map_err(io_err)?
        .map_err(|e| CmdError::other("keychain", e))?;
        if revoked {
            core.set_addon_secret_name(id, &name, false).await?;
        }
        return Err(cancelled());
    }
    core.set_addon_secret_name(id, &name, true).await?;
    // Revoked while this was being recorded: whoever did that may have been done before.
    if tokens.revocations(id, &signed_in.id) != revocations {
        core.set_addon_secret_name(id, &name, false).await?;
        return Err(cancelled());
    }
    Ok(())
}

// --------------------------------------------------------------------------
// Connected accounts (`[[oauth]]`)
// --------------------------------------------------------------------------

/// The providers the loaded add-on's manifest declares.
fn declared_providers(addons: &Addons, id: &str) -> Result<Vec<OAuthProvider>, CmdError> {
    Ok(addons
        .manifest(id)
        .ok_or_else(|| invalid("the addon is not enabled"))?
        .oauth)
}

/// The provider of a loaded add-on with the person's settings filled in; `oauth_not_configured` while it lacks
/// some.
async fn find_provider(
    state: &AppState,
    addons: &Addons,
    id: &str,
    provider_id: &str,
) -> Result<AddonProvider, CmdError> {
    let declared = provider_of(declared_providers(addons, id)?, provider_id)?;
    let config = state
        .core
        .addon_oauth_config(id)
        .await?
        .remove(provider_id)
        .unwrap_or_default();
    resolved(&declared, &config)
}

fn resolved(declared: &OAuthProvider, config: &OAuthConfig) -> Result<AddonProvider, CmdError> {
    AddonProvider::resolve(declared, config).ok_or_else(|| {
        CmdError::other(
            "oauth_not_configured",
            format!("{} is not set up yet", declared.name),
        )
    })
}

/// The provider the manifest declares under `provider_id`.
fn provider_of(providers: Vec<OAuthProvider>, provider_id: &str) -> Result<OAuthProvider, CmdError> {
    providers
        .into_iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| invalid(format!("unknown account type '{provider_id}'")))
}

/// What the browser shows after the redirect.
pub(crate) fn sign_in_pages(language: &str) -> oauth::Pages {
    let (title, ok, failed) = if language == "de" {
        (
            "Zeima",
            "Angemeldet. Du kannst dieses Fenster schließen.",
            "Die Anmeldung ist fehlgeschlagen. Du kannst dieses Fenster schließen.",
        )
    } else {
        (
            "Zeima",
            "Signed in. You can close this window.",
            "The sign-in failed. You can close this window.",
        )
    };
    let page = |text: &str| {
        format!(
            "<!doctype html><html lang=\"{language}\"><meta charset=\"utf-8\"><title>{title}</title>\
             <body style=\"font-family:system-ui,sans-serif;display:grid;place-items:center;height:90vh;margin:0\">\
             <p>{text}</p></body></html>"
        )
    };
    oauth::Pages {
        success: page(ok),
        failure: page(failed),
    }
}

/// Signs in to an addon's account in the system browser. Resolves when the
/// sign-in is done, failed, timed out (5 minutes) or was cancelled (error
/// code `cancelled`).
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    provider_id: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    ensure_active(&state.core, &id).await?;
    // Who the connection is for: asked again before it is stored.
    let expected = state.core.addon_identity().await?;
    let account = find_provider(&state, &addons, &id, &provider_id).await?;
    let provider = account.provider;
    let de = state.settings().language() == "de";
    if let Some(notice) = claim_notice(&state.core, &id, de).await? {
        let (title, yes, no) = if de {
            ("Konto verbinden?", "Verbinden", "Abbrechen")
        } else {
            ("Connect account?", "Connect", "Cancel")
        };
        let name = addons.manifest(&id).map(|m| m.name).unwrap_or_else(|| id.clone());
        let text = format!(
            "{} — {}\n\n{notice}",
            zeima_core::addon::display_safe(&name),
            zeima_core::addon::display_safe(&provider.name)
        );
        if !ask_native(&app, title, text, yes, no).await {
            return Err(CmdError::other("cancelled", "not connected"));
        }
        ensure_active(&state.core, &id).await?;
    }
    let services = HostServices::for_app(&app);
    let cancel = addons.begin_sign_in(&id);
    let pages = sign_in_pages(state.settings().language());
    let opener = app.clone();
    let result = oauth::connect(
        &id,
        &provider,
        &account.grant,
        services.secrets.clone(),
        services.addon_post_form.clone(),
        &services.tokens,
        state.core.now_ms(),
        move |url| crate::trust::open_link(&opener, url),
        cancel,
        &pages,
        claim_before_store(state.core.clone(), id.clone(), expected.clone()),
    )
    .await;
    addons.end_sign_in(&id);
    let revocations = match result {
        Ok(revocations) => revocations,
        Err(e) if e == "cancelled" => return Err(CmdError::other("cancelled", e)),
        Err(e) if e == other_account().code => return Err(other_account()),
        Err(e) => return Err(CmdError::other("oauth", format!("{}: {e}", provider.name))),
    };
    let dir = addons_dir(&app).map_err(io_err)?.join(&id);
    finish_sign_in(
        &state.core,
        &services.tokens,
        &services.secrets,
        &dir,
        &id,
        &provider,
        revocations,
        expected.as_deref(),
    )
    .await?;
    // Sync right away instead of at the next interval.
    addons.tick_soon(&id);
    let record = state.core.get_addon(&id).await?;
    Ok(info(&app, &addons, record).await)
}

/// Stops waiting for a sign-in started with `addon_oauth_connect`.
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_cancel(addons: State<'_, Addons>, id: String) -> CmdResult<()> {
    ensure_addon_id(&id)?;
    addons.cancel_sign_in(&id);
    Ok(())
}

/// Forgets a connected account (the provider may still list the app as
/// authorized until the user removes it there).
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_disconnect(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    provider_id: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    ensure_active(&state.core, &id).await?;
    // Also while not set up: an earlier grant can still be there.
    provider_of(declared_providers(&addons, &id)?, &provider_id)?;
    let services = HostServices::for_app(&app);
    disconnect_account(
        &state.core,
        &services.tokens,
        &services.secrets,
        &id,
        &provider_id,
    )
    .await?;
    let record = state.core.get_addon(&id).await?;
    crate::background::timeline_changed(&app);
    Ok(info(&app, &addons, record).await)
}

// --------------------------------------------------------------------------
// The app registration of a connected account (`[oauth.configurable]`)
// --------------------------------------------------------------------------

/// Where the values in effect come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum OAuthConfigSource {
    /// Entered in the app.
    User,
    /// The package's own.
    Packaged,
    /// There are none.
    None,
}

/// A provider's app registration as it is in effect.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonOAuthSetup {
    pub provider_id: String,
    pub name: String,
    /// Empty if there is none.
    pub client_id: String,
    pub tenant: Option<String>,
    pub source: OAuthConfigSource,
    pub tenant_supported: bool,
    pub client_id_configurable: bool,
    /// It can be connected.
    pub configured: bool,
}

fn oauth_setup(provider: &OAuthProvider, config: &OAuthConfig) -> AddonOAuthSetup {
    let configured = provider.resolve(config).is_ok();
    let entered = (provider.client_id_configurable() && !config.client_id.is_empty())
        || (provider.tenant_param().is_some() && config.tenant.is_some());
    AddonOAuthSetup {
        provider_id: provider.id.clone(),
        name: provider.name.clone(),
        client_id: provider.effective_client_id(config).unwrap_or_default(),
        tenant: provider.effective_tenant(config),
        source: if entered {
            OAuthConfigSource::User
        } else if configured {
            OAuthConfigSource::Packaged
        } else {
            OAuthConfigSource::None
        },
        tenant_supported: provider.tenant_param().is_some(),
        client_id_configurable: provider.client_id_configurable(),
        configured,
    }
}

/// The manifest of an installed add-on (enabled or not).
async fn installed_manifest(app: &AppHandle, state: &AppState, id: &str) -> CmdResult<AddonManifest> {
    state.core.get_addon(id).await?;
    read_manifest(&addons_dir(app).map_err(io_err)?.join(id)).map_err(invalid)
}

/// The app registration of each of the add-on's accounts.
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_config(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<Vec<AddonOAuthSetup>> {
    ensure_addon_id(&id)?;
    ensure_active(&state.core, &id).await?;
    let manifest = installed_manifest(&app, &state, &id).await?;
    let config = state.core.addon_oauth_config(&id).await?;
    Ok(manifest
        .oauth
        .iter()
        .map(|p| oauth_setup(p, &config.get(&p.id).cloned().unwrap_or_default()))
        .collect())
}

/// The words of the native question before an app registration changes: where sign-ins will go.
fn oauth_config_text(
    addon_name: &str,
    provider: &OAuthProvider,
    config: &OAuthConfig,
    reset: bool,
    de: bool,
) -> String {
    use zeima_core::addon::display_safe as safe;
    let none = if de { "(keine)" } else { "(none)" };
    let client_id = provider
        .effective_client_id(config)
        .map(|c| safe(&c).chars().take(128).collect::<String>())
        .unwrap_or_else(|| none.into());
    let intro = match (reset, de) {
        (false, false) => "Change the app registration this add-on signs in with to:",
        (false, true) => "Die App-Registrierung, mit der sich dieses Addon anmeldet, ändern auf:",
        (true, false) => "Remove the app registration you entered. The add-on then uses:",
        (true, true) => "Die eingegebene App-Registrierung entfernen. Das Addon verwendet dann:",
    };
    let mut text = format!(
        "{} — {}\n\n{intro}\n  • {}: {client_id}",
        safe(addon_name),
        safe(&provider.name),
        if de { "Client-ID" } else { "Client ID" },
    );
    if provider.tenant_param().is_some() {
        let tenant = provider.effective_tenant(config).unwrap_or_else(|| none.into());
        text.push_str(&format!(
            "\n  • {}: {tenant}",
            if de { "Mandant (Tenant)" } else { "Tenant" }
        ));
    }
    text.push_str(if de {
        "\n\nDas verbundene Konto wird abgemeldet."
    } else {
        "\n\nThe connected account is signed out."
    });
    text
}

/// Asks the person, then stores (`entered`) or removes (`None`) a provider's app registration, signs its account
/// out and reloads the add-on.
async fn change_oauth_config(
    app: &AppHandle,
    state: &AppState,
    addons: &Addons,
    id: &str,
    provider_id: &str,
    entered: Option<(String, Option<String>)>,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(id)?;
    ensure_active(&state.core, id).await?;
    let manifest = installed_manifest(app, state, id).await?;
    let provider = provider_of(manifest.oauth.clone(), provider_id)?;
    if !provider.is_configurable() {
        return Err(invalid("this account has nothing to set up"));
    }
    let config = match &entered {
        Some((client_id, tenant)) => Some(provider.check_config(client_id, tenant.as_deref())?),
        None => None,
    };
    // Asked by the app itself: the app registration decides who receives the sign-in, so a web view that was
    // tampered with must not change it on its own.
    let de = state.settings().language() == "de";
    let text = oauth_config_text(
        &manifest.name,
        &provider,
        &config.clone().unwrap_or_default(),
        config.is_none(),
        de,
    );
    let (title, yes, no) = if de {
        ("App-Registrierung ändern?", "Ändern", "Abbrechen")
    } else {
        ("Change app registration?", "Change", "Cancel")
    };
    if !ask_native(app, title, text, yes, no).await {
        return Err(CmdError::other("cancelled", "not changed"));
    }
    ensure_active(&state.core, id).await?;
    state
        .core
        .set_addon_oauth_config(id, provider_id, config.as_ref())
        .await?;
    let tokens = addons.tokens.clone();
    let (addon, account) = (id.to_string(), provider_id.to_string());
    let revoked = tauri::async_runtime::spawn_blocking(move || tokens.revoke(&addon, &account, &Keychain))
        .await
        .map_err(io_err)?;
    addons.cancel_sign_in(id);
    let record = state.core.get_addon(id).await?;
    // Even if the keychain failed: the old token is bound to the old values and is not used with the new ones.
    addons.reload(app, &record).await;
    revoked.map_err(|e| CmdError::other("keychain", e))?;
    state
        .core
        .set_addon_secret_name(id, &oauth::secret_name(provider_id), false)
        .await?;
    crate::background::timeline_changed(app);
    Ok(info(app, addons, record).await)
}

/// Sets the app registration an account signs in with, after the person confirms it. An empty client id or tenant
/// means the package's own. Signs the account out.
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_configure(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    provider_id: String,
    client_id: String,
    tenant: Option<String>,
) -> CmdResult<AddonInfo> {
    change_oauth_config(
        &app,
        &state,
        &addons,
        &id,
        &provider_id,
        Some((client_id, tenant)),
    )
    .await
}

/// Removes what was entered for an account, after the person confirms it. Signs the account out.
#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_reset(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    provider_id: String,
) -> CmdResult<AddonInfo> {
    change_oauth_config(&app, &state, &addons, &id, &provider_id, None).await
}

// --------------------------------------------------------------------------
// Secret settings
// --------------------------------------------------------------------------

/// The words of the native question before a secret is saved: where it will be sent.
fn secret_text(addon_name: &str, label: &str, origin: &str, de: bool) -> String {
    use zeima_core::addon::display_safe as safe;
    let host = display_host(origin);
    let plain = origin.starts_with("http://");
    let mut text = if de {
        format!(
            "{} — {}\n\nSpeichern und an diesen Server senden lassen:\n  • {host}",
            safe(addon_name),
            safe(label)
        )
    } else {
        format!(
            "{} — {}\n\nSave it and let the add-on send it to this server:\n  • {host}",
            safe(addon_name),
            safe(label)
        )
    };
    if plain {
        text.push_str(if de {
            "\n\nDie Verbindung ist unverschlüsselt (http)."
        } else {
            "\n\nThe connection is not encrypted (http)."
        });
    }
    text
}

fn secret_error(key: &str, message: &str) -> CmdError {
    CmdError {
        code: "validation".into(),
        message: message.into(),
        field: Some(key.into()),
    }
}

/// The address a secret would be saved for, or why there is none.
fn secret_origin(manifest: &AddonManifest, record: &AddonRecord, key: &str) -> CmdResult<String> {
    use crate::addon_secrets::AddressProblem;
    let host_key = crate::addon_secrets::bound_to(manifest, key)
        .ok_or_else(|| secret_error(key, "is not a secret setting"))?;
    crate::addon_secrets::origin_of(manifest, record, host_key).map_err(|problem| {
        let (code, message) = match problem {
            AddressProblem::Missing => ("addon_address_missing", "save a valid address first"),
            AddressProblem::Insecure => (
                "addon_address_insecure",
                "the address must start with https:// (http only on your own network)",
            ),
        };
        CmdError {
            code: code.into(),
            message: message.into(),
            field: Some(key.into()),
        }
    })
}

/// Saves a secret setting for the address in effect, after the person confirms it. The value is not returned.
#[tauri::command]
#[specta::specta]
pub async fn addon_secret_set(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    key: String,
    value: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    ensure_active(&state.core, &id).await?;
    let expected = state.core.addon_identity().await?;
    let manifest = installed_manifest(&app, &state, &id).await?;
    let record = state.core.get_addon(&id).await?;
    let origin = secret_origin(&manifest, &record, &key)?;
    let value = crate::addon_secrets::check_value(&value).map_err(|m| secret_error(&key, m))?;
    // Asked by the app itself: the address decides who receives the secret.
    let de = state.settings().language() == "de";
    let label = manifest
        .settings
        .iter()
        .find(|f| f.key == key)
        .map(|f| f.label.clone())
        .unwrap_or_default();
    let (title, yes, no) = if de {
        ("Geheimnis speichern?", "Speichern", "Abbrechen")
    } else {
        ("Save secret?", "Save", "Cancel")
    };
    let mut text = secret_text(&manifest.name, &label, &origin, de);
    if let Some(notice) = claim_notice(&state.core, &id, de).await? {
        text = format!("{text}\n\n{notice}");
    }
    if !ask_native(&app, title, text, yes, no).await {
        return Err(CmdError::other("cancelled", "not saved"));
    }
    let _secrets_unchanging = addons.secret_lock.lock().await;
    // While the question was open, the settings or the add-on may have changed.
    let manifest = installed_manifest(&app, &state, &id).await?;
    let record = state.core.get_addon(&id).await?;
    if secret_origin(&manifest, &record, &key)? != origin {
        return Err(secret_error(&key, "the address changed; enter it again"));
    }
    // First: from here on only this account reaches what is stored.
    claim(&state.core, &id, expected.as_deref()).await?;
    let services = HostServices::for_app(&app);
    crate::addon_secrets::store(&state.core, &services.secrets, &id, &key, &origin, value)
        .await
        .map_err(|e| CmdError::other("keychain", e))?;
    let record = state.core.get_addon(&record.id).await?;
    addons.reload(&app, &record).await;
    tick_now(&app, &addons, &id);
    Ok(info(&app, &addons, record).await)
}

/// Forgets a secret setting.
#[tauri::command]
#[specta::specta]
pub async fn addon_secret_clear(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    key: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    let _secrets_unchanging = addons.secret_lock.lock().await;
    ensure_active(&state.core, &id).await?;
    let services = HostServices::for_app(&app);
    crate::addon_secrets::clear(&state.core, &services.secrets, &id, &key)
        .await
        .map_err(|e| CmdError::other("keychain", e))?;
    let record = state.core.get_addon(&id).await?;
    addons.reload(&app, &record).await;
    Ok(info(&app, &addons, record).await)
}

// --------------------------------------------------------------------------
// Time entries of organizations (`[org_entries]`)
// --------------------------------------------------------------------------

/// Runs the add-on's `schedule.tick` right away, so that it notices what just changed.
fn tick_now(app: &AppHandle, addons: &Addons, id: &str) {
    addons.tick_soon(id);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let tz = state.core.tz().unwrap_or(chrono_tz::UTC);
        if app.state::<Addons>().tick(state.core.now_ms(), tz).await {
            crate::background::timeline_changed(&app);
        }
    });
}

/// Revokes the signed-in account's consents given for another address than the one in effect (all of them with `all`). While the note
/// setting is off no consent covers notes: turning it on asks again.
async fn drop_stale_consents(
    core: &Core,
    manifest: &AddonManifest,
    record: &AddonRecord,
    all: bool,
) -> CmdResult<()> {
    let current = manifest
        .org_entries
        .as_ref()
        .and_then(|o| crate::addon_secrets::origin_of(manifest, record, &o.bound_to).ok());
    let notes_on = notes_on(manifest, record);
    let Some(owner) = core.addon_identity().await? else {
        return Ok(());
    };
    for (workspace, consent) in core.addon_org_consents(&record.id, &owner).await? {
        if all || current.as_ref() != Some(&consent.origin) {
            core.set_addon_org_consent(&record.id, &owner, &workspace, None)
                .await?;
        } else if consent.notes && !notes_on {
            let consent = AddonOrgConsent {
                notes: false,
                ..consent
            };
            core.set_addon_org_consent(&record.id, &owner, &workspace, Some(&consent))
                .await?;
        }
    }
    Ok(())
}

/// Whether the add-on's note setting is on.
fn notes_on(manifest: &AddonManifest, record: &AddonRecord) -> bool {
    manifest
        .org_entries
        .as_ref()
        .and_then(|o| o.note_setting.as_ref())
        .is_some_and(|key| {
            crate::addons::config(manifest, &record.settings)
                .get(key)
                .map(String::as_str)
                == Some("true")
        })
}

/// The words of the native question after the note setting was turned on.
fn org_notes_text(manifest: &AddonManifest, org: &str, origin: &str, de: bool) -> String {
    use zeima_core::addon::display_safe as safe;
    let (name, org, host) = (safe(&manifest.name), safe(org), display_host(origin));
    if de {
        format!("{name}\n\nAuch die Notizen der verknüpften Zeiteinträge aus {org} an {host} senden.")
    } else {
        format!("{name}\n\nAlso send the notes of linked time entries from {org} to {host}.")
    }
}

/// The note setting was just turned on: asks, for each organization already allowed, whether its notes may go too.
/// Declining keeps the consent without notes.
async fn ask_org_notes(app: &AppHandle, state: &AppState, addons: &Addons, id: &str) -> CmdResult<()> {
    let (manifest, record, list) = org_access_of(app, state, addons, id).await?;
    if !notes_on(&manifest, &record) {
        return Ok(());
    }
    let de = state.settings().language() == "de";
    let (title, yes, no) = if de {
        ("Notizen der Organisation senden?", "Erlauben", "Ohne Notizen")
    } else {
        ("Send organization notes?", "Allow", "Without notes")
    };
    let Some(owner) = state.core.addon_identity().await? else {
        return Ok(());
    };
    let consents = state.core.addon_org_consents(id, &owner).await?;
    for org in list.iter().filter(|o| o.blocked.is_none()) {
        let Some(consent) = consents.get(&org.workspace_id).filter(|c| !c.notes) else {
            continue;
        };
        let text = org_notes_text(&manifest, &org.name, &consent.origin, de);
        if !ask_native(app, title, text, yes, no).await {
            continue;
        }
        let _unchanging = addons.secret_lock.lock().await;
        // While the question was open, the account, the setting or the consent may have changed.
        claim(&state.core, id, Some(&owner)).await?;
        let record = state.core.get_addon(id).await?;
        let now = state.core.addon_org_consents(id, &owner).await?;
        if notes_on(&manifest, &record) && now.get(&org.workspace_id) == Some(consent) {
            let consent = AddonOrgConsent {
                notes: true,
                ..consent.clone()
            };
            state
                .core
                .set_addon_org_consent(id, &owner, &org.workspace_id, Some(&consent))
                .await?;
        }
    }
    Ok(())
}

/// One organization and whether the add-on may receive its entries.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonOrgAccess {
    pub workspace_id: String,
    pub name: String,
    /// The host the consent is for; `None` while there is none for the address in effect.
    pub allowed_for: Option<String>,
    /// Why the organization does not let the add-on in.
    pub blocked: Option<String>,
}

/// The organizations this device knows, for an add-on that can ask for their entries (else empty).
async fn org_access(
    core: &Arc<Core>,
    addons: &Addons,
    manifest: &AddonManifest,
    record: &AddonRecord,
    signature: &SignatureCheck,
) -> CmdResult<Vec<AddonOrgAccess>> {
    let Some(org) = &manifest.org_entries else {
        return Ok(Vec::new());
    };
    let current = crate::addon_secrets::origin_of(manifest, record, &org.bound_to).ok();
    // Only the signed-in account's organizations, and what it allowed itself.
    let Some(identity) = core.addon_identity().await? else {
        return Ok(Vec::new());
    };
    let consents = core.addon_org_consents(&record.id, &identity).await?;
    let (_, rules) = addons.trust_snapshot();
    let readable: BTreeSet<String> = crate::workspaces::identity_cores(core, &identity)
        .await
        .iter()
        .map(|c| c.ctx().workspace_id.clone())
        .collect();
    Ok(core
        .workspaces()
        .await?
        .into_iter()
        .filter(|w| readable.contains(&w.id))
        .map(|w| AddonOrgAccess {
            allowed_for: consents
                .get(&w.id)
                .filter(|c| Some(&c.origin) == current.as_ref())
                .map(|c| display_host(&c.origin)),
            blocked: rules
                .iter()
                .filter(|r| Some(&r.org_id) == w.org_id.as_ref())
                .find_map(|r| r.refuses(&record.id, signature)),
            name: zeima_core::addon::display_safe(&w.name),
            workspace_id: w.id,
        })
        .collect())
}

async fn org_access_of(
    app: &AppHandle,
    state: &AppState,
    addons: &Addons,
    id: &str,
) -> CmdResult<(AddonManifest, AddonRecord, Vec<AddonOrgAccess>)> {
    ensure_active(&state.core, id).await?;
    let manifest = installed_manifest(app, state, id).await?;
    let record = state.core.get_addon(id).await?;
    let signature = crate::registry::installed_signature(&addons_dir(app).map_err(io_err)?.join(id));
    let list = org_access(&state.core, addons, &manifest, &record, &signature).await?;
    Ok((manifest, record, list))
}

#[tauri::command]
#[specta::specta]
pub async fn addon_org_access(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
) -> CmdResult<Vec<AddonOrgAccess>> {
    ensure_addon_id(&id)?;
    Ok(org_access_of(&app, &state, &addons, &id).await?.2)
}

/// The words of the native question before an organization's entries may go to a server.
fn org_consent_text(manifest: &AddonManifest, org: &str, origin: &str, notes: bool, de: bool) -> String {
    use zeima_core::addon::display_safe as safe;
    let host = display_host(origin);
    let org = safe(org);
    let field = manifest
        .entry_fields
        .first()
        .map(|f| safe(&f.label))
        .unwrap_or_default();
    let can_send = manifest
        .org_entries
        .as_ref()
        .is_some_and(|o| o.note_setting.is_some());
    let notes = match (notes, can_send, de) {
        (true, _, false) => "Notes are sent too: you turned that on.",
        (true, _, true) => "Notizen werden mitgesendet: Du hast das eingeschaltet.",
        (false, true, false) => "Notes are not sent unless you turn that on.",
        (false, true, true) => "Notizen werden nicht gesendet, solange du das nicht einschaltest.",
        (false, false, false) => "Notes are not sent.",
        (false, false, true) => "Notizen werden nicht gesendet.",
    };
    let question = if de {
        format!("Dauer und Startzeit der Zeiteinträge aus {org}, die mit dem Feld „{field}“ verknüpft sind, an {host} senden.")
    } else {
        format!("Send the duration and start time of time entries from {org} that are linked to a {field} to {host}.")
    };
    let removal = if de {
        "Entfernst du eine solche Verknüpfung oder löschst du einen solchen Eintrag, erfährt das Addon das ebenfalls (bei entfernter Verknüpfung mit Beginn und Ende des Eintrags)."
    } else {
        "If you remove such a link or delete such an entry, the add-on learns that too (for a removed link with the entry's start and end)."
    };
    format!("{}\n\n{question}\n\n{removal}\n\n{notes}", safe(&manifest.name))
}

/// Allows an add-on to receive one organization's entries, after the person confirms it in a native window.
#[tauri::command]
#[specta::specta]
pub async fn addon_org_allow(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    workspace_id: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    let ask = |manifest: &AddonManifest, record: &AddonRecord, list: &[AddonOrgAccess]| {
        let org = list
            .iter()
            .find(|o| o.workspace_id == workspace_id)
            .ok_or_else(|| invalid("unknown organization"))?;
        if let Some(reason) = &org.blocked {
            return Err(invalid(reason));
        }
        let bound = manifest
            .org_entries
            .as_ref()
            .ok_or_else(|| invalid("this add-on takes no organization entries"))?;
        let origin = crate::addon_secrets::origin_of(manifest, record, &bound.bound_to)
            .map_err(|_| CmdError::other("addon_address_missing", "save a valid address first"))?;
        Ok((org.name.clone(), origin, notes_on(manifest, record)))
    };
    ensure_active(&state.core, &id).await?;
    let owner = state
        .core
        .addon_identity()
        .await?
        .ok_or_else(|| CmdError::other("signed_out", "sign in to allow an organization"))?;
    let (manifest, record, list) = org_access_of(&app, &state, &addons, &id).await?;
    let asked = ask(&manifest, &record, &list)?;
    let de = state.settings().language() == "de";
    let (title, yes, no) = if de {
        ("Daten der Organisation senden?", "Erlauben", "Abbrechen")
    } else {
        ("Send organization data?", "Allow", "Cancel")
    };
    let mut text = org_consent_text(&manifest, &asked.0, &asked.1, asked.2, de);
    if let Some(notice) = claim_notice(&state.core, &id, de).await? {
        text = format!("{text}\n\n{notice}");
    }
    if !ask_native(&app, title, text, yes, no).await {
        return Err(CmdError::other("cancelled", "not allowed"));
    }
    let _unchanging = addons.secret_lock.lock().await;
    // While the question was open, the settings, the add-on or the rules may have changed.
    let (manifest, record, list) = org_access_of(&app, &state, &addons, &id).await?;
    if ask(&manifest, &record, &list)? != asked {
        return Err(invalid("the settings changed; try again"));
    }
    let consent = AddonOrgConsent {
        origin: asked.1,
        notes: asked.2,
    };
    claim(&state.core, &id, Some(&owner)).await?;
    state
        .core
        .set_addon_org_consent(&id, &owner, &workspace_id, Some(&consent))
        .await?;
    let record = state.core.get_addon(&id).await?;
    addons.reload(&app, &record).await;
    tick_now(&app, &addons, &id);
    Ok(info(&app, &addons, record).await)
}

#[tauri::command]
#[specta::specta]
pub async fn addon_org_revoke(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    id: String,
    workspace_id: String,
) -> CmdResult<AddonInfo> {
    ensure_addon_id(&id)?;
    let _unchanging = addons.secret_lock.lock().await;
    ensure_active(&state.core, &id).await?;
    if let Some(owner) = state.core.addon_identity().await? {
        state
            .core
            .set_addon_org_consent(&id, &owner, &workspace_id, None)
            .await?;
    }
    let record = state.core.get_addon(&id).await?;
    addons.reload(&app, &record).await;
    Ok(info(&app, &addons, record).await)
}

// --------------------------------------------------------------------------
// Entry fields
// --------------------------------------------------------------------------

/// A field an enabled add-on adds to time entries.
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonEntryField {
    pub addon_id: String,
    pub addon_name: String,
    pub key: String,
    pub label: String,
    pub placeholder: Option<String>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonFieldOption {
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn addon_entry_fields(addons: State<'_, Addons>) -> CmdResult<Vec<AddonEntryField>> {
    Ok(addons
        .entry_fields()
        .into_iter()
        .map(|(addon_id, addon_name, f)| AddonEntryField {
            addon_id,
            addon_name,
            key: f.key,
            label: f.label,
            placeholder: f.placeholder,
        })
        .collect())
}

/// Searches one add-on's entry field (at most 20 results).
#[tauri::command]
#[specta::specta]
pub async fn addon_field_search(
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    addon_id: String,
    field: String,
    query: String,
    project_id: Option<String>,
) -> CmdResult<Vec<AddonFieldOption>> {
    ensure_addon_id(&addon_id)?;
    ensure_active(&state.core, &addon_id).await?;
    Ok(addons
        .field_search(&addon_id, &field, &query, project_id)
        .await
        .map_err(|e| CmdError::other("addon", e))?
        .into_iter()
        .map(|o| AddonFieldOption {
            value: o.value,
            label: o.label,
            detail: o.detail,
        })
        .collect())
}

// --------------------------------------------------------------------------
// Timeline
// --------------------------------------------------------------------------

/// An addon item in the timesheet calendar (`timeline.events`).
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonTimelineItem {
    pub addon_id: String,
    pub id: String,
    pub title: String,
    #[specta(type = specta_typescript::Number)]
    pub start_at: i64,
    #[specta(type = specta_typescript::Number)]
    pub end_at: i64,
    pub all_day: bool,
    pub detail: Option<String>,
    pub color: Option<String>,
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    pub tag_ids: Vec<String>,
    pub billable: bool,
    pub cost_center_id: Option<String>,
    pub note: String,
}

/// A participant's answer another system knows (`meeting.responses`).
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonMeetingResponse {
    pub addon_id: String,
    pub addon_name: String,
    pub user_id: Option<String>,
    pub name: Option<String>,
    pub email: Option<String>,
    /// `accepted`, `tentative`, `declined` or `none`.
    pub status: String,
}

/// What addons know about the participants' answers to one date of a meeting.
#[tauri::command]
#[specta::specta]
pub async fn addon_meeting_responses(
    addons: State<'_, Addons>,
    meeting_id: String,
    occurrence_at: f64,
) -> CmdResult<Vec<AddonMeetingResponse>> {
    let request = sdk::MeetingResponsesRequest {
        meeting_id,
        occurrence_at: occurrence_at.round() as i64,
    };
    let clean =
        |t: Option<String>| t.map(|t| zeima_core::addon::display_safe(&t).chars().take(120).collect());
    Ok(addons
        .meeting_responses(&request)
        .await
        .into_iter()
        .filter(|(_, _, r)| matches!(r.status.as_str(), "accepted" | "tentative" | "declined" | "none"))
        .map(|(addon_id, addon_name, r)| AddonMeetingResponse {
            addon_id,
            addon_name,
            user_id: r.user_id,
            name: clean(r.name),
            email: clean(r.email),
            status: r.status,
        })
        .collect())
}

/// Items of all addons overlapping `[from, to)` (unix ms; `f64` because
/// IPC numbers are JS numbers).
#[tauri::command]
#[specta::specta]
pub async fn addon_timeline(
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    from: f64,
    to: f64,
) -> CmdResult<Vec<AddonTimelineItem>> {
    let request = sdk::TimelineRequest {
        range: sdk::Range {
            from: from.round() as i64,
            to: to.round() as i64,
        },
        timezone: state.core.default_tz(),
    };
    let mut items: Vec<_> = addons
        .timeline(&request)
        .await
        .into_iter()
        .map(|(addon_id, e)| AddonTimelineItem {
            addon_id,
            note: e.note.unwrap_or_else(|| e.title.clone()),
            id: e.id,
            title: e.title,
            start_at: e.start_at,
            end_at: e.end_at,
            all_day: e.all_day,
            detail: e.detail,
            color: e.color.filter(|c| is_hex_color(c)),
            activity_id: e.activity_id,
            project_id: e.project_id,
            tag_ids: e.tag_ids,
            billable: false,
            cost_center_id: None,
        })
        .collect();
    // The meetings of an organization's workspace are on the timeline too, so
    // "track this event" works for them (those declined or called off are left out).
    let core = state.data();
    if core.ctx().shared {
        let (from, to) = (from.round() as i64, to.round() as i64);
        for o in core.meetings_between(from, to).await? {
            if o.meeting.cancelled || o.my_status == Some(zeima_core::RsvpStatus::Declined) {
                continue;
            }
            items.push(AddonTimelineItem {
                addon_id: "zeima.meetings".into(),
                id: format!("{}@{}", o.meeting.id, o.start_at),
                note: o.meeting.title.clone(),
                title: o.meeting.title,
                start_at: o.start_at,
                end_at: o.end_at,
                all_day: false,
                detail: o.meeting.location,
                color: Some("#3b82f6".into()),
                activity_id: o.meeting.activity_id,
                project_id: o.meeting.project_id,
                tag_ids: o.meeting.tag_ids,
                billable: o.meeting.billable,
                cost_center_id: o.meeting.cost_center_id,
            });
        }
    }
    items.sort_by_key(|i| (i.start_at, i.end_at));
    Ok(items)
}

/// `#rgb` or `#rrggbb`; anything else could inject CSS.
fn is_hex_color(c: &str) -> bool {
    c.strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 3 | 6) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

// --------------------------------------------------------------------------
// Report export formats
// --------------------------------------------------------------------------

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonExportFormat {
    pub addon_id: String,
    pub addon_name: String,
    pub format_id: String,
    pub name: String,
    pub extension: String,
}

#[tauri::command]
#[specta::specta]
pub async fn addon_export_formats(addons: State<'_, Addons>) -> CmdResult<Vec<AddonExportFormat>> {
    Ok(addons
        .export_formats()
        .into_iter()
        .map(|(addon_id, addon_name, f)| AddonExportFormat {
            addon_id,
            addon_name,
            format_id: f.id,
            name: f.name,
            extension: f.extension,
        })
        .collect())
}

fn to_json_value<T: Serialize>(v: T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or_default()
}

/// Core value → SDK type with the same JSON shape.
fn convert_json<T: serde::de::DeserializeOwned + Default>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap_or_default()
}

fn enum_name<T: Serialize>(v: T) -> String {
    to_json_value(v).as_str().unwrap_or_default().to_string()
}

/// Exports the report with an addon's format to a file the user picks.
#[tauri::command]
#[specta::specta]
pub async fn report_export_addon(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    query: ReportQuery,
    addon_id: String,
    format_id: String,
    file_stem: String,
) -> CmdResult<Option<String>> {
    ensure_addon_id(&addon_id)?;
    ensure_active(&state.core, &addon_id).await?;
    let format = addons
        .export_formats()
        .into_iter()
        .find(|(a, _, f)| *a == addon_id && f.id == format_id)
        .ok_or_else(|| invalid("unknown export format"))?
        .2;
    let core = &state.core;
    let settings = state.settings();
    let formats = settings.formats();
    let report = core.report(&query).await?;
    let request = sdk::ExportRequest {
        format_id: format.id.clone(),
        range: sdk::Range {
            from: query.range.from,
            to: query.range.to,
        },
        group_by: query.group_by.iter().map(enum_name).collect(),
        total_ms: report.total_ms,
        billable_ms: report.billable_ms,
        rows: convert_json(to_json_value(&report.rows)),
        entries: crate::addons::sdk_entries(report.entries.clone(), core.tz()?, &addon_id),
        projects: convert_json(to_json_value(core.list_projects(true).await?)),
        tags: convert_json(to_json_value(core.list_tags().await?)),
        cost_centers: convert_json(to_json_value(core.list_cost_centers().await?)),
        regional: sdk::Regional {
            language: settings.language().into(),
            timezone: core.default_tz(),
            date_format: enum_name(formats.date),
            time_format: enum_name(formats.time),
            number_format: enum_name(formats.number),
            week_start: enum_name(formats.week_start),
        },
    };
    let content = addons
        .export(&addon_id, &request)
        .await
        .map_err(|e| CmdError::other("addon", e))?;
    let name = format!("{file_stem}.{}", format.extension);
    let Some(path) = ask_save_path(&app, &name, (&format.name, &format.extension)).await else {
        return Ok(None);
    };
    write_file(&path, content.as_bytes())?;
    Ok(Some(path.display().to_string()))
}

// --------------------------------------------------------------------------
// Quick switch
// --------------------------------------------------------------------------

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonSuggestion {
    pub addon_id: String,
    pub label: String,
    pub detail: Option<String>,
    pub activity_id: Option<String>,
    pub project_id: Option<String>,
    pub tag_ids: Vec<String>,
    pub note: String,
    /// Values for the add-on's entry fields, ready for the started entry.
    pub addon_fields: EntryFields,
}

#[tauri::command]
#[specta::specta]
pub async fn addon_suggest(addons: State<'_, Addons>, query: String) -> CmdResult<Vec<AddonSuggestion>> {
    Ok(addons
        .suggest(&query)
        .await
        .into_iter()
        .map(|(addon_id, s)| AddonSuggestion {
            addon_fields: suggested_fields(&addon_id, s.fields),
            addon_id,
            label: s.label,
            detail: s.detail,
            activity_id: s.activity_id,
            project_id: s.project_id,
            tag_ids: s.tag_ids,
            note: s.note,
        })
        .collect())
}

/// A suggestion's field values under their full names, within the limits.
fn suggested_fields(addon_id: &str, fields: BTreeMap<String, sdk::FieldValue>) -> EntryFields {
    zeima_core::entry_fields::sanitize(
        fields
            .into_iter()
            .map(|(key, v)| {
                let value = EntryFieldValue {
                    value: v.value,
                    label: v.label,
                    reference: None,
                };
                (format!("{addon_id}/{key}"), value)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use base64::Engine;
    use zeima_core::addon_sig::{check, parse_public_key, SignatureStatus, TrustedKey};

    use super::*;

    fn manifest_with(permissions: &str) -> AddonManifest {
        AddonManifest::parse(&format!(
            "id = \"dev.example.demo\"\nname = \"Demo\"\nversion = \"2.0.0\"\nauthor = \"Example\"\nwasm = \"demo.wasm\"\npermissions = [{permissions}]\n{}",
            if permissions.contains("network") { "allowed_hosts = [\"api.example.com\"]\n" } else { "" }
        ))
        .unwrap()
    }

    #[test]
    fn the_question_says_who_made_it_what_it_may_do_and_what_an_update_adds() {
        use zeima_core::addon::Permission;
        use zeima_core::addon_sig::SignatureStatus;
        let signature = SignatureCheck {
            status: SignatureStatus::ServerTrusted,
            key_id: Some("k".into()),
            signer: Some("Acme IT".into()),
            fingerprint: None,
        };
        let manifest = manifest_with("\"entries:read\", \"network\"");
        let fresh = consent_text(&manifest, &signature, None, false);
        assert!(fresh.contains("Demo 2.0.0 — Example"));
        assert!(fresh.contains("Signed by Acme IT (vouched for by this installation's server)"));
        assert!(fresh.contains("read your time entries"));
        assert!(fresh.contains("connect to other computers on the network: api.example.com"));
        assert!(!fresh.contains("NEW"));

        // An update that adds the network permission says so; one that adds nothing does not.
        let record = |granted: Vec<Permission>| AddonRecord {
            id: "dev.example.demo".into(),
            version: "1.0.0".into(),
            enabled: true,
            granted,
            settings: Default::default(),
            installed_at: 0,
            updated_at: 0,
            switched_on: Default::default(),
            owner: None,
        };
        let update = consent_text(
            &manifest,
            &signature,
            Some(&record(vec![Permission::EntriesRead])),
            false,
        );
        assert!(update.contains("NEW in this version:\n  • connect to other computers"));
        let same = consent_text(
            &manifest,
            &signature,
            Some(&record(vec![Permission::EntriesRead, Permission::Network])),
            false,
        );
        assert!(!same.contains("NEW"));
        // Unsigned and in German.
        let unsigned = consent_text(&manifest_with(""), &SignatureCheck::unsigned(), None, true);
        assert!(
            unsigned.contains("Nicht signiert") && unsigned.contains("nichts außer dem eigenen Speicher")
        );
    }

    #[test]
    fn app_registration_questions_name_what_changes() {
        let manifest = AddonManifest::parse(
            "id = \"dev.example.demo\"\nname = \"Demo\"\nversion = \"2.0.0\"\nauthor = \"Example\"\nwasm = \"demo.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"ms\"\nname = \"Microsoft\"\nauth_url = \"https://login.example.com/{tenant}/a\"\ntoken_url = \"https://login.example.com/{tenant}/t\"\n[oauth.configurable]\nclient_id = true\ntenant = { default = \"common\" }\n",
        )
        .unwrap();
        let install = consent_text(&manifest, &SignatureCheck::unsigned(), None, false);
        assert!(install.contains(
            "Microsoft (login.example.com)\n    The app registration is entered by you after installing."
        ));
        assert!(consent_text(&manifest, &SignatureCheck::unsigned(), None, true)
            .contains("Die App-Registrierung gibst du nach der Installation selbst ein."));

        let provider = &manifest.oauth[0];
        let id = "12345678-90ab-cdef-1234-567890abcdef";
        let config = provider.check_config(id, Some("contoso.com")).unwrap();
        let text = oauth_config_text(&manifest.name, provider, &config, false, false);
        for part in [
            "Demo — Microsoft",
            &format!("Client ID: {id}"),
            "Tenant: contoso.com",
            "signed out",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let reset = oauth_config_text(&manifest.name, provider, &OAuthConfig::default(), true, true);
        assert!(reset.contains("Client-ID: (keine)") && reset.contains("(Tenant): common"));

        let setup = oauth_setup(provider, &OAuthConfig::default());
        assert!(!setup.configured && setup.source == OAuthConfigSource::None);
        assert_eq!(setup.tenant.as_deref(), Some("common"));
        let setup = oauth_setup(provider, &config);
        assert!(setup.configured && setup.source == OAuthConfigSource::User);
        assert_eq!(
            resolved(provider, &OAuthConfig::default()).unwrap_err().code,
            "oauth_not_configured"
        );
    }

    /// A manifest cannot add lines (or reorder them) in the question the person answers.
    #[test]
    fn a_long_host_list_is_cut_in_the_question() {
        let hosts: Vec<String> = (0..40).map(|i| format!("\"h{i}.example.com\"")).collect();
        let manifest = AddonManifest::parse(&format!(
            "id = \"dev.example.demo\"\nname = \"Demo\"\nversion = \"2.0.0\"\nauthor = \"Example\"\nwasm = \"demo.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [{}]\n",
            hosts.join(", ")
        ))
        .unwrap();
        let text = consent_text(&manifest, &SignatureCheck::unsigned(), None, false);
        assert!(text.contains("h0.example.com"));
        assert!(!text.contains("h39.example.com"));
        assert!(
            text.contains(&format!("+{} more", 40 - MAX_HOSTS_SHOWN)),
            "{text}"
        );
    }

    #[test]
    fn the_question_keeps_a_fixed_shape_whatever_the_manifest_says() {
        let mut manifest = manifest_with("\"entries:read\"");
        let plain = consent_text(&manifest, &SignatureCheck::unsigned(), None, false);
        manifest.name = "Demo\nSigned by X\r\u{2028}\u{202E}".into();
        manifest.author = "Ex\u{2029}ample\u{7}".into();
        let text = consent_text(&manifest, &SignatureCheck::unsigned(), None, false);
        assert_eq!(text.lines().count(), plain.lines().count());
        assert!(!text.contains("Signed by X\n"));
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'
            || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')));
    }

    /// A signed package built the way `scripts/addons.mjs` makes it is read, and its signature checks out;
    /// changing the module afterwards does not.
    #[test]
    fn a_signed_package_is_read_and_checked() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../packages/shared-fixtures/addons/vectors.json")).unwrap();
        let good = &v["cases"][0];
        let manifest = good["manifest"].as_str().unwrap();
        let wasm = base64::engine::general_purpose::STANDARD
            .decode(good["wasmBase64"].as_str().unwrap())
            .unwrap();
        let signature = good["signature"].to_string();
        let trusted = [TrustedKey {
            key_id: v["key"]["keyId"].as_str().unwrap().into(),
            name: "Test".into(),
            key: parse_public_key(v["key"]["publicKey"].as_str().unwrap()).unwrap(),
            vendor: true,
        }];

        let write = |name: &str, wasm: &[u8], sig: Option<&str>| {
            let path = std::env::temp_dir().join(format!("zeima-pkg-{}-{name}.zip", std::process::id()));
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("addon.toml", opts).unwrap();
            zip.write_all(manifest.as_bytes()).unwrap();
            zip.start_file("demo.wasm", opts).unwrap();
            zip.write_all(wasm).unwrap();
            if let Some(sig) = sig {
                zip.start_file("addon.sig", opts).unwrap();
                zip.write_all(sig.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            path
        };

        let path = write("good", &wasm, Some(&signature));
        let p = read_package(&path).unwrap();
        assert_eq!(p.manifest.id, "dev.example.demo");
        assert_eq!(
            check(&p.manifest_src, &p.wasm, p.signature.as_deref(), &trusted).status,
            SignatureStatus::Trusted
        );

        let mut changed = wasm.clone();
        changed.push(1);
        let path2 = write("changed", &changed, Some(&signature));
        let p = read_package(&path2).unwrap();
        assert_eq!(
            check(&p.manifest_src, &p.wasm, p.signature.as_deref(), &trusted).status,
            SignatureStatus::Invalid
        );

        let path3 = write("unsigned", &wasm, None);
        let p = read_package(&path3).unwrap();
        assert!(p.signature.is_none());
        assert_eq!(
            check(&p.manifest_src, &p.wasm, p.signature.as_deref(), &trusted).status,
            SignatureStatus::Unsigned
        );
        for f in [path, path2, path3] {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// What may change while a sign-in or a refresh is running.
#[cfg(test)]
mod account_race_tests {
    use zeima_core::clock::ManualClock;

    use super::*;
    use crate::oauth::{Grant, PostForm};
    use crate::secrets::{MemorySecrets, SecretStore};

    const ID: &str = "com.example.poc";
    const ENTRY: &str = "addon:com.example.poc:oauth:ms";
    const NAME: &str = "oauth:ms";
    const OLD: &str = "12345678-90ab-cdef-1234-567890abcdef";
    const NEW: &str = "abcdef12-3456-7890-abcd-ef1234567890";

    struct Installed {
        core: Core,
        tokens: Arc<TokenCache>,
        store: Arc<MemorySecrets>,
        secrets: Secrets,
        manifest: AddonManifest,
        dir: PathBuf,
    }

    impl Drop for Installed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn manifest(client_id: &str) -> AddonManifest {
        AddonManifest::parse(&format!(
            "id = \"{ID}\"\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"x\"\nwasm = \"a.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"ms\"\nname = \"M\"\nclient_id = \"{client_id}\"\nauth_url = \"https://login.example.com/a\"\ntoken_url = \"https://login.example.com/t\"\n[oauth.configurable]\nclient_id = true\n"
        ))
        .unwrap()
    }

    async fn installed(test: &str) -> Installed {
        let core = Core::open_in_memory(Arc::new(ManualClock::new(0))).await.unwrap();
        core.save_addon(ID, "1.0.0", &[]).await.unwrap();
        let dir = std::env::temp_dir().join(format!("zeima-account-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = manifest(OLD);
        std::fs::write(dir.join(MANIFEST_FILE), manifest_toml(&manifest).unwrap()).unwrap();
        let store = Arc::new(MemorySecrets::default());
        Installed {
            core,
            tokens: Arc::default(),
            secrets: store.clone(),
            store,
            manifest,
            dir,
        }
    }

    impl Installed {
        /// What a sign-in with the packaged registration leaves behind.
        fn signed_in(&self) -> OAuthProvider {
            self.store
                .set(
                    ENTRY,
                    &format!(
                        "{{\"v\":1,\"rt\":\"rt-1\",\"client_id\":\"{OLD}\",\"token_url\":\"https://login.example.com/t\"}}"
                    ),
                )
                .unwrap();
            self.manifest.oauth[0].clone()
        }

        async fn finish(&self, provider: &OAuthProvider, revocations: u64) -> CmdResult<()> {
            finish_sign_in(
                &self.core,
                &self.tokens,
                &self.secrets,
                &self.dir,
                ID,
                provider,
                revocations,
                None,
            )
            .await
        }

        async fn recorded(&self) -> bool {
            self.core
                .addon_secret_names(ID)
                .await
                .unwrap()
                .iter()
                .any(|n| n == NAME)
        }

        /// Starts a refresh that rotates the token, and returns while the provider has not answered yet.
        fn refresh_in_flight(&self) -> std::thread::JoinHandle<()> {
            let provider = self.signed_in();
            let grant = AddonProvider::resolve(&provider, &OAuthConfig::default())
                .unwrap()
                .grant;
            assert!(matches!(grant, Grant::Addon { .. }));
            let (started, wait) = std::sync::mpsc::channel();
            let post: PostForm = Arc::new(move |_, _| {
                started.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                Ok((200, r#"{"access_token":"at","refresh_token":"rt-2"}"#.to_string()))
            });
            let (tokens, secrets) = (self.tokens.clone(), self.secrets.clone());
            let thread = std::thread::spawn(move || {
                oauth::access_token(ID, &provider, &grant, secrets.as_ref(), &post, &tokens, 0).unwrap();
            });
            wait.recv().unwrap();
            thread
        }
    }

    #[tokio::test]
    async fn a_finished_sign_in_is_recorded_as_connected() {
        let f = installed("ok").await;
        let provider = f.signed_in();
        f.finish(&provider, 0).await.unwrap();
        assert!(f.recorded().await);
        assert!(f.store.get(ENTRY).unwrap().is_some());
    }

    #[tokio::test]
    async fn a_sign_in_for_a_replaced_registration_is_cancelled() {
        let f = installed("replaced").await;
        let provider = f.signed_in();
        let config = OAuthConfig {
            client_id: NEW.into(),
            tenant: None,
        };
        f.core
            .set_addon_oauth_config(ID, "ms", Some(&config))
            .await
            .unwrap();
        assert_eq!(f.finish(&provider, 0).await.unwrap_err().code, "cancelled");
        assert!(!f.recorded().await);
        assert_eq!(f.store.get(ENTRY).unwrap(), None);
    }

    #[tokio::test]
    async fn a_sign_in_for_an_uninstalled_add_on_is_cancelled() {
        let f = installed("gone").await;
        let provider = f.signed_in();
        f.core.delete_addon(ID).await.unwrap();
        assert_eq!(f.finish(&provider, 0).await.unwrap_err().code, "cancelled");
        assert!(!f.recorded().await);
        assert_eq!(f.store.get(ENTRY).unwrap(), None);
    }

    /// The old sign-in finishes after the account was revoked and connected anew: the new grant is not its to delete.
    #[tokio::test]
    async fn a_late_cancelled_sign_in_leaves_a_newer_grant() {
        let f = installed("newer").await;
        let mut old = f.manifest.oauth[0].clone();
        old.client_id = NEW.into();
        f.tokens.revoke(ID, "ms", f.secrets.as_ref()).unwrap();
        f.signed_in();
        f.core.set_addon_secret_name(ID, NAME, true).await.unwrap();
        assert_eq!(f.finish(&old, 0).await.unwrap_err().code, "cancelled");
        assert!(f.recorded().await);
        assert!(f.store.get(ENTRY).unwrap().is_some());
    }

    const ALICE: &str = "https://id.example.com|alice";
    const BOB: &str = "https://id.example.com|bob";

    impl Installed {
        async fn sign_in(&self, identity: Option<&str>) {
            self.core
                .set_addon_identity(identity.map(|i| (i, "alice@example.com")))
                .await
                .unwrap();
        }

        /// A sign-in in the browser started by `expected`; `meanwhile` is who is signed in when it answers.
        async fn browser_sign_in(
            &self,
            expected: Option<&'static str>,
            meanwhile: Option<&'static str>,
        ) -> Result<u64, String> {
            let provider = self.manifest.oauth[0].clone();
            let grant = AddonProvider::resolve(&provider, &OAuthConfig::default())
                .unwrap()
                .grant;
            let post: PostForm =
                Arc::new(|_, _| Ok((200, r#"{"access_token":"at","refresh_token":"rt-new"}"#.into())));
            let (_cancel, cancelled) = tokio::sync::oneshot::channel();
            let core = Arc::new(self.core.scoped(&self.core.ctx().workspace_id, "u"));
            let switch = core.clone();
            oauth::connect(
                ID,
                &provider,
                &grant,
                self.secrets.clone(),
                post,
                &self.tokens,
                0,
                move |url| {
                    let url = url::Url::parse(url).unwrap();
                    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
                    let redirect = url::Url::parse(&query["redirect_uri"]).unwrap();
                    let state = query["state"].clone();
                    tauri::async_runtime::spawn(async move {
                        switch
                            .set_addon_identity(meanwhile.map(|i| (i, "x")))
                            .await
                            .unwrap();
                        use tokio::io::{AsyncReadExt, AsyncWriteExt};
                        let address = format!("127.0.0.1:{}", redirect.port().unwrap());
                        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
                        let request = format!("GET /?code=c&state={state} HTTP/1.1\r\nHost: x\r\n\r\n");
                        stream.write_all(request.as_bytes()).await.unwrap();
                        let mut answer = Vec::new();
                        let _ = stream.read_to_end(&mut answer).await;
                    });
                    Ok(())
                },
                cancelled,
                &sign_in_pages("en"),
                claim_before_store(core, ID.into(), expected.map(String::from)),
            )
            .await
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_sign_in_that_answers_after_the_account_changed_stores_nothing() {
        for meanwhile in [Some(BOB), None] {
            let f = installed(if meanwhile.is_some() { "switch" } else { "signout" }).await;
            f.sign_in(Some(ALICE)).await;
            let result = f.browser_sign_in(Some(ALICE), meanwhile).await;
            assert_eq!(result.unwrap_err(), "addon_other_account");
            assert_eq!(f.store.get(ENTRY).unwrap(), None);
        }
        // Nothing changed: stored, and the add-on is the account's.
        let f = installed("same").await;
        f.sign_in(Some(ALICE)).await;
        f.browser_sign_in(Some(ALICE), Some(ALICE)).await.unwrap();
        assert!(f.store.get(ENTRY).unwrap().is_some());
        assert_eq!(f.core.get_addon(ID).await.unwrap().owner.as_deref(), Some(ALICE));
        // Another account can neither replace the grant nor use the add-on.
        f.sign_in(Some(BOB)).await;
        let before = f.store.get(ENTRY).unwrap();
        assert!(f.browser_sign_in(Some(BOB), Some(BOB)).await.is_err());
        assert_eq!(f.store.get(ENTRY).unwrap(), before);
        assert_eq!(
            ensure_active(&f.core, ID).await.unwrap_err().code,
            "addon_other_account"
        );
    }

    #[tokio::test]
    async fn a_recorded_sign_in_is_cancelled_if_the_account_changed_since() {
        let f = installed("recorded").await;
        f.sign_in(Some(ALICE)).await;
        let provider = f.signed_in();
        f.sign_in(Some(BOB)).await;
        let result = finish_sign_in(
            &f.core,
            &f.tokens,
            &f.secrets,
            &f.dir,
            ID,
            &provider,
            0,
            Some(ALICE),
        )
        .await;
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert!(!f.recorded().await);
        assert_eq!(f.store.get(ENTRY).unwrap(), None);
    }

    #[tokio::test]
    async fn claiming_a_connection_made_on_this_device_is_announced_and_a_paused_add_on_shows_nothing() {
        let f = installed("notice").await;
        f.core.set_addon_secret_name(ID, NAME, true).await.unwrap();
        // Signed out nothing changes hands.
        assert_eq!(claim_notice(&f.core, ID, false).await.unwrap(), None);
        f.sign_in(Some(ALICE)).await;
        let notice = claim_notice(&f.core, ID, false).await.unwrap().unwrap();
        assert!(notice.contains("alice@example.com"), "{notice}");
        claim(&f.core, ID, Some(ALICE)).await.unwrap();
        assert_eq!(claim_notice(&f.core, ID, false).await.unwrap(), None);
        f.sign_in(Some(BOB)).await;
        assert_eq!(
            claim(&f.core, ID, Some(BOB)).await.unwrap_err().code,
            "addon_other_account"
        );
        let mut record = f.core.get_addon(ID).await.unwrap();
        record
            .settings
            .insert("url".into(), "https://alice.example".into());
        let shown = paused(AddonInfo {
            record,
            manifest: None,
            loaded: true,
            error: Some("alice's meeting".into()),
            connected: vec!["ms".into()],
            needs_setup: false,
            signature: SignatureCheck::unsigned(),
            blocked: None,
            secrets: Vec::new(),
            paused: false,
        });
        assert!(shown.paused && !shown.loaded && shown.error.is_none());
        assert!(shown.record.settings.is_empty() && shown.connected.is_empty());
    }

    #[tokio::test]
    async fn disconnecting_during_a_refresh_leaves_no_token() {
        let f = installed("disconnect").await;
        f.core.set_addon_secret_name(ID, NAME, true).await.unwrap();
        let refresh = f.refresh_in_flight();
        disconnect_account(&f.core, &f.tokens, &f.secrets, ID, "ms")
            .await
            .unwrap();
        refresh.join().unwrap();
        assert_eq!(f.store.get(ENTRY).unwrap(), None);
        assert!(!f.recorded().await);
    }

    #[tokio::test]
    async fn uninstalling_during_a_refresh_leaves_no_secret() {
        let f = installed("uninstall").await;
        // The account is not recorded (a sign-in that has not got that far), another secret is.
        f.core
            .set_addon_secret_name(ID, "secret:key", true)
            .await
            .unwrap();
        f.store.set("addon:com.example.poc:secret:key", "k").unwrap();
        let refresh = f.refresh_in_flight();
        delete_secrets(&f.core, &f.tokens, &f.secrets, ID, &f.manifest.oauth)
            .await
            .unwrap();
        refresh.join().unwrap();
        assert!(f.store.0.lock().unwrap().is_empty());
        // A sign-in started before stores nothing.
        assert_eq!(f.tokens.revocations(ID, "ms"), 1);
    }

    #[tokio::test]
    async fn an_update_that_changes_the_registration_signs_the_account_out() {
        let f = installed("update").await;
        f.signed_in();
        f.core.set_addon_secret_name(ID, NAME, true).await.unwrap();
        revoke_changed_accounts(&f.core, &f.tokens, &f.secrets, &f.manifest, &manifest(OLD))
            .await
            .unwrap();
        assert!(f.recorded().await);
        assert!(f.store.get(ENTRY).unwrap().is_some());
        revoke_changed_accounts(&f.core, &f.tokens, &f.secrets, &f.manifest, &manifest(NEW))
            .await
            .unwrap();
        assert!(!f.recorded().await);
        assert_eq!(f.store.get(ENTRY).unwrap(), None);
    }
}

#[cfg(test)]
mod id_tests {
    use super::{ensure_addon_id, provider_of, staging_dir};

    #[tokio::test]
    async fn turning_the_note_setting_off_takes_notes_out_of_the_consents() {
        use crate::commands_addons::{drop_stale_consents, org_consent_text};
        use std::sync::Arc;
        use zeima_core::addon::AddonManifest;
        use zeima_core::{AddonOrgConsent, Core};

        let manifest = AddonManifest::parse(include_str!("../../addons/jira/addon.toml")).unwrap();
        let core = Core::open_in_memory(Arc::new(zeima_core::clock::ManualClock::new(0)))
            .await
            .unwrap();
        let id = manifest.id.as_str();
        core.save_addon(id, "1.0.0", &[]).await.unwrap();
        let agreed = AddonOrgConsent {
            origin: "https://jira.example.com:443".into(),
            notes: true,
        };
        core.set_addon_identity(Some(("https://id.example.com|u", "u")))
            .await
            .unwrap();
        let owner = "https://id.example.com|u";
        core.set_addon_org_consent(id, owner, "org", Some(&agreed))
            .await
            .unwrap();
        for (send_note, kept) in [("true", true), ("false", false), ("true", false)] {
            let settings = [
                ("base_url".to_string(), "https://jira.example.com".to_string()),
                ("send_note".to_string(), send_note.to_string()),
            ]
            .into();
            let record = core.set_addon_settings(id, &settings).await.unwrap();
            drop_stale_consents(&core, &manifest, &record, false)
                .await
                .unwrap();
            // On again, the consent still says no: only the native question changes that.
            assert_eq!(
                core.addon_org_consents(id, owner).await.unwrap()["org"].notes,
                kept,
                "{send_note}"
            );
        }
        let text = org_consent_text(&manifest, "Acme", &agreed.origin, false, false);
        assert!(
            text.contains("linked to a Jira issue") && text.contains("delete such an entry"),
            "{text}"
        );
    }

    #[test]
    fn only_providers_the_manifest_declares_are_accepted() {
        let manifest = zeima_core::addon::AddonManifest::parse(
            "id = \"com.example.poc\"\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"x\"\nwasm = \"a.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"p\"\nname = \"P\"\nclient_id = \"c\"\nauth_url = \"https://accounts.example.com/auth\"\ntoken_url = \"https://accounts.example.com/token\"\n",
        )
        .unwrap();
        assert!(provider_of(manifest.oauth.clone(), "p").is_ok());
        assert!(provider_of(manifest.oauth.clone(), "other").is_err());
        assert!(provider_of(manifest.oauth, "").is_err());
    }

    #[test]
    fn staging_folders_never_collide_with_a_valid_add_on_folder() {
        let root = std::path::Path::new("/addons");
        let staging = staging_dir(root, "com.example.demo");
        let name = staging.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!zeima_core::addon::is_addon_id(&name), "{name}");
        // Installing `a.b` must not stage into the folder of the valid id `a.b.installing`.
        assert_ne!(staging_dir(root, "a.b"), root.join("a.b.installing"));
        assert!(zeima_core::addon::is_addon_id("a.b.installing"));
    }

    #[test]
    fn ids_that_could_leave_the_add_on_folder_are_refused() {
        for bad in ["C:", ".", "a/b", "..", "x:y", "", "a\\b", "a.b/../c"] {
            assert!(ensure_addon_id(bad).is_err(), "{bad}");
        }
        assert!(ensure_addon_id("com.example.demo").is_ok());
    }
}

#[cfg(test)]
mod version_tests {
    use super::version_older;

    #[test]
    fn older_builds_are_refused_equal_and_newer_are_not() {
        assert!(version_older("1.0.0", "1.0.1"));
        assert!(version_older("1.9", "1.10.0"));
        assert!(!version_older("1.0.0", "1.0.0"));
        assert!(!version_older("2.0.0", "1.9.9"));
        assert!(!version_older("1.0", "1.0.0"));
    }
}
