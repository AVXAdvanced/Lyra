use std::fs;
use std::path::{Path, PathBuf};

use lyra::{EncryptOptions, LyraError, SecretString, decrypt_package, encrypt_paths};

/// Low scrypt cost so tests run fast. Production uses age's ~1s default.
fn opts() -> EncryptOptions {
    EncryptOptions { scrypt_work_factor: Some(4), ..Default::default() }
}

fn pw(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

fn noop(_: u64, _: u64) {}

fn enc(inputs: &[PathBuf], out: &Path, pass: &str) -> lyra::Result<lyra::EncryptReport> {
    encrypt_paths(inputs, out, pw(pass), &opts(), &mut noop)
}

fn dec(pkg: &Path, dest: &Path, pass: &str) -> lyra::Result<lyra::DecryptReport> {
    decrypt_package(pkg, dest, pw(pass), &mut noop)
}

#[test]
fn single_file_roundtrip() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("note.txt");
    fs::write(&src, b"hello lyra").unwrap();
    let pkg = t.path().join("note.lyra");

    enc(&[src], &pkg, "correct horse").unwrap();
    let out = t.path().join("out");
    let r = dec(&pkg, &out, "correct horse").unwrap();

    assert_eq!(r.files, 1);
    assert_eq!(fs::read(out.join("note.txt")).unwrap(), b"hello lyra");
}

#[test]
fn files_and_nested_folders_roundtrip() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.bin");
    let big: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 251) as u8).collect(); // spans many age chunks
    fs::write(&a, &big).unwrap();
    let dir = t.path().join("photos");
    fs::create_dir_all(dir.join("2024/empty")).unwrap();
    fs::write(dir.join("2024/x.jpg"), b"jpeg").unwrap();
    fs::write(dir.join("empty.txt"), b"").unwrap();
    let pkg = t.path().join("p.lyra");

    let mut last = (0, 0);
    let rep = encrypt_paths(&[a, dir], &pkg, pw("pw"), &opts(), &mut |d, t| last = (d, t)).unwrap();
    assert_eq!((rep.files, rep.dirs), (3, 3));
    assert_eq!(last, (300_004, 300_004));

    let out = t.path().join("out");
    dec(&pkg, &out, "pw").unwrap();
    assert_eq!(fs::read(out.join("a.bin")).unwrap(), big);
    assert_eq!(fs::read(out.join("photos/2024/x.jpg")).unwrap(), b"jpeg");
    assert_eq!(fs::read(out.join("photos/empty.txt")).unwrap(), b"");
    assert!(out.join("photos/2024/empty").is_dir());
}

#[test]
fn wrong_password_fails_and_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("s.txt");
    fs::write(&src, b"secret").unwrap();
    let pkg = t.path().join("s.lyra");
    enc(&[src], &pkg, "right").unwrap();

    let out = t.path().join("out");
    assert!(matches!(dec(&pkg, &out, "wrong"), Err(LyraError::WrongPassphrase)));
    assert!(!out.exists());
    assert_no_staging_dirs(t.path());
}

#[test]
fn tampered_package_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("s.bin");
    fs::write(&src, vec![7u8; 200_000]).unwrap();
    let pkg = t.path().join("s.lyra");
    enc(&[src], &pkg, "pw").unwrap();

    let mut bytes = fs::read(&pkg).unwrap();
    let i = bytes.len() - 100; // inside the ciphertext payload
    bytes[i] ^= 0x01;
    fs::write(&pkg, &bytes).unwrap();

    let out = t.path().join("out");
    assert!(matches!(dec(&pkg, &out, "pw"), Err(LyraError::Corrupted)));
    assert!(!out.exists());
    assert_no_staging_dirs(t.path());
}

#[test]
fn truncated_package_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("s.bin");
    fs::write(&src, vec![1u8; 200_000]).unwrap();
    let pkg = t.path().join("s.lyra");
    enc(&[src], &pkg, "pw").unwrap();

    // Cut exactly at an age chunk boundary region so earlier chunks stay valid.
    let bytes = fs::read(&pkg).unwrap();
    fs::write(&pkg, &bytes[..bytes.len() - 1000]).unwrap();

    let out = t.path().join("out");
    assert!(matches!(dec(&pkg, &out, "pw"), Err(LyraError::Corrupted)));
    assert!(!out.exists());
}

#[test]
fn non_lyra_file_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("x.lyra");
    fs::write(&f, b"definitely not a package").unwrap();
    assert!(matches!(dec(&f, &t.path().join("o"), "pw"), Err(LyraError::NotAPackage)));
}

#[test]
fn refuses_to_overwrite_without_flag() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("a.txt");
    fs::write(&src, b"a").unwrap();
    let pkg = t.path().join("a.lyra");
    fs::write(&pkg, b"existing").unwrap();

    assert!(matches!(enc(std::slice::from_ref(&src), &pkg, "pw"), Err(LyraError::OutputExists(_))));
    assert_eq!(fs::read(&pkg).unwrap(), b"existing");

    let o = EncryptOptions { overwrite: true, ..opts() };
    encrypt_paths(&[src], &pkg, pw("pw"), &o, &mut noop).unwrap();

    let existing_dir = t.path().join("exists");
    fs::create_dir(&existing_dir).unwrap();
    assert!(matches!(dec(&pkg, &existing_dir, "pw"), Err(LyraError::OutputExists(_))));
}

#[test]
fn rejects_duplicate_top_level_names_and_empty_password() {
    let t = tempfile::tempdir().unwrap();
    for d in ["x", "y"] {
        fs::create_dir(t.path().join(d)).unwrap();
        fs::write(t.path().join(d).join("same.txt"), b"1").unwrap();
    }
    let a = t.path().join("x/same.txt");
    let b = t.path().join("y/same.txt");
    let pkg = t.path().join("p.lyra");
    assert!(matches!(enc(&[a.clone(), b], &pkg, "pw"), Err(LyraError::DuplicateName(_))));
    assert!(matches!(enc(&[a], &pkg, ""), Err(LyraError::EmptyPassphrase)));
    assert!(!pkg.exists());
}

#[test]
fn packaging_a_folder_into_itself_excludes_the_package() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("d");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("f.txt"), b"f").unwrap();
    let pkg = dir.join("d.lyra");
    enc(std::slice::from_ref(&dir), &pkg, "pw").unwrap();
    // Re-encrypt over the existing package that now lives inside the folder.
    let o = EncryptOptions { overwrite: true, ..opts() };
    let r = encrypt_paths(&[dir], &pkg, pw("pw"), &o, &mut noop).unwrap();
    assert_eq!(r.files, 1);
}

#[cfg(unix)]
#[test]
fn symlinks_are_skipped_when_packing() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("d");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("real.txt"), b"r").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", dir.join("link")).unwrap();
    let pkg = t.path().join("d.lyra");
    let r = enc(&[dir], &pkg, "pw").unwrap();
    assert_eq!(r.files, 1);
    assert_eq!(r.skipped.len(), 1);
}

#[cfg(unix)]
#[test]
fn malicious_symlink_entry_is_rejected_on_unpack() {
    // Hand-craft a validly encrypted package whose tar contains a symlink,
    // as an attacker who knows the password could.
    use std::io::Write;
    let t = tempfile::tempdir().unwrap();
    let mut tar_bytes = Vec::new();
    {
        let mut b = tar::Builder::new(&mut tar_bytes);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        b.append_link(&mut h, "evil", "/etc").unwrap();
        b.finish().unwrap();
    }
    let mut recipient = age::scrypt::Recipient::new(pw("pw"));
    recipient.set_work_factor(4);
    let e = age::Encryptor::with_recipients(std::iter::once(&recipient as _)).unwrap();
    let mut pkg_bytes = b"LYRA\x01".to_vec();
    let mut w = e.wrap_output(&mut pkg_bytes).unwrap();
    w.write_all(&tar_bytes).unwrap();
    w.finish().unwrap();
    let pkg = t.path().join("evil.lyra");
    fs::write(&pkg, pkg_bytes).unwrap();

    let out = t.path().join("out");
    assert!(matches!(dec(&pkg, &out, "pw"), Err(LyraError::UnsafeEntry(_))));
    assert!(!out.exists());
}

fn assert_no_staging_dirs(dir: &Path) {
    let leftovers: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".lyra-"))
        .collect();
    assert!(leftovers.is_empty(), "staging left behind: {leftovers:?}");
}

#[test]
fn check_unlock_tries_a_password_without_extracting() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("note.txt");
    fs::write(&src, b"hello").unwrap();
    let pkg = t.path().join("note.lyra");
    enc(&[src], &pkg, "right").unwrap();

    lyra::check_unlock(&pkg, &lyra::Unlock::Password(pw("right"))).unwrap();
    assert!(matches!(
        lyra::check_unlock(&pkg, &lyra::Unlock::Password(pw("wrong"))),
        Err(LyraError::WrongPassphrase)
    ));
    assert!(matches!(lyra::check_unlock(&pkg, &lyra::Unlock::Keys(vec![])), Err(LyraError::NeedsPassword)));
    // nothing was written next to it
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 2);
}
