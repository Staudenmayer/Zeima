//! Writes Zeima's entry into an AI client's own configuration file (Claude Desktop, Codex CLI, Gemini CLI).
//!
//! The user sees the result first (`plan`) and confirms (`write`). Only our entry changes: everything else keeps its
//! order, and for TOML its comments. Anything unexpected (comments in JSON, a wrong shape, a symlink out of the home
//! directory) is refused with a code, and the app falls back to copy and paste.
//!
//! Entry name: `zeima`, unless an entry of that name exists that is not ours: ours means it starts Zeima the way we
//! would (same executable, `--mcp-stdio --endpoint <our endpoint>`), whatever token it holds, so a rotated token
//! replaces the entry in place. A foreign `zeima` entry is never touched: the entry is then
//! `zeima-<first 6 characters of the integration id>`, which is replaced on a later write.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{ser::PrettyFormatter, Map, Value};
use toml_edit::{Array, DocumentMut, Item, Table};

pub const TOKEN_ENV: &str = "ZEIMA_MCP_TOKEN";

/// How a client starts Zeima.
#[derive(Debug, Clone, Copy)]
pub struct Launch<'a> {
    pub exe: &'a str,
    pub endpoint: &'a str,
}

impl Launch<'_> {
    fn args(&self) -> [&str; 3] {
        ["--mcp-stdio", "--endpoint", self.endpoint]
    }

    /// An existing entry's command and arguments are exactly what we would write.
    fn is_ours<'a>(&self, command: Option<&str>, args: impl IntoIterator<Item = Option<&'a str>>) -> bool {
        let args: Vec<Option<&str>> = args.into_iter().collect();
        command == Some(self.exe) && args == self.args().map(Some)
    }
}

/// What a write would do.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The file that is written (symlinks resolved).
    pub path: PathBuf,
    pub before: String,
    pub after: String,
    /// Only Zeima's entry as it is now (empty if none) and as it would be: what the preview shows, so that the
    /// rest of the file (other servers' keys) never reaches the webview. A previous token is hidden.
    pub entry_before: String,
    pub entry_after: String,
    /// SHA-256 (hex) of `before`: what a confirmed preview stands for.
    pub before_hash: String,
    pub entry: String,
    exists: bool,
}

/// Hex SHA-256, to tell whether a file is still the one that was previewed.
pub fn content_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A short random suffix for temporary and backup names.
fn random_suffix() -> String {
    let mut b = [0u8; 6];
    getrandom::fill(&mut b).expect("operating system randomness");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What changed on disk since the preview (a stable code the UI translates).
pub const CHANGED: Refusal = "changed";

/// Why a file is not written (a stable code the UI translates).
pub type Refusal = &'static str;

pub const UNSUPPORTED: Refusal = "unsupported_client";
pub const UNREADABLE: Refusal = "unreadable";
pub const UNPARSEABLE: Refusal = "unparseable";
pub const SHAPE: Refusal = "unexpected_shape";
pub const OUTSIDE_HOME: Refusal = "outside_home";

/// The user-scope file of a client, `None` for clients without a file we write.
pub fn config_path(client: &str, home: &Path, appdata: Option<&Path>) -> Option<PathBuf> {
    match client {
        "claude_desktop" => Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Claude/claude_desktop_config.json")
        } else if cfg!(windows) {
            appdata
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.join("AppData/Roaming"))
                .join("Claude/claude_desktop_config.json")
        } else {
            home.join(".config/Claude/claude_desktop_config.json")
        }),
        "codex" => Some(home.join(".codex/config.toml")),
        "gemini_cli" => Some(home.join(".gemini/settings.json")),
        _ => None,
    }
}

/// Resolves symlinks of the file (or of its closest existing parent) and requires the result inside the home directory.
fn resolve(path: &Path, home: &Path) -> Result<PathBuf, Refusal> {
    let home = home.canonicalize().map_err(|_| UNREADABLE)?;
    let mut missing = Vec::new();
    let mut probe = path.to_path_buf();
    let base = loop {
        match probe.canonicalize() {
            Ok(p) => break p,
            Err(_) => {
                let name = probe.file_name().ok_or(UNREADABLE)?.to_owned();
                missing.push(name);
                if !probe.pop() {
                    return Err(UNREADABLE);
                }
            }
        }
    };
    let resolved = missing.iter().rev().fold(base, |acc, n| acc.join(n));
    if resolved.starts_with(&home) {
        Ok(resolved)
    } else {
        Err(OUTSIDE_HOME)
    }
}

pub fn plan(
    client: &str,
    home: &Path,
    appdata: Option<&Path>,
    integration_id: &str,
    token: &str,
    launch: Launch<'_>,
) -> Result<Plan, Refusal> {
    let path = config_path(client, home, appdata).ok_or(UNSUPPORTED)?;
    let path = resolve(&path, home)?;
    let (before, exists) = match fs::read(&path) {
        Ok(bytes) => (String::from_utf8(bytes).map_err(|_| UNPARSEABLE)?, true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (String::new(), false),
        Err(_) => return Err(UNREADABLE),
    };
    let short: String = integration_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect();
    let edited = if client == "codex" {
        edit_toml(&before, &short, token, launch)?
    } else {
        edit_json(&before, &short, token, launch)?
    };
    Ok(Plan {
        path,
        before_hash: content_hash(&before),
        before,
        after: edited.text,
        entry_before: edited.entry_before,
        entry_after: edited.entry_after,
        entry: edited.name,
        exists,
    })
}

/// The entry to write: `zeima`, or the suffixed name when `zeima` is somebody else's.
fn entry_name(short: &str, has: impl Fn(&str) -> bool, ours: impl Fn(&str) -> bool) -> String {
    let own = format!("zeima-{short}");
    if has(&own) {
        return own;
    }
    if has("zeima") && !ours("zeima") {
        return own;
    }
    "zeima".to_string()
}

struct Edited {
    text: String,
    name: String,
    entry_before: String,
    entry_after: String,
}

/// The entry alone in the file's shape, its token replaced by a placeholder.
fn json_snippet(name: &str, entry: Option<&Value>) -> String {
    let Some(entry) = entry else { return String::new() };
    let mut entry = entry.clone();
    if let Some(t) = entry.get_mut("env").and_then(|e| e.get_mut(TOKEN_ENV)) {
        *t = Value::from("***");
    }
    let mut servers = Map::new();
    servers.insert(name.into(), entry);
    let mut root = Map::new();
    root.insert("mcpServers".into(), Value::Object(servers));
    serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
}

fn edit_json(before: &str, short: &str, token: &str, launch: Launch<'_>) -> Result<Edited, Refusal> {
    let mut root: Value = if before.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(before).map_err(|_| UNPARSEABLE)?
    };
    let servers = root
        .as_object_mut()
        .ok_or(SHAPE)?
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or(SHAPE)?;
    let name = entry_name(
        short,
        |n| servers.contains_key(n),
        |n| {
            let e = &servers[n];
            launch.is_ours(
                e["command"].as_str(),
                e["args"].as_array().into_iter().flatten().map(Value::as_str),
            )
        },
    );
    let entry_before = json_snippet(&name, servers.get(&name));
    let mut env = Map::new();
    env.insert(TOKEN_ENV.into(), token.into());
    let mut entry = Map::new();
    entry.insert("command".into(), launch.exe.into());
    entry.insert(
        "args".into(),
        launch
            .args()
            .iter()
            .map(|a| Value::from(*a))
            .collect::<Vec<_>>()
            .into(),
    );
    entry.insert("env".into(), Value::Object(env));
    let entry = Value::Object(entry);
    // The token is the new one: shown as it is (the dialog masks it), unlike a previous one.
    let entry_after = {
        let mut shown = entry.clone();
        if let Some(t) = shown.get_mut("env").and_then(|e| e.get_mut(TOKEN_ENV)) {
            *t = Value::from(token);
        }
        let mut servers = Map::new();
        servers.insert(name.clone(), shown);
        let mut root = Map::new();
        root.insert("mcpServers".into(), Value::Object(servers));
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    };
    servers.insert(name.clone(), entry);

    let indent = detect_indent(before);
    let mut out = Vec::new();
    let fmt = PrettyFormatter::with_indent(indent.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    serde::Serialize::serialize(&root, &mut ser).map_err(|_| SHAPE)?;
    let mut text = String::from_utf8(out).map_err(|_| SHAPE)?;
    if before.is_empty() || before.ends_with('\n') {
        text.push('\n');
    }
    if before.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    Ok(Edited {
        text,
        name,
        entry_before,
        entry_after,
    })
}

/// The indent of the first indented line, two spaces if there is none.
fn detect_indent(text: &str) -> String {
    text.lines()
        .find_map(|l| {
            let ws: String = l.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            (!ws.is_empty() && ws.len() < l.len() && ws.len() <= 8).then_some(ws)
        })
        .unwrap_or_else(|| "  ".into())
}

/// The entry alone as a TOML document (`[mcp_servers.<name>]`), a stored token replaced by a placeholder.
fn toml_snippet(name: &str, entry: Option<&Item>, hide_token: bool) -> String {
    let Some(entry) = entry else { return String::new() };
    let mut entry = entry.clone();
    if hide_token {
        if let Some(t) = entry
            .as_table_like_mut()
            .and_then(|t| t.get_mut("env"))
            .and_then(Item::as_table_like_mut)
            .and_then(|e| e.get_mut(TOKEN_ENV))
        {
            *t = toml_edit::value("***");
        }
    }
    let mut servers = Table::new();
    servers.set_implicit(true);
    servers.insert(name, entry);
    let mut doc = DocumentMut::new();
    doc.insert("mcp_servers", Item::Table(servers));
    if let Some(t) = doc.get_mut("mcp_servers").and_then(Item::as_table_mut) {
        t.set_implicit(true);
    }
    doc.to_string()
}

fn edit_toml(before: &str, short: &str, token: &str, launch: Launch<'_>) -> Result<Edited, Refusal> {
    let mut doc: DocumentMut = before.parse().map_err(|_| UNPARSEABLE)?;
    let servers = doc
        .entry("mcp_servers")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_like_mut()
        .ok_or(SHAPE)?;
    let name = entry_name(
        short,
        |n| servers.contains_key(n),
        |n| {
            let Some(e) = servers.get(n) else { return false };
            launch.is_ours(
                e.get("command").and_then(Item::as_str),
                e.get("args")
                    .and_then(Item::as_array)
                    .into_iter()
                    .flatten()
                    .map(toml_edit::Value::as_str),
            )
        },
    );
    let entry_before = toml_snippet(&name, servers.get(&name), true);
    servers.remove(&name);
    let mut env = Table::new();
    env.insert(TOKEN_ENV, toml_edit::value(token));
    let mut args = Array::new();
    for a in launch.args() {
        args.push(a);
    }
    let mut entry = Table::new();
    entry.insert("command", toml_edit::value(launch.exe));
    entry.insert("args", toml_edit::value(args));
    entry.insert("env", Item::Table(env));
    if !before.trim().is_empty() {
        entry.decor_mut().set_prefix("\n");
    }
    let entry = Item::Table(entry);
    let entry_after = toml_snippet(&name, Some(&entry), false);
    servers.insert(&name, entry);
    Ok(Edited {
        text: doc.to_string(),
        name,
        entry_before,
        entry_after,
    })
}

/// Backs the file up (`<file>.zeima-bak-<timestamp>-<random>`, owner-only), then replaces it atomically. Returns the
/// backup's path. Refuses (`changed`) if the file is no longer the one the plan was made from. The new file and the
/// backup are `0600` at most: the new file holds a token, and the old file's mode (often `0644`) must not carry over.
pub fn write(plan: &Plan, home: &Path) -> io::Result<Option<PathBuf>> {
    // Checked again: the plan may be a while old.
    let path = resolve(&plan.path, home).map_err(|r| io::Error::new(io::ErrorKind::PermissionDenied, r))?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent directory"))?;
    fs::create_dir_all(dir)?;
    let current = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let unchanged = match &current {
        Some(bytes) => plan.exists && bytes == plan.before.as_bytes(),
        None => !plan.exists,
    };
    if !unchanged {
        return Err(io::Error::new(io::ErrorKind::InvalidData, CHANGED));
    }
    let perms = fs::metadata(&path).ok().map(|m| m.permissions());
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut backup = None;
    if let Some(bytes) = &current {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let b = dir.join(format!("{name}.zeima-bak-{stamp}-{}", random_suffix()));
        let mut f = create_private_new(&b)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        backup = Some(b);
    }
    let tmp = dir.join(format!(
        ".{name}.zeima-tmp-{}-{}",
        std::process::id(),
        random_suffix()
    ));
    let result = (|| {
        let mut f = create_private_new(&tmp)?;
        f.write_all(plan.after.as_bytes())?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        if let Some(p) = perms {
            use std::os::unix::fs::PermissionsExt;
            // Never wider than owner-only, whatever the old file had.
            fs::set_permissions(&tmp, fs::Permissions::from_mode(p.mode() & 0o600))?;
        }
        #[cfg(not(unix))]
        if let Some(p) = perms {
            fs::set_permissions(&tmp, p)?;
        }
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    Ok(backup)
}

/// A new file (never an existing one, never through a symlink), `0600` from the moment it exists.
fn create_private_new(path: &Path) -> io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
}

/// The user's home directory.
pub fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Launch<'static> = Launch {
        exe: "/opt/Zeima App/zeima",
        endpoint: "/run/user/1/zeima.sock",
    };

    fn home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn creates_a_new_json_file() {
        let h = home();
        let p = plan("gemini_cli", h.path(), None, "abcdef123", "tok", L).unwrap();
        assert_eq!(p.entry, "zeima");
        assert!(p.before.is_empty());
        write(&p, h.path()).unwrap();
        let text = fs::read_to_string(h.path().join(".gemini/settings.json")).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["mcpServers"]["zeima"]["command"], "/opt/Zeima App/zeima");
        assert_eq!(v["mcpServers"]["zeima"]["args"][2], "/run/user/1/zeima.sock");
        assert_eq!(v["mcpServers"]["zeima"]["env"][TOKEN_ENV], "tok");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(h.path().join(".gemini/settings.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn merges_and_keeps_other_content_and_order() {
        let h = home();
        let file = h.path().join(".gemini/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = "{\n    \"zTheme\": \"dark\",\n    \"mcpServers\": {\n        \"other\": { \"command\": \"x\" }\n    },\n    \"aLast\": [1, 2]\n}\n";
        fs::write(&file, original).unwrap();
        let p = plan("gemini_cli", h.path(), None, "abcdef", "tok", L).unwrap();
        assert!(p.after.starts_with("{\n    \"zTheme\": \"dark\",\n    \"mcpServers\": {\n        \"other\": {\n            \"command\": \"x\"\n        },\n        \"zeima\""));
        assert!(p
            .after
            .trim_end()
            .ends_with("\"aLast\": [\n        1,\n        2\n    ]\n}"));
        assert!(p.after.ends_with('\n'));
        let v: Value = serde_json::from_str(&p.after).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v.as_object().unwrap().keys().next().unwrap(), "zTheme");
    }

    #[test]
    fn rewriting_after_a_token_rotation_replaces_the_entry_in_place() {
        let h = home();
        let first = plan("gemini_cli", h.path(), None, "abcdef", "old", L).unwrap();
        write(&first, h.path()).unwrap();
        // The token was rotated: the same integration writes again with the new one.
        let again = plan("gemini_cli", h.path(), None, "abcdef", "new", L).unwrap();
        assert_eq!(again.entry, "zeima");
        let v: Value = serde_json::from_str(&again.after).unwrap();
        assert_eq!(v["mcpServers"].as_object().unwrap().len(), 1, "no duplicate");
        assert_eq!(v["mcpServers"]["zeima"]["env"][TOKEN_ENV], "new");
        // The same for TOML.
        let first = plan("codex", h.path(), None, "abcdef", "old", L).unwrap();
        write(&first, h.path()).unwrap();
        let again = plan("codex", h.path(), None, "abcdef", "new", L).unwrap();
        assert_eq!(again.entry, "zeima");
        let doc: toml::Table = again.after.parse().unwrap();
        assert_eq!(doc["mcp_servers"].as_table().unwrap().len(), 1);
        assert_eq!(
            doc["mcp_servers"]["zeima"]["env"][TOKEN_ENV].as_str(),
            Some("new")
        );
    }

    #[test]
    fn a_foreign_zeima_entry_is_never_overwritten() {
        let h = home();
        let file = h.path().join(".gemini/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Same name, other command; and the same command with other arguments.
        for foreign in [
            r#"{"mcpServers":{"zeima":{"command":"c","env":{"ZEIMA_MCP_TOKEN":"old"}}}}"#,
            r#"{"mcpServers":{"zeima":{"command":"/opt/Zeima App/zeima","args":["--mcp-stdio","--endpoint","/elsewhere.sock"]}}}"#,
        ] {
            fs::write(&file, foreign).unwrap();
            let p = plan("gemini_cli", h.path(), None, "abcdef", "new", L).unwrap();
            assert_eq!(p.entry, "zeima-abcdef");
            let v: Value = serde_json::from_str(&p.after).unwrap();
            let before: Value = serde_json::from_str(foreign).unwrap();
            assert_eq!(v["mcpServers"]["zeima"], before["mcpServers"]["zeima"]);
            write(&p, h.path()).unwrap();
            // A later write for that integration replaces its own entry.
            let again = plan("gemini_cli", h.path(), None, "abcdef", "newer", L).unwrap();
            assert_eq!(again.entry, "zeima-abcdef");
            let v: Value = serde_json::from_str(&again.after).unwrap();
            assert_eq!(v["mcpServers"].as_object().unwrap().len(), 2);
            assert_eq!(v["mcpServers"]["zeima-abcdef"]["env"][TOKEN_ENV], "newer");
        }
    }

    #[test]
    fn refuses_jsonc_and_odd_shapes() {
        let h = home();
        let file = h.path().join(".gemini/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{\n  // comment\n  \"a\": 1\n}\n").unwrap();
        assert_eq!(
            plan("gemini_cli", h.path(), None, "a", "t", L).unwrap_err(),
            UNPARSEABLE
        );
        fs::write(&file, "[1]").unwrap();
        assert_eq!(
            plan("gemini_cli", h.path(), None, "a", "t", L).unwrap_err(),
            SHAPE
        );
        fs::write(&file, r#"{"mcpServers": []}"#).unwrap();
        assert_eq!(
            plan("gemini_cli", h.path(), None, "a", "t", L).unwrap_err(),
            SHAPE
        );
        assert_eq!(
            plan("vscode", h.path(), None, "a", "t", L).unwrap_err(),
            UNSUPPORTED
        );
    }

    #[test]
    fn backs_up_and_never_widens_permissions() {
        let h = home();
        let file = h.path().join(".gemini/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let p = plan("gemini_cli", h.path(), None, "a", "t", L).unwrap();
        let backup = write(&p, h.path()).unwrap().expect("backup");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{}");
        assert!(backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("settings.json.zeima-bak-"));
        assert!(fs::read_to_string(&file).unwrap().contains("zeima"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // No temp file is left behind.
        let leftovers = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("zeima-tmp")
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_world_readable_config_does_not_leave_the_token_world_readable() {
        use std::os::unix::fs::PermissionsExt;
        let h = home();
        let file = h.path().join(".codex/config.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "model = \"x\"\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let p = plan("codex", h.path(), None, "a", "secret-token", L).unwrap();
        let backup = write(&p, h.path()).unwrap().unwrap();
        for f in [&file, &backup] {
            assert_eq!(
                fs::metadata(f).unwrap().permissions().mode() & 0o777,
                0o600,
                "{f:?}"
            );
        }
    }

    #[test]
    fn the_write_refuses_a_file_that_is_not_the_one_previewed() {
        let h = home();
        let file = h.path().join(".gemini/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{}").unwrap();
        let p = plan("gemini_cli", h.path(), None, "a", "t", L).unwrap();
        assert_eq!(p.before_hash, content_hash("{}"));
        fs::write(&file, r#"{"changed":true}"#).unwrap();
        assert_ne!(
            plan("gemini_cli", h.path(), None, "a", "t", L)
                .unwrap()
                .before_hash,
            p.before_hash
        );
        let err = write(&p, h.path()).unwrap_err();
        assert_eq!(err.to_string(), CHANGED);
        assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"changed":true}"#);
        // A file that appeared after a preview of "no file" counts as changed too.
        let fresh = home();
        let p = plan("gemini_cli", fresh.path(), None, "a", "t", L).unwrap();
        let f = fresh.path().join(".gemini/settings.json");
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, "{}").unwrap();
        assert_eq!(write(&p, fresh.path()).unwrap_err().to_string(), CHANGED);
    }

    #[test]
    fn the_preview_holds_only_our_entry_never_the_rest_of_the_file() {
        let h = home();
        let json = h.path().join(".gemini/settings.json");
        fs::create_dir_all(json.parent().unwrap()).unwrap();
        fs::write(
            &json,
            r#"{"mcpServers":{"other":{"command":"x","env":{"API_KEY":"sk-other-secret"}},"zeima":{"command":"/opt/Zeima App/zeima","args":["--mcp-stdio","--endpoint","/run/user/1/zeima.sock"],"env":{"ZEIMA_MCP_TOKEN":"old-token"}}},"apiKey":"sk-top"}"#,
        )
        .unwrap();
        let p = plan("gemini_cli", h.path(), None, "a", "new-token", L).unwrap();
        let shown = format!("{}{}", p.entry_before, p.entry_after);
        for secret in ["sk-other-secret", "sk-top", "old-token", "\"other\""] {
            assert!(!shown.contains(secret), "{secret} leaked: {shown}");
        }
        assert!(p.entry_before.contains("***") && p.entry_after.contains("new-token"));
        let toml = h.path().join(".codex/config.toml");
        fs::create_dir_all(toml.parent().unwrap()).unwrap();
        fs::write(
            &toml,
            "api_key = \"sk-top\"\n[mcp_servers.other.env]\nAPI_KEY = \"sk-other-secret\"\n",
        )
        .unwrap();
        let p = plan("codex", h.path(), None, "a", "new-token", L).unwrap();
        let shown = format!("{}{}", p.entry_before, p.entry_after);
        assert!(!shown.contains("sk-") && !shown.contains("other"), "{shown}");
        assert!(p.entry_after.contains("[mcp_servers.zeima") && p.entry_after.contains("new-token"));
    }

    #[test]
    fn toml_keeps_comments_and_other_tables() {
        let h = home();
        let file = h.path().join(".codex/config.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = "# my codex\nmodel = \"gpt\" # inline\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        fs::write(&file, original).unwrap();
        let p = plan("codex", h.path(), None, "abcdef", "tok", L).unwrap();
        assert!(p.after.starts_with(original), "{}", p.after);
        let doc: toml::Table = p.after.parse().unwrap();
        let z = &doc["mcp_servers"]["zeima"];
        assert_eq!(z["command"].as_str(), Some("/opt/Zeima App/zeima"));
        assert_eq!(z["args"].as_array().unwrap().len(), 3);
        assert_eq!(z["env"][TOKEN_ENV].as_str(), Some("tok"));
        assert_eq!(doc["mcp_servers"]["other"]["command"].as_str(), Some("x"));
        // New file: no stray `[mcp_servers]` header.
        let fresh = home();
        let p = plan("codex", fresh.path(), None, "abcdef", "tok", L).unwrap();
        assert!(!p.after.contains("[mcp_servers]\n"), "{}", p.after);
        assert!(p.after.contains("[mcp_servers.zeima.env]"));
        assert_eq!(
            plan("codex", fresh.path(), None, "abcdef", "t2", L)
                .unwrap()
                .entry,
            "zeima"
        );
    }

    #[test]
    fn toml_refuses_garbage() {
        let h = home();
        let file = h.path().join(".codex/config.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "mcp_servers = 3\n").unwrap();
        assert_eq!(plan("codex", h.path(), None, "a", "t", L).unwrap_err(), SHAPE);
        fs::write(&file, "= nope [").unwrap();
        assert_eq!(
            plan("codex", h.path(), None, "a", "t", L).unwrap_err(),
            UNPARSEABLE
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_out_of_home() {
        let h = home();
        let outside = home();
        fs::create_dir_all(h.path().join(".gemini")).unwrap();
        fs::write(outside.path().join("real.json"), "{}").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("real.json"),
            h.path().join(".gemini/settings.json"),
        )
        .unwrap();
        assert_eq!(
            plan("gemini_cli", h.path(), None, "a", "t", L).unwrap_err(),
            OUTSIDE_HOME
        );
        // A symlinked directory too.
        let h2 = home();
        std::os::unix::fs::symlink(outside.path(), h2.path().join(".gemini")).unwrap();
        assert_eq!(
            plan("gemini_cli", h2.path(), None, "a", "t", L).unwrap_err(),
            OUTSIDE_HOME
        );
    }
}
