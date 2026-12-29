//! The jobs that encrypt and decrypt. They run on a worker thread and know
//! nothing of the window: what they need is handed to them, and what they did
//! comes back as an `Outcome`.

use std::collections::HashMap;
use std::ops::Range;

use lyra::Watch;

use super::*;
use crate::gui::quitting::Unfinished;

/// Which part of a job an entry is: the progress, from 0 to 1, at which it
/// starts and is done.
pub(super) type Share = Range<f32>;

/// The least an entry gets, so that an empty file has a share too.
const LEAST_SHARE: f32 = 0.0005;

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
    /// Passwords go first, so keys that can't be read don't hold them up.
    pub(super) fn decrypt(mut packages: Vec<Opening>) -> Self {
        packages.sort_by_key(|o| matches!(o.unlock, Unlocker::MyKeys(..)));
        Job::Decrypt { packages }
    }

    /// The share of each entry in the job, by its id. `size` is what an entry
    /// takes up, if that's known by now.
    pub(super) fn shares(&self, size: impl Fn(i32) -> Option<u64>) -> HashMap<i32, Share> {
        let sized = |ids: &[i32]| ids.iter().map(|&id| (id, size(id))).collect::<Vec<_>>();
        match self {
            Job::Encrypt { packs, .. } => {
                let n = packs.len() as f32;
                let of_pack = |(k, pack): (usize, &Pack)| split(k as f32 / n..(k + 1) as f32 / n, &sized(&pack.ids));
                packs.iter().enumerate().flat_map(of_pack).collect()
            }
            Job::Decrypt { packages } => {
                let ids: Vec<i32> = packages.iter().map(|o| o.id).collect();
                split(0.0..1.0, &sized(&ids)).into_iter().collect()
            }
        }
    }

    /// `keep_unmarked` is asked about files that couldn't be marked as
    /// downloaded: which package they're from, and which they are. Setting
    /// `cancel` ends the job, and the temporary folders of a decryption are
    /// noted in `records` meanwhile, if there's such a folder.
    pub(super) fn run(
        self,
        cancel: &Arc<AtomicBool>,
        records: Option<&Path>,
        progress: &mut dyn FnMut(u64, u64),
        keep_unmarked: &mut dyn FnMut(&Path, &[PathBuf]) -> bool,
    ) -> Outcome {
        match self {
            Job::Encrypt { packs, lock } => {
                let n = packs.len() as u64;
                let (mut done, mut failed) = (Vec::new(), Vec::new());
                for (k, pack) in packs.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    // each package is an equal share of the progress
                    let mut each = |d: u64, t: u64| {
                        let part = d.saturating_mul(1000).checked_div(t).unwrap_or(1000);
                        progress(k as u64 * 1000 + part, n * 1000);
                    };
                    let options = EncryptOptions { cancel: Some(cancel.clone()), ..Default::default() };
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
                let mut record = records.and_then(|folder| {
                    Unfinished::start(folder).inspect_err(|e| eprintln!("lyra: could not record this job: {e}")).ok()
                });
                for (o, size) in packages.into_iter().zip(sizes) {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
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
                    let mut staging = |folder: &Path| {
                        if let Some(Err(e)) = record.as_mut().map(|r| r.add(folder)) {
                            eprintln!("lyra: could not record {}: {e}", folder.display());
                        }
                    };
                    let watch = Watch { keep_unmarked: &mut keep, staging: &mut staging, cancel };
                    match lyra::decrypt_package_watched(&o.package, &o.dest, unlock, &mut each, watch) {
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

/// Divides `whole` among entries that are worked on one after another. When a
/// size isn't known there's no telling where one ends and the next begins, so
/// each gets all of it.
fn split(whole: Share, sizes: &[(i32, Option<u64>)]) -> Vec<(i32, Share)> {
    let total: Option<u64> = sizes.iter().map(|&(_, size)| size).sum();
    let Some(total) = total.filter(|&total| total > 0) else {
        return sizes.iter().map(|&(id, _)| (id, whole.clone())).collect();
    };
    let at = |bytes: u64| whole.start + (whole.end - whole.start) * (bytes as f64 / total as f64) as f32;
    let mut before = 0;
    let mut next = |&(id, size): &(i32, Option<u64>)| {
        let start = at(before).min(whole.end - LEAST_SHARE);
        before += size.unwrap_or(0);
        (id, start..at(before).max(start + LEAST_SHARE))
    };
    sizes.iter().map(&mut next).collect()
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

    fn pack(ids: &[i32]) -> Pack {
        Pack { ids: ids.to_vec(), inputs: Vec::new(), output: PathBuf::new() }
    }

    fn password() -> Lock {
        Lock::Password("a long password".to_string().into())
    }

    /// Entry `id` takes up `id` hundred bytes.
    fn by_id(id: i32) -> Option<u64> {
        Some(id as u64 * 100)
    }

    #[test]
    fn files_share_a_package_by_size() {
        let job = Job::Encrypt { packs: vec![pack(&[1, 3])], lock: password() };
        assert_eq!(job.shares(by_id), HashMap::from([(1, 0.0..0.25), (3, 0.25..1.0)]));
        // packages share the job equally, whatever is in them
        let job = Job::Encrypt { packs: vec![pack(&[1, 3]), pack(&[9])], lock: password() };
        assert_eq!(job.shares(by_id), HashMap::from([(1, 0.0..0.125), (3, 0.125..0.5), (9, 0.5..1.0)]));
    }

    #[test]
    fn files_of_unknown_size_share_all_of_it() {
        let job = Job::Encrypt { packs: vec![pack(&[1, 2])], lock: password() };
        assert_eq!(job.shares(|id| (id == 1).then_some(100)), HashMap::from([(1, 0.0..1.0), (2, 0.0..1.0)]));
        assert_eq!(job.shares(|_| Some(0)), HashMap::from([(1, 0.0..1.0), (2, 0.0..1.0)]));
    }

    #[test]
    fn an_empty_file_has_a_share_that_ends() {
        let sizes = [(0, Some(0)), (1, Some(500)), (2, Some(0))];
        for (_, share) in split(0.0..1.0, &sizes) {
            assert!(share.start < share.end && share.end <= 1.0, "{share:?}");
        }
    }

    #[test]
    fn packages_opened_with_a_password_go_first() {
        let opening = |id, unlock| Opening { id, package: PathBuf::new(), dest: PathBuf::new(), unlock };
        let job = Job::decrypt(vec![
            opening(1, Unlocker::MyKeys(Secrets::memory(), Vec::new())),
            opening(3, Unlocker::Password("x".to_string().into())),
        ]);
        assert_eq!(job.shares(by_id), HashMap::from([(3, 0.0..0.75), (1, 0.75..1.0)]));
    }

    #[cfg(unix)]
    #[test]
    fn links_left_out_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("real.txt"), "text").unwrap();
        std::os::unix::fs::symlink("real.txt", folder.join("link.txt")).unwrap();
        let pack = Pack { ids: vec![1], inputs: vec![folder], output: dir.path().join("out.lyra") };
        let job = Job::Encrypt { packs: vec![pack], lock: password() };
        let Outcome::Sealed { done, failed } = job.run(&Arc::default(), None, &mut |_, _| {}, &mut |_, _| false) else { panic!() };
        assert!(failed.is_empty());
        assert_eq!(done[0].files, 1);
        assert_eq!(done[0].skipped.len(), 1);
        assert!(done[0].skipped[0].ends_with("folder/link.txt"));
    }
}
