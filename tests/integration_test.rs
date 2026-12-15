use pretty_assertions::assert_eq;
use sigmaos_readlink::{areadlink, canonicalize, quotef, CanMode};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sigrl-{}-{}", std::process::id(), tag));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn b(p: &Path) -> Vec<u8> {
    p.as_os_str().as_bytes().to_vec()
}

#[test]
fn areadlink_returns_target() {
    // Arrange
    let dir = scratch("areadlink");
    let target = dir.join("real");
    let link = dir.join("link");
    fs::write(&target, b"x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    // Act
    let got = areadlink(&b(&link), 1024).unwrap();
    // Assert
    assert_eq!(got, b(&target));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn areadlink_rejects_non_symlink() {
    // Arrange
    let dir = scratch("notlink");
    let f = dir.join("f");
    fs::write(&f, b"x").unwrap();
    // Act
    let err = areadlink(&b(&f), 1024).unwrap_err();
    // Assert
    assert_eq!(err, libc::EINVAL);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_existing_requires_all_components() {
    // Arrange
    let dir = scratch("canon-e");
    let f = dir.join("f");
    fs::write(&f, b"x").unwrap();
    let missing = dir.join("no-such");
    // Act
    let ok = canonicalize(&b(&f), CanMode::Existing).unwrap();
    let bad = canonicalize(&b(&missing), CanMode::Existing).unwrap_err();
    // Assert
    assert!(ok.ends_with(b"f"));
    assert_eq!(bad, libc::ENOENT);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_missing_allows_missing_tail() {
    // Arrange
    let dir = scratch("canon-m");
    let missing = dir.join("no-such/deep");
    // Act
    let got = canonicalize(&b(&missing), CanMode::Missing).unwrap();
    // Assert
    assert!(got.ends_with(b"no-such/deep"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_resolves_symlink_chain() {
    // Arrange
    let dir = scratch("canon-chain");
    let real = dir.join("real");
    fs::write(&real, b"x").unwrap();
    let l1 = dir.join("l1");
    let l2 = dir.join("l2");
    std::os::unix::fs::symlink(&real, &l1).unwrap();
    std::os::unix::fs::symlink(&l1, &l2).unwrap();
    // Act
    let got = canonicalize(&b(&l2), CanMode::Existing).unwrap();
    // Assert
    assert!(got.ends_with(b"real"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_reports_eloop() {
    // Arrange
    let dir = scratch("canon-loop");
    let a = dir.join("a");
    let bb = dir.join("b");
    std::os::unix::fs::symlink(&bb, &a).unwrap();
    std::os::unix::fs::symlink(&a, &bb).unwrap();
    // Act
    let err = canonicalize(&b(&a), CanMode::Existing).unwrap_err();
    // Assert
    assert_eq!(err, libc::ELOOP);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn quotef_quotes_special_names() {
    // Arrange / Act / Assert
    assert_eq!(quotef(b"plain"), b"plain");
    assert_eq!(quotef(b"a b"), b"'a b'");
    assert_eq!(quotef(b"it's"), b"\"it's\"");
}
