use pretty_assertions::assert_eq;
use sigmaos_readlink::{canonicalize, read_link};
use std::fs;

#[test]
fn reads_symlink() {
    let dir = std::env::temp_dir().join(format!("sigrl-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let target = dir.join("real");
    let link = dir.join("link");
    fs::write(&target, b"x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(
        read_link(link.to_str().unwrap()).unwrap(),
        target.to_string_lossy()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonicalize_resolves() {
    let dir = std::env::temp_dir().join(format!("sigrl2-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("f");
    fs::write(&f, b"x").unwrap();
    let c = canonicalize(f.to_str().unwrap()).unwrap();
    assert!(c.ends_with("f"));
    let _ = fs::remove_dir_all(&dir);
}
