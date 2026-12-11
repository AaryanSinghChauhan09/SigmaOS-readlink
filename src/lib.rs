//! readlink — print the target of a symbolic link.
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::Path;

/// Read the symlink target at `path`.
pub fn read_link(path: &str) -> io::Result<String> {
    let t = fs::read_link(path)?;
    Ok(t.to_string_lossy().into_owned())
}

/// Canonicalize path (like realpath -m semantics for existing paths).
pub fn canonicalize(path: &str) -> io::Result<String> {
    fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned())
}
