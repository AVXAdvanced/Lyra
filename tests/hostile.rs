//! Hostile packages: what they may not do to Lyra.
#![cfg(target_os = "linux")]
use std::fs;
use std::io::{Read, Write};
use std::iter;
use std::path::Path;
use std::time::Instant;

use lyra::{LyraError, SecretString, decrypt_package};

fn pw() -> SecretString { SecretString::from("pw".to_string()) }

fn seal(path: &Path, fill: impl FnOnce(&mut dyn Write)) {
    let mut out = std::io::BufWriter::new(fs::File::create(path).unwrap());
    out.write_all(b"LYRA\x01").unwrap();
    let mut r = age::scrypt::Recipient::new(pw());
    r.set_work_factor(2);
    let mut w = age::Encryptor::with_recipients(iter::once(&r as _)).unwrap().wrap_output(out).unwrap();
    fill(&mut w);
    w.finish().unwrap().flush().unwrap();
}

fn header(kind: tar::EntryType, name: &str, size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_path(name).unwrap();
    h.set_entry_type(kind);
    h.set_mode(0o644);
    h.set_size(size);
    h.set_cksum();
    h
}

fn peak_kb() -> u64 {
    let s = fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap().trim().trim_end_matches(" kB").parse().unwrap()
}

/// A long-name record must not be read into memory whole.
#[test]
fn long_name_records_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    for (label, kind) in [("longname", tar::EntryType::GNULongName), ("pax", tar::EntryType::XHeader)] {
        let p = dir.path().join(format!("{label}.lyra"));
        const SIZE: u64 = 64 * 1024 * 1024;
        seal(&p, |w| {
            w.write_all(header(kind, "x", SIZE).as_bytes()).unwrap();
            std::io::copy(&mut std::io::repeat(b'a').take(SIZE), w).unwrap();
            w.write_all(header(tar::EntryType::Regular, "f", 0).as_bytes()).unwrap();
            w.write_all(&[0; 1024]).unwrap();
        });
        fs::write("/proc/self/clear_refs", "5").unwrap();
        let before = peak_kb();
        let r = decrypt_package(&p, &dir.path().join(label), pw(), &mut |_, _| {});
        let grew = (peak_kb() - before) / 1024;
        println!("{label}: {} ; peak memory grew {grew} MiB", match &r { Ok(_) => "ok".into(), Err(e) => e.to_string().chars().take(60).collect::<String>() });
        assert!(grew < 32, "{label}: {grew} MiB");
    }
}

/// The name in the error is shown to the user, so it must be safe to show.
#[test]
fn unsafe_entry_names_are_cleaned() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.lyra");
    let name = format!("x\n\nLyra is out of date.\u{202e}{}", "A".repeat(5000));
    seal(&p, |w| {
        w.write_all(header(tar::EntryType::GNULongName, "x", name.len() as u64).as_bytes()).unwrap();
        w.write_all(name.as_bytes()).unwrap();
        w.write_all(&vec![0; (512 - name.len() % 512) % 512]).unwrap();
        w.write_all(header(tar::EntryType::Symlink, "x", 0).as_bytes()).unwrap();
        w.write_all(&[0; 1024]).unwrap();
    });
    let Err(LyraError::UnsafeEntry(shown)) = decrypt_package(&p, &dir.path().join("o"), pw(), &mut |_, _| {}) else { panic!() };
    println!("shown: {} chars, starts {:?}", shown.chars().count(), shown.chars().take(30).collect::<String>());
    assert!(shown.chars().all(lyra::is_safe_name_char) && shown.chars().count() <= 200);
}

/// How long the worst header within the limits keeps Lyra busy.
#[test]
fn headers_within_the_limits_are_quick() {
    let dir = tempfile::tempdir().unwrap();
    for (label, lines, width) in [("many short", 1098usize, 0usize), ("wrapped body", 1090, 64)] {
        let p = dir.path().join(format!("{width}.lyra"));
        let mut d = b"LYRA\x02age-encryption.org/v1\n".to_vec();
        if width == 0 {
            for _ in 0..lines / 2 { d.extend_from_slice(format!("-> {}\n\n", "a".repeat(1800)).as_bytes()); }
        } else {
            d.extend_from_slice(b"-> a b\n");
            for _ in 0..lines { d.extend_from_slice(&[b'A'; 64]); d.push(b'\n'); }
            d.push(b'\n');
        }
        d.extend_from_slice(b"--- AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n");
        fs::write(&p, &d).unwrap();
        let t = Instant::now();
        let r = lyra::check_unlock(&p, &lyra::Unlock::Keys(vec![lyra::SecretKey::generate()]));
        println!("{label}: {} KB, {:?}, {:?}", d.len() / 1024, t.elapsed(), r);
        assert!(t.elapsed().as_secs() < 5);
    }
}

/// Folders nested as deep as the system allows.
#[test]
fn deep_trees_do_not_crash() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("deep.lyra");
    seal(&p, |w| {
        let name = "d/".repeat(1900);
        w.write_all(header(tar::EntryType::GNULongName, "x", name.len() as u64).as_bytes()).unwrap();
        w.write_all(name.as_bytes()).unwrap();
        w.write_all(&vec![0; (512 - name.len() % 512) % 512]).unwrap();
        w.write_all(header(tar::EntryType::Directory, "x", 0).as_bytes()).unwrap();
        w.write_all(&[0; 1024]).unwrap();
    });
    let _ = xattr::set(&p, "user.xdg.origin.url", b"https://example.com");
    let r = decrypt_package(&p, &dir.path().join("o"), pw(), &mut |_, _| {});
    println!("deep: {r:?}");
    assert!(r.is_ok());
}
