//! Places in the file system.

use std::path::{Path, PathBuf};

/// The default user data directory, which is pandoc's: `pandoc` in the XDG data
/// directory, or `~/.pandoc` if only that exists; on Windows `%APPDATA%\\pandoc`.
pub fn user_data_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|d| !d.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        return var("APPDATA").map(|d| d.join("pandoc"));
    }
    let home = var("HOME");
    let new = var("XDG_DATA_HOME").or_else(|| Some(home.as_ref()?.join(".local/share"))).map(|d| d.join("pandoc"));
    match (new, home.map(|h| h.join(".pandoc"))) {
        (Some(new), Some(old)) if !new.is_dir() && old.is_dir() => Some(old),
        (new, _) => new,
    }
}

/// The absolute path without symbolic links, or `path` itself if it does not
/// exist. On Windows without the prefix `\\\\?\\`, which rules out slashes.
pub fn canonical(path: &Path) -> PathBuf {
    let Ok(full) = path.canonicalize() else { return path.to_path_buf() };
    if cfg!(windows) {
        if let Some(plain) = full.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|s| !s.starts_with("UNC")) {
            return plain.into();
        }
    }
    full
}
