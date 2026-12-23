//! The jobs that encrypt and decrypt. They run on a worker thread and know
//! nothing of the window: what they need is handed to them, and what they did
//! comes back as an `Outcome`.

use super::*;

pub(super) enum Job {
    /// One package after another, all locked the same way.
    Encrypt { packs: Vec<Pack>, lock: Lock },
    /// One after another, into a new folder each.
    Decrypt { packages: Vec<Opening> },
}

/// What failed (package, why) is told apart from what was done, since some
/// of several packages can fail.
pub(super) enum Outcome {
    Sealed { done: Vec<SealedPack>, failed: Vec<(PathBuf, LyraError)> },
    /// Packages decrypted: id, where to, files.
    Opened { done: Vec<(i32, PathBuf, u64)>, failed: Vec<(PathBuf, LyraError)> },
    /// The user's keys couldn't be read.
    Problem(String),
}

pub(super) struct Pack {
    /// The entries in it.
    pub(super) ids: Vec<i32>,
    pub(super) inputs: Vec<PathBuf>,
    pub(super) output: PathBuf,
}

impl Pack {
    pub(super) fn new(dir: &Path, name: &str, entries: &[&Entry]) -> Self {
        Self {
            ids: entries.iter().map(|e| e.id).collect(),
            inputs: entries.iter().map(|e| e.path.clone()).collect(),
            output: dir.join(format!("{name}.{EXTENSION}")),
        }
    }
}

pub(super) struct SealedPack {
    pub(super) ids: Vec<i32>,
    pub(super) output: PathBuf,
    pub(super) files: u64,
    pub(super) bytes: u64,
    /// Links and special files in the folders, which were left out.
    pub(super) skipped: Vec<PathBuf>,
}

pub(super) struct Opening {
    pub(super) id: i32,
    pub(super) package: PathBuf,
    pub(super) dest: PathBuf,
    pub(super) unlock: Unlocker,
}

/// How a package will be opened. Keys are only read from the keychain on the
/// worker thread, since that can make the system ask for permission.
pub(super) enum Unlocker {
    Password(SecretString),
    MyKeys(Secrets, Vec<String>),
}

impl Job {
    /// `keep_unmarked` is asked about files that couldn't be marked as
    /// downloaded: which package they're from, and which they are.
    pub(super) fn run(
        self,
        progress: &mut dyn FnMut(u64, u64),
        keep_unmarked: &mut dyn FnMut(&Path, &[PathBuf]) -> bool,
    ) -> Outcome {
        match self {
            Job::Encrypt { packs, lock } => {
                let n = packs.len() as u64;
                let (mut done, mut failed) = (Vec::new(), Vec::new());
                for (k, pack) in packs.into_iter().enumerate() {
                    // each package is an equal share of the progress
                    let mut each = |d: u64, t: u64| {
                        let part = d.saturating_mul(1000).checked_div(t).unwrap_or(1000);
                        progress(k as u64 * 1000 + part, n * 1000);
                    };
                    let options = EncryptOptions::default();
                    match lyra::encrypt_paths_with(&pack.inputs, &pack.output, copy_lock(&lock), &options, &mut each) {
                        Ok(r) => {
                            done.push(SealedPack {
                                ids: pack.ids,
                                output: pack.output,
                                files: r.files,
                                bytes: r.bytes,
                                skipped: r.skipped,
                            })
                        }
                        Err(e) => failed.push((pack.output, e)),
                    }
                }
                Outcome::Sealed { done, failed }
            }
            Job::Decrypt { packages } => {
                let sizes: Vec<u64> =
                    packages.iter().map(|o| fs::metadata(&o.package).map(|m| m.len()).unwrap_or(0)).collect();
                let total: u64 = sizes.iter().sum();
                // the keychain is read once, for every package that needs it
                let mut my_keys: Option<Vec<lyra::SecretKey>> = None;
                let (mut done, mut failed) = (Vec::new(), Vec::new());
                let mut before = 0;
                // passwords first, so keys that can't be read don't hold them up
                let mut packages: Vec<(Opening, u64)> = packages.into_iter().zip(sizes).collect();
                packages.sort_by_key(|(o, _)| matches!(o.unlock, Unlocker::MyKeys(..)));
                for (o, size) in packages {
                    let unlock = match o.unlock {
                        Unlocker::Password(p) => Unlock::Password(p),
                        Unlocker::MyKeys(secrets, ids) => {
                            if my_keys.is_none() {
                                match secrets.get_all(&ids) {
                                    Ok(keys) => my_keys = Some(keys),
                                    Err(detail) if done.is_empty() && failed.is_empty() => {
                                        return Outcome::Problem(detail);
                                    }
                                    Err(detail) => {
                                        failed.push((o.package, LyraError::Io(std::io::Error::other(detail))));
                                        continue;
                                    }
                                }
                            }
                            Unlock::Keys(my_keys.clone().unwrap_or_default())
                        }
                    };
                    let mut each = |d: u64, _: u64| progress(before + d, total);
                    let mut keep = |files: &[PathBuf]| keep_unmarked(&o.package, files);
                    match lyra::decrypt_package_asking(&o.package, &o.dest, unlock, &mut each, &mut keep) {
                        Ok(r) => done.push((o.id, o.dest, r.files)),
                        Err(e) => failed.push((o.package, e)),
                    }
                    before += size;
                }
                Outcome::Opened { done, failed }
            }
        }
    }
}

fn copy_lock(lock: &Lock) -> Lock {
    match lock {
        Lock::Password(p) => Lock::Password(p.clone()),
        Lock::Keys(keys) => Lock::Keys(keys.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn links_left_out_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("real.txt"), "text").unwrap();
        std::os::unix::fs::symlink("real.txt", folder.join("link.txt")).unwrap();
        let pack = Pack { ids: vec![1], inputs: vec![folder], output: dir.path().join("out.lyra") };
        let job = Job::Encrypt { packs: vec![pack], lock: Lock::Password("a long password".to_string().into()) };
        let Outcome::Sealed { done, failed } = job.run(&mut |_, _| {}, &mut |_, _| false) else { panic!() };
        assert!(failed.is_empty());
        assert_eq!(done[0].files, 1);
        assert_eq!(done[0].skipped.len(), 1);
        assert!(done[0].skipped[0].ends_with("folder/link.txt"));
    }
}
