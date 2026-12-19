//! Where the local MCP server listens: a Unix domain socket in the private
//! data folder, or a named pipe on Windows. The path is the single source of
//! truth; it is written into client configs as `--endpoint <path>`.

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

/// macOS allows 104 bytes in `sun_path`, Linux 108; stay below both (with the terminating NUL).
#[cfg(unix)]
const MAX_SOCKET_PATH: usize = 100;

/// The endpoint of the instance whose data folder is `data_dir`. `tag` is the
/// short name of a test instance (`ZEIMA_DATA_DIR`), `None` for the main one.
#[cfg(unix)]
pub fn endpoint(data_dir: &Path, tag: Option<&str>) -> std::io::Result<String> {
    let direct = data_dir.join("mcp.sock");
    if direct.as_os_str().len() <= MAX_SOCKET_PATH {
        return Ok(direct.to_string_lossy().into_owned());
    }
    let dir = fallback_dir(data_dir, tag)?;
    Ok(dir.join("mcp.sock").to_string_lossy().into_owned())
}

#[cfg(windows)]
pub fn endpoint(_data_dir: &Path, tag: Option<&str>) -> std::io::Result<String> {
    // Not a secret: the pipe's security descriptor keeps other users out. The name only has to differ per user
    // and per instance.
    let who = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").unwrap_or_default(),
        std::env::var("USERNAME").unwrap_or_default()
    );
    Ok(format!(
        r"\\.\pipe\zeima-mcp-{:08x}-{}",
        fnv(&who),
        tag.unwrap_or("main")
    ))
}

#[cfg(windows)]
fn fnv(text: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in text.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// `$TMPDIR/zeima-<uid>-<tag or main>/`, created 0700. An existing folder is
/// used only if it is ours, not a link, and closed to others (the shared
/// temp folder is where another user could have planted one).
#[cfg(unix)]
fn fallback_dir(data_dir: &Path, tag: Option<&str>) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    let _ = data_dir;
    // The uid of this process, not of whatever the data folder is (it may not exist yet).
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("zeima-{uid}-{}", tag.unwrap_or("main")));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.permissions().mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("{} is not a private folder of this user", dir.display()),
        ));
    }
    Ok(dir)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// As long as a real `instance::tag`, so that the socket path still fits
    /// under the long temp folder of macOS. The end of an id is its random part.
    fn unique_tag() -> String {
        let id = zeima_core::ids::new_id().replace('-', "");
        id[id.len() - 8..].to_string()
    }

    #[test]
    fn a_short_data_dir_holds_the_socket_itself() {
        let dir = Path::new("/tmp/zeima-short");
        assert_eq!(endpoint(dir, None).unwrap(), "/tmp/zeima-short/mcp.sock");
    }

    #[test]
    fn a_long_data_dir_falls_back_to_a_private_folder_under_temp() {
        let tag = unique_tag();
        let long = std::env::temp_dir().join("x".repeat(120));
        std::fs::create_dir_all(&long).unwrap();
        let ep = endpoint(&long, Some(&tag)).unwrap();
        assert!(ep.len() <= MAX_SOCKET_PATH, "{ep}");
        assert!(ep.contains(&format!("-{tag}/mcp.sock")));
        let dir = Path::new(&ep).parent().unwrap();
        assert_eq!(
            std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // Asking again reuses it.
        assert_eq!(endpoint(&long, Some(&tag)).unwrap(), ep);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(&long).unwrap();
    }

    #[test]
    fn the_private_folder_is_named_after_this_process_uid_even_without_a_data_folder() {
        let tag = unique_tag();
        let missing = std::env::temp_dir().join("z".repeat(120)).join("not-created");
        let ep = endpoint(&missing, Some(&tag)).unwrap();
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let dir = Path::new(&ep).parent().unwrap();
        assert!(dir.ends_with(format!("zeima-{uid}-{tag}")), "{ep}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_open_to_others_is_refused() {
        let tag = unique_tag();
        let long = std::env::temp_dir().join("y".repeat(120));
        std::fs::create_dir_all(&long).unwrap();
        let ep = endpoint(&long, Some(&tag)).unwrap();
        let dir = Path::new(&ep).parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(endpoint(&long, Some(&tag)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&long).unwrap();
    }
}
