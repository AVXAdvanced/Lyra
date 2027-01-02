use std::fs;
use std::path::{Path, PathBuf};

use lyra::keys::{export_key, generate_passphrase, import_key, parse_public_key, public_key_file};
use lyra::{
    EncryptOptions, ExposeSecret, KeyBundle, Lock, LyraError, PackageKind, SecretKey, SecretString, Unlock,
    decrypt_package_with, encrypt_paths_with, package_kind,
};

/// Low scrypt cost so tests run fast. Production uses age's ~1s default.
const FAST: u8 = 4;

fn noop(_: u64, _: u64) {}

fn sample(dir: &Path) -> PathBuf {
    let src = dir.join("note.txt");
    fs::write(&src, b"locked with a key").unwrap();
    src
}

fn lock_to(dir: &Path, keys: &[&SecretKey]) -> PathBuf {
    let pkg = dir.join("note.lyra");
    let lock = Lock::Keys(keys.iter().map(|k| k.public_key()).collect());
    encrypt_paths_with(&[sample(dir)], &pkg, lock, &EncryptOptions::default(), &mut noop).unwrap();
    pkg
}

fn open_with(pkg: &Path, dest: &Path, keys: Vec<SecretKey>) -> lyra::Result<lyra::DecryptReport> {
    decrypt_package_with(pkg, dest, Unlock::Keys(keys), &mut noop)
}

#[test]
fn key_package_roundtrip() {
    let t = tempfile::tempdir().unwrap();
    let me = SecretKey::generate();
    let pkg = lock_to(t.path(), &[&me]);
    assert_eq!(package_kind(&pkg).unwrap(), PackageKind::Keys);

    // the right key is found among others
    let out = t.path().join("out");
    open_with(&pkg, &out, vec![SecretKey::generate(), me]).unwrap();
    assert_eq!(fs::read(out.join("note.txt")).unwrap(), b"locked with a key");
}

#[test]
fn every_recipient_can_open_it() {
    let t = tempfile::tempdir().unwrap();
    let (me, friend) = (SecretKey::generate(), SecretKey::generate());
    let pkg = lock_to(t.path(), &[&me, &friend, &me]);
    open_with(&pkg, &t.path().join("a"), vec![me]).unwrap();
    open_with(&pkg, &t.path().join("b"), vec![friend]).unwrap();
}

#[test]
fn wrong_key_fails_and_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let pkg = lock_to(t.path(), &[&SecretKey::generate()]);
    let out = t.path().join("out");
    assert!(matches!(open_with(&pkg, &out, vec![SecretKey::generate()]), Err(LyraError::NoMatchingKey)));
    assert!(matches!(open_with(&pkg, &out, vec![]), Err(LyraError::NoMatchingKey)));
    assert!(!out.exists());
    let leftovers: Vec<_> = fs::read_dir(t.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".lyra-"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn password_and_key_packages_are_not_confused() {
    let t = tempfile::tempdir().unwrap();
    let key = SecretKey::generate();
    let key_pkg = lock_to(t.path(), &[&key]);
    let pw = || SecretString::from("correct horse".to_string());
    assert!(matches!(
        decrypt_package_with(&key_pkg, &t.path().join("x"), Unlock::Password(pw()), &mut noop),
        Err(LyraError::NeedsKey)
    ));

    let pw_pkg = t.path().join("pw.lyra");
    let opts = EncryptOptions { scrypt_work_factor: Some(FAST), ..Default::default() };
    encrypt_paths_with(&[sample(t.path())], &pw_pkg, Lock::Password(pw()), &opts, &mut noop).unwrap();
    assert_eq!(package_kind(&pw_pkg).unwrap(), PackageKind::Password);
    assert!(matches!(open_with(&pw_pkg, &t.path().join("y"), vec![key]), Err(LyraError::NeedsPassword)));
}

#[test]
fn no_recipients_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let pkg = t.path().join("none.lyra");
    let r = encrypt_paths_with(&[sample(t.path())], &pkg, Lock::Keys(vec![]), &EncryptOptions::default(), &mut noop);
    assert!(matches!(r, Err(LyraError::NoRecipients)));
    assert!(!pkg.exists());
}

#[test]
fn tampered_key_package_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let key = SecretKey::generate();
    let pkg = lock_to(t.path(), &[&key]);
    let mut bytes = fs::read(&pkg).unwrap();
    let n = bytes.len();
    bytes[n - 20] ^= 0x01;
    fs::write(&pkg, bytes).unwrap();
    assert!(matches!(open_with(&pkg, &t.path().join("out"), vec![key]), Err(LyraError::Corrupted)));
}

#[test]
fn key_file_roundtrip() {
    let key = SecretKey::generate();
    let bundle = KeyBundle { name: "Laptop".into(), created: 1_700_000_000, key: key.clone() };
    let pass = generate_passphrase();
    let file = export_key(&bundle, SecretString::from(pass.expose_secret().to_string()), Some(FAST)).unwrap();

    let plain = key.to_recovery();
    let needle = plain.expose_secret().as_bytes();
    assert!(!file.windows(needle.len()).any(|w| w == needle), "key file must not contain the key in the clear");

    let back = import_key(&file, pass).unwrap();
    assert_eq!(back.name, "Laptop");
    assert_eq!(back.created, 1_700_000_000);
    assert_eq!(back.key.public_key(), key.public_key());
}

#[test]
fn key_file_accepts_a_sloppily_typed_generated_passphrase() {
    let bundle = KeyBundle { name: "k".into(), created: 0, key: SecretKey::generate() };
    let pass = generate_passphrase();
    let file = export_key(&bundle, SecretString::from(pass.expose_secret().to_string()), Some(FAST)).unwrap();
    let typed = pass.expose_secret().to_lowercase().replace('-', " ");
    import_key(&file, SecretString::from(typed)).unwrap();
}

#[test]
fn key_file_rejects_wrong_passphrase_and_junk() {
    let bundle = KeyBundle { name: "k".into(), created: 0, key: SecretKey::generate() };
    let file = export_key(&bundle, SecretString::from("my own password".to_string()), Some(FAST)).unwrap();
    assert!(matches!(
        import_key(&file, SecretString::from("not it".to_string())),
        Err(LyraError::WrongPassphrase)
    ));
    assert!(matches!(import_key(b"LYRA\x01junk", SecretString::from("x".to_string())), Err(LyraError::NotAKeyFile)));

    let mut newer = file.clone();
    newer[4] = 9;
    assert!(matches!(import_key(&newer, SecretString::from("x".to_string())), Err(LyraError::UnsupportedKeyFile(9))));

    let mut cut = file;
    cut.truncate(cut.len() - 10);
    assert!(matches!(
        import_key(&cut, SecretString::from("my own password".to_string())),
        Err(LyraError::Corrupted)
    ));
}

#[test]
fn recovery_text_roundtrip() {
    let key = SecretKey::generate();
    let text = key.to_recovery();
    // written down in lower case over two lines
    let s = text.expose_secret().to_lowercase();
    let (a, b) = s.split_at(30);
    let back = SecretKey::from_recovery(&format!("{a}\n {b}")).unwrap();
    assert_eq!(back.public_key(), key.public_key());
    assert!(matches!(SecretKey::from_recovery("AGE-SECRET-KEY-PQ-1NOPE"), Err(LyraError::InvalidKey)));
}

#[test]
fn public_key_file_roundtrip() {
    let key = SecretKey::generate().public_key();
    let text = public_key_file("Ada\nLovelace", &key);
    let (name, back) = parse_public_key(&text).unwrap();
    assert_eq!(name.as_deref(), Some("AdaLovelace"));
    assert_eq!(back, key);

    // a bare key, pasted with a line break in it
    let bare = key.to_string();
    let (name, back) = parse_public_key(&format!("{}\n{}", &bare[..40], &bare[40..])).unwrap();
    assert_eq!(name, None);
    assert_eq!(back, key);

    assert!(matches!(parse_public_key("# just a comment"), Err(LyraError::InvalidKey)));
    assert!(matches!(parse_public_key("age1notakey"), Err(LyraError::InvalidKey)));
}

#[test]
fn check_unlock_finds_whether_a_key_opens_it() {
    let t = tempfile::tempdir().unwrap();
    let mine = SecretKey::generate();
    let other = SecretKey::generate();
    let pkg = lock_to(t.path(), &[&mine]);

    lyra::check_unlock(&pkg, &Unlock::Keys(vec![other.clone(), mine.clone()])).unwrap();
    assert!(matches!(lyra::check_unlock(&pkg, &Unlock::Keys(vec![other])), Err(LyraError::NoMatchingKey)));
    assert!(matches!(
        lyra::check_unlock(&pkg, &Unlock::Password(SecretString::from("pw".to_string()))),
        Err(LyraError::NeedsKey)
    ));
}

/// Anyone can make such a file, and age would be busy with it for minutes.
#[test]
fn an_endless_header_is_refused_at_once() {
    let t = tempfile::tempdir().unwrap();
    let pkg = t.path().join("p.lyra");
    let header = [&b"age-encryption.org/v1\n"[..], &b"-> a b\n\n".repeat(20_000)].concat();
    fs::write(&pkg, [b"LYRA\x02", &header[..]].concat()).unwrap();
    let start = std::time::Instant::now();
    let result = lyra::check_unlock(&pkg, &Unlock::Keys(vec![SecretKey::generate()]));
    assert!(matches!(result, Err(LyraError::Corrupted)), "{result:?}");
    let result = import_key(&[b"LYRK\x01", &header[..]].concat(), SecretString::from("pw".to_string()));
    assert!(matches!(result, Err(LyraError::Corrupted)), "{result:?}");
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
}

/// The limit on headers leaves room for as many keys as a package can have.
#[test]
fn the_most_keys_a_package_can_have_still_open_it() {
    let t = tempfile::tempdir().unwrap();
    let mut keys: Vec<SecretKey> = (0..500).map(|_| SecretKey::generate()).collect();
    let pkg = lock_to(t.path(), &keys.iter().collect::<Vec<_>>());
    lyra::check_unlock(&pkg, &Unlock::Keys(vec![keys[499].clone()])).unwrap();

    keys.push(SecretKey::generate());
    let all = Lock::Keys(keys.iter().map(SecretKey::public_key).collect());
    let out = t.path().join("more.lyra");
    let result = encrypt_paths_with(&[sample(t.path())], &out, all, &EncryptOptions::default(), &mut noop);
    assert!(matches!(result, Err(LyraError::TooManyRecipients(500))), "{result:?}");
    assert!(!out.exists());
}
