//! Looking for a newer release on GitHub.
//!
//! A release is only offered if it carries a manifest signed with one of
//! the release keys (see `lyra::release`). The manifest says how the update is
//! offered: normally, as important, as a manual download, or not at all.
//! Releases without one, or with a signature that doesn't check out, are
//! skipped as if they didn't exist.
//!
//! Checks are cheap but not free (GitHub allows 60 unauthenticated requests
//! an hour per address), so automatic ones are spaced out by [`is_due`]. It
//! goes by the wall clock and is asked often (at startup, on opening the
//! Updates page, every [`TICK`] and whenever the window gets focus), so time
//! spent asleep counts and a check that's due never waits long. When GitHub's
//! API refuses to answer, [`check`] finds the newest release without it.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use lyra::release::{self, Importance, Manifest};
use serde::{Deserialize, Serialize};
use ureq::ResponseExt;

use super::i18n::tr;

pub const REPO_URL: &str = "https://github.com/AVXAdvanced/Lyra";
/// The README, shown below the files on the repository page.
pub const README_URL: &str = "https://github.com/AVXAdvanced/Lyra#readme";
/// The README's section on translations and how they're checked.
pub const TRANSLATIONS_URL: &str = "https://github.com/AVXAdvanced/Lyra#translations";
/// The newest releases, newest first (drafts aren't listed without a login).
const RELEASES_API: &str = "https://api.github.com/repos/AVXAdvanced/Lyra/releases?per_page=30";
/// How many releases newer than the running one have their manifest fetched
/// at most, looking past hidden ones. Manifests are downloads, not API
/// requests, so they don't count against GitHub's hourly limit.
const MAX_CANDIDATES: usize = 5;

/// Redirects to the page of the newest release that isn't a pre-release.
/// Not part of the API, so its hourly limit doesn't apply.
const LATEST_PAGE: &str = "https://github.com/AVXAdvanced/Lyra/releases/latest";

/// How often Lyra, while open, asks [`is_due`]. That's only a comparison;
/// nothing goes to GitHub unless a check is due.
pub const TICK: Duration = Duration::from_secs(60);

/// How long a successful check is trusted while Lyra is open.
const BACKGROUND_EVERY_SECS: i64 = 60 * 60;
/// The same at startup and on opening the Updates page. Only there so that
/// reopening either over and over doesn't use up GitHub's hourly limit.
const OPENED_EVERY_SECS: i64 = 5 * 60;
/// How long to wait after the first, second… failure in a row; the last one
/// repeats. Short at first: right after waking up, the network isn't there yet.
const RETRY_AFTER_SECS: [i64; 4] = [60, 5 * 60, 15 * 60, 60 * 60];
/// No single request of a check may take longer than this, so a check always
/// ends and the next one can run.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// What an automatic check is prompted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Lyra started, or the Updates page was opened.
    Opened,
    /// Time passed, or the window got focus.
    Background,
}

/// Failed checks since the last successful one, this session.
#[derive(Debug, Clone, Copy, Default)]
pub struct Failures {
    count: usize,
    last_at: i64,
}

impl Failures {
    pub fn add(&mut self, now: i64) {
        self.count += 1;
        self.last_at = now;
    }
}

/// Whether an automatic check should go out now. `checked_at` is the last
/// successful one (0 for never).
pub fn is_due(trigger: Trigger, now: i64, checked_at: i64, failures: Failures) -> bool {
    // a time in the future means the clock was set back: don't trust it
    let within = |since: i64, secs: i64| (0..secs).contains(&(now - since));
    let (every, max_wait) = match trigger {
        Trigger::Opened => (OPENED_EVERY_SECS, RETRY_AFTER_SECS[0]),
        Trigger::Background => (BACKGROUND_EVERY_SECS, i64::MAX),
    };
    let backing_off = failures.count > 0 && {
        let wait = RETRY_AFTER_SECS[(failures.count - 1).min(RETRY_AFTER_SECS.len() - 1)];
        within(failures.last_at, wait.min(max_wait))
    };
    !within(checked_at, every) && !backing_off
}

pub fn releases_url() -> String {
    format!("{REPO_URL}/releases")
}

/// `url` if it's a page in Lyra's repository, otherwise the releases page.
/// The download link comes from GitHub's answer and is cached on disk, and it
/// is handed to the system to open, so nothing else (`file:` URLs, other
/// sites, app schemes) gets through.
pub fn trusted_release_url(url: &str) -> String {
    let in_repo = url.strip_prefix(REPO_URL).is_some_and(|rest| rest.starts_with('/'));
    // what release page URLs are made of; no quotes, `&`, `^`, spaces…
    let plain = url.chars().all(|c| c.is_ascii_alphanumeric() || "-._~/:%#+".contains(c));
    if in_repo && plain { url.to_string() } else { releases_url() }
}

/// The release page of the version that's running.
pub fn installed_release_url() -> String {
    format!("{REPO_URL}/releases/tag/{}", env!("CARGO_PKG_VERSION"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// Without a leading `v`, e.g. `0.2.0`.
    pub version: String,
    /// `YYYY-MM-DD`, or empty if GitHub didn't say.
    pub date: String,
    /// Release notes as written on GitHub.
    pub notes: String,
    /// Page to download it from.
    pub url: String,
    /// The release's tag, which its files are downloaded under.
    #[serde(default)]
    pub tag: String,
    /// Marked as a pre-release on GitHub.
    #[serde(default)]
    pub prerelease: bool,
    /// From the signed manifest. The copy saved on disk is only used for
    /// display: installing fetches and checks the manifest again.
    #[serde(default)]
    pub importance: Importance,
    /// The signed manifest has a download for this platform.
    #[serde(default)]
    pub has_download: bool,
}

impl Release {
    /// Whether Lyra may install it by itself, as far as the release goes
    /// (see also `install::supported`).
    pub fn installable(&self) -> bool {
        self.importance.installable() && self.has_download
    }
}

/// The URL of a file in a release. Built here, from the tag and a checked
/// name, rather than taken from GitHub's answer.
pub fn asset_url(tag: &str, name: &str) -> Option<String> {
    (release::is_safe_asset_name(tag) && release::is_safe_asset_name(name))
        .then(|| format!("{REPO_URL}/releases/download/{tag}/{name}"))
}

/// Why a manifest couldn't be used.
#[derive(Debug)]
pub enum ManifestError {
    /// Couldn't download it; a sentence for the UI.
    Network(String),
    /// Downloaded, but not signed with a release key, or not for this release.
    Untrusted(String),
}

/// One agent for all requests: timeouts so a stalled connection fails
/// rather than hanging forever.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(std::time::Duration::from_secs(60)))
        .user_agent(concat!("Lyra/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn network_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(403 | 429) => tr!("GitHub is getting too many requests from your network. Try again later."),
        ureq::Error::StatusCode(code) => tr!("GitHub returned an error ({}).", code),
        _ => tr!("Couldn't reach GitHub. Check your internet connection."),
    }
}

/// Downloads a small file from a release, refusing anything over `limit`.
fn fetch_small(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, ManifestError> {
    let mut response = agent.get(url).call().map_err(|e| ManifestError::Network(network_error(e)))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| ManifestError::Network(tr!("Couldn't reach GitHub. Check your internet connection.")))
}

/// Downloads a release's manifest and signature and checks them with the
/// release keys built into this Lyra.
pub fn fetch_manifest(agent: &ureq::Agent, tag: &str, version: &str) -> Result<Manifest, ManifestError> {
    let untrusted = || ManifestError::Untrusted("unusable release tag".into());
    let manifest_url = asset_url(tag, release::MANIFEST_NAME).ok_or_else(untrusted)?;
    let signature_url = asset_url(tag, release::SIGNATURE_NAME).ok_or_else(untrusted)?;
    let manifest = fetch_small(agent, &manifest_url, release::MAX_MANIFEST_BYTES)?;
    let signature = fetch_small(agent, &signature_url, 4096)?;
    release::verify(&manifest, &signature, release::PUBLIC_KEYS, version)
        .map_err(|e| ManifestError::Untrusted(e.to_string()))
}

/// Asks GitHub for the newest release that's offered to users: newer than
/// `current`, not a pre-release unless `prereleases`, with a valid signed
/// manifest that doesn't hide it. `Ok(None)` means `current` is up to date.
pub fn check(current: &str, prereleases: bool) -> Result<Option<Release>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(CHECK_TIMEOUT))
        .user_agent(concat!("Lyra/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    check_api(&agent, current, prereleases).or_else(|e| {
        // The API's limit is shared by everyone behind the same address
        // (offices, VPNs), so it can be used up through no fault of ours.
        match check_latest_page(&agent, current) {
            Some(release) => Ok(Some(release)),
            None => Err(e),
        }
    })
}

/// Finds the newest full release without GitHub's API, as long as it's newer
/// than `current` and on offer. `None` says nothing about being up to date:
/// this can't look past a hidden release and doesn't know about pre-releases.
fn check_latest_page(agent: &ureq::Agent, current: &str) -> Option<Release> {
    let response = agent.head(LATEST_PAGE).call().ok()?;
    let url = response.get_uri().to_string();
    let tag = url.strip_prefix(REPO_URL)?.strip_prefix("/releases/tag/")?;
    let version = tag.trim_start_matches(['v', 'V']);
    if is_prerelease(version) || !is_newer(version, current) {
        return None;
    }
    let manifest = fetch_manifest(agent, tag, version).ok()?;
    (manifest.importance != Importance::Hidden).then(|| Release {
        version: version.to_string(),
        // only the API has these; the next check that reaches it adds them
        date: String::new(),
        notes: String::new(),
        url: trusted_release_url(&url),
        tag: tag.to_string(),
        prerelease: false,
        importance: manifest.importance,
        has_download: manifest.asset_for_this_platform().is_some(),
    })
}

fn check_api(agent: &ureq::Agent, current: &str, prereleases: bool) -> Result<Option<Release>, String> {
    let mut response = match agent.get(RELEASES_API).header("Accept", "application/vnd.github+json").call() {
        Ok(r) => r,
        // GitHub answers 404 when a repository has no releases yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(network_error(e)),
    };
    let json: serde_json::Value =
        response.body_mut().read_json().map_err(|_| tr!("Lyra couldn't read GitHub's answer. Try again later."))?;
    let list = json.as_array().ok_or_else(|| tr!("Lyra couldn't read GitHub's answer. Try again later."))?;

    let mut candidates: Vec<(String, &serde_json::Value)> = list
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(true))
        .filter_map(|r| Some((r["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_string(), r)))
        .filter(|(version, r)| prereleases || !(r["prerelease"].as_bool().unwrap_or(true) || is_prerelease(version)))
        .filter(|(version, _)| is_newer(version, current))
        .collect();
    candidates.sort_by(|a, b| compare(&b.0, &a.0));

    for (version, r) in candidates.into_iter().take(MAX_CANDIDATES) {
        let tag = r["tag_name"].as_str().unwrap_or_default();
        let has_asset = |name: &str| {
            r["assets"].as_array().is_some_and(|a| a.iter().any(|asset| asset["name"].as_str() == Some(name)))
        };
        if !has_asset(release::MANIFEST_NAME) || !has_asset(release::SIGNATURE_NAME) {
            continue;
        }
        let manifest = match fetch_manifest(agent, tag, &version) {
            Ok(m) => m,
            Err(ManifestError::Network(e)) => return Err(e),
            Err(ManifestError::Untrusted(why)) => {
                eprintln!("lyra: skipping release {tag}: {why}");
                continue;
            }
        };
        if manifest.importance == Importance::Hidden {
            continue;
        }
        return Ok(Some(Release {
            date: r["published_at"].as_str().unwrap_or_default().chars().take(10).collect(),
            notes: r["body"].as_str().unwrap_or_default().trim().to_string(),
            url: r["html_url"].as_str().map_or_else(releases_url, trusted_release_url),
            tag: tag.to_string(),
            prerelease: r["prerelease"].as_bool().unwrap_or(false) || is_prerelease(&version),
            importance: manifest.importance,
            has_download: manifest.asset_for_this_platform().is_some(),
            version,
        }));
    }
    Ok(None)
}

/// The outcome of the last successful check, kept next to the settings so a
/// restart doesn't mean asking GitHub again.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Record {
    /// Unix time of the last successful check; 0 for never.
    pub checked_at: i64,
    /// What that check found, if it was newer than what was running.
    pub latest: Option<Release>,
    /// The newest version the user has looked at on the Updates page. The
    /// badge shows a dot for a release that's newer than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
}

impl Record {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("lyra").join("updates.json"))
    }

    /// The saved record, minus a "new" release that's no longer newer than
    /// what's running (the user has updated since).
    pub fn load() -> Self {
        let mut record: Self = Self::path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if record.latest.as_ref().is_some_and(|r| !is_newer(&r.version, env!("CARGO_PKG_VERSION"))) {
            record.latest = None;
        }
        record
    }

    /// Pre-releases were turned off: a pre-release found earlier is no
    /// longer on offer, and the next check shouldn't wait.
    pub fn forget_prerelease(&mut self) {
        if self.latest.as_ref().is_some_and(|r| r.prerelease) {
            self.latest = None;
            self.checked_at = 0;
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    /// Takes in a successful check's result.
    pub fn update(&mut self, now: i64, mut latest: Option<Release>) {
        // Found without the API (no date): keep the notes an earlier check got,
        // or its whole release if that's newer, as a pre-release can be.
        if let (Some(new), Some(old)) = (&mut latest, &self.latest)
            && new.date.is_empty()
        {
            if new.version == old.version {
                new.date = old.date.clone();
                new.notes = old.notes.clone();
            } else if is_newer(&old.version, &new.version) {
                *new = old.clone();
            }
        }
        self.checked_at = now;
        self.latest = latest;
    }
}

/// A fake release so the update UI can be reviewed without a real one.
pub fn mock(importance: Importance) -> Release {
    let installed = env!("CARGO_PKG_VERSION");
    let version = next_minor(installed);
    Release {
        date: "2026-12-01".into(),
        // written like real GitHub release notes, Markdown and all
        notes: format!(
            "## What's new\n\
                - **Drop anywhere:** packages can now be opened by dropping them anywhere in the window.\n\
                - Faster encryption for folders with *many* small files.\n\n\
                ### Fixes\n\
                - Fixed the staged list losing its scroll position.\n\
                - `settings.conf` is no longer rewritten when nothing changed.\n\n\
                > Packages made with earlier versions open as before.\n\n\
                **Full Changelog**: {REPO_URL}/compare/{installed}...{version}"
        ),
        version,
        url: format!("{REPO_URL}/releases"),
        tag: String::new(),
        prerelease: false,
        importance,
        has_download: true,
    }
}

/// `0.2.100` -> `0.3.0`, so the mock is always newer than what's installed.
fn next_minor(v: &str) -> String {
    let (major, minor, _) = core(v);
    format!("{major}.{}.0", minor + 1)
}

/// A version with a suffix, such as `0.5.0-beta.1`. The version is part of
/// the signed manifest, so unlike GitHub's pre-release tick, which anyone
/// with access to the repository can change, it can't be altered to slip a
/// test version to people who didn't ask for one.
pub fn is_prerelease(version: &str) -> bool {
    version.split('+').next().unwrap_or_default().contains('-')
}

/// Whether `candidate` comes after `current`. Versions are compared as in
/// semantic versioning: `major.minor.patch`, then a pre-release comes before
/// its release (`0.5.0-beta.2` < `0.5.0-rc.1` < `0.5.0`). Anything after `+`
/// is ignored.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare(candidate, current) == std::cmp::Ordering::Greater
}

fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.split('+').next().unwrap_or_default(), b.split('+').next().unwrap_or_default());
    let pre = |v: &str| v.split_once('-').map(|(_, p)| p.to_string());
    core(a).cmp(&core(b)).then_with(|| match (pre(a), pre(b)) {
        (None, None) => Ordering::Equal,
        // a release comes after its pre-releases
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => {
            let ident = |s: &str| match s.parse::<u64>() {
                Ok(n) => (0, n, String::new()),
                Err(_) => (1, 0, s.to_string()),
            };
            // numbers before words; a shorter list first when the rest agrees
            x.split('.').map(ident).cmp(y.split('.').map(ident))
        }
    })
}

/// `major.minor.patch`, missing parts as 0, ignoring any suffix.
fn core(v: &str) -> (u64, u64, u64) {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let mut out = [0; 3];
    for (slot, part) in out.iter_mut().zip(core.split('.')) {
        *slot = part.trim().parse().unwrap_or(0);
    }
    (out[0], out[1], out[2])
}

#[cfg(test)]
mod tests {
    use super::{Failures, REPO_URL, Record, Trigger, asset_url, is_due, is_newer, releases_url, trusted_release_url};

    /// Asks the real GitHub API once. Not run by default:
    /// `cargo test --bin lyra live_check -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_check() {
        let latest = super::check("0.0.1", false).expect("GitHub answered").expect("there are releases");
        assert!(!latest.version.is_empty() && latest.url.starts_with(super::REPO_URL));
        assert!(latest.importance != lyra::release::Importance::Hidden);
        assert_eq!(super::check(&latest.version, false), Ok(None));
    }

    /// The way around the API, against the real GitHub:
    /// `cargo test --bin lyra live_latest_page -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_latest_page() {
        let agent = super::agent();
        let latest = super::check_latest_page(&agent, "0.0.1").expect("there's a signed release");
        assert_eq!(latest.version, super::check("0.0.1", false).unwrap().unwrap().version);
        assert_eq!(super::check_latest_page(&agent, &latest.version), None);
    }

    #[test]
    fn checks_when_due() {
        use Trigger::{Background, Opened};
        let now = 1_000_000;
        let none = Failures::default();
        assert!(is_due(Opened, now, 0, none) && is_due(Background, now, 0, none));
        // a restart looks again long before the hourly check would
        assert!(!is_due(Opened, now, now - 60, none));
        assert!(is_due(Opened, now, now - 5 * 60, none));
        assert!(!is_due(Background, now, now - 59 * 60, none));
        assert!(is_due(Background, now, now - 60 * 60, none));
        // the clock was set back since
        assert!(is_due(Background, now, now + 9999, none));
    }

    #[test]
    fn backs_off_after_failures() {
        use Trigger::{Background, Opened};
        let now = 1_000_000;
        let mut failures = Failures::default();
        for wait in [60, 5 * 60, 15 * 60, 60 * 60, 60 * 60] {
            failures.add(now);
            assert!(!is_due(Background, now + wait - 1, 0, failures));
            assert!(is_due(Background, now + wait, 0, failures));
            assert!(!is_due(Opened, now + 59, 0, failures));
            assert!(is_due(Opened, now + 60, 0, failures));
        }
    }

    #[test]
    fn keeps_newer_prerelease_when_found_without_the_api() {
        let full = super::mock(lyra::release::Importance::Normal);
        let beta = super::Release { version: "0.9.0-beta.1".into(), prerelease: true, ..full.clone() };
        let bare = super::Release { version: "0.8.1".into(), date: String::new(), notes: String::new(), ..full.clone() };
        let mut record = Record::default();
        record.update(1, Some(beta.clone()));
        record.update(2, Some(bare.clone()));
        assert_eq!((record.checked_at, record.latest.as_ref()), (2, Some(&beta)));
        // the finished version replaces its own beta
        let finished = super::Release { version: "0.9.0".into(), ..bare };
        record.update(3, Some(finished.clone()));
        assert_eq!(record.latest, Some(finished));
        // the API's answer always counts, even if it's older
        let older = super::Release { version: "0.8.1".into(), date: "2026-01-01".into(), ..full };
        record.update(4, Some(older.clone()));
        assert_eq!(record.latest, Some(older));
    }

    #[test]
    fn keeps_notes_when_found_without_the_api() {
        let full = super::mock(lyra::release::Importance::Normal);
        let bare = super::Release { date: String::new(), notes: String::new(), ..full.clone() };
        let mut record = Record::default();
        record.update(1, Some(full.clone()));
        record.update(2, Some(bare.clone()));
        assert_eq!((record.checked_at, record.latest.as_ref()), (2, Some(&full)));
        let newer = super::Release { version: "99.0.0".into(), ..bare };
        record.update(3, Some(newer.clone()));
        assert_eq!(record.latest, Some(newer));
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
        // pre-releases
        assert!(is_newer("0.1.0", "0.1.0-beta"));
        assert!(is_newer("0.5.0-beta.1", "0.4.2"));
        assert!(is_newer("0.5.0-beta.2", "0.5.0-beta.1"));
        assert!(is_newer("0.5.0-beta.10", "0.5.0-beta.2"));
        assert!(is_newer("0.5.0-rc.1", "0.5.0-beta.9"));
        assert!(is_newer("0.5.0-beta.1", "0.5.0-beta"));
        assert!(!is_newer("0.5.0-beta.1", "0.5.0-beta.1"));
        assert!(!is_newer("0.5.0+build.2", "0.5.0+build.1"));
        assert!(super::is_prerelease("0.5.0-beta.1"));
        assert!(!super::is_prerelease("0.5.0"));
        assert!(!super::is_prerelease("0.5.0+build-7"));
    }

    /// Records saved before the notification dot existed have no `seen`.
    #[test]
    fn older_records_still_load() {
        let old: Record = serde_json::from_str(r#"{"checked_at":5,"latest":null}"#).unwrap();
        assert_eq!((old.checked_at, old.seen), (5, None));
        let json = serde_json::to_string(&Record { seen: Some("0.4.0".into()), ..old }).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap().seen.as_deref(), Some("0.4.0"));
    }

    #[test]
    fn asset_urls() {
        assert_eq!(
            asset_url("0.5.0", "lyra-update.json").as_deref(),
            Some("https://github.com/AVXAdvanced/Lyra/releases/download/0.5.0/lyra-update.json")
        );
        assert_eq!(asset_url("../x", "lyra-update.json"), None);
        assert_eq!(asset_url("0.5.0", "a/b"), None);
    }

    /// Records saved before importance existed load as normal releases that
    /// can't be installed until checked again.
    #[test]
    fn older_releases_still_load() {
        let r: super::Release =
            serde_json::from_str(r#"{"version":"0.5.0","date":"","notes":"","url":""}"#).unwrap();
        assert_eq!(r.importance, lyra::release::Importance::Normal);
        assert!(!r.installable());
    }

    #[test]
    fn only_repository_pages_are_opened() {
        let ok = format!("{REPO_URL}/releases/tag/v0.4.0");
        assert_eq!(trusted_release_url(&ok), ok);
        for bad in [
            "file:///Applications/Calculator.app",
            "https://github.com/AVXAdvanced/Lyra.evil.com/x",
            "https://github.com/AVXAdvanced/LyraFake/releases",
            "https://evil.example/https://github.com/AVXAdvanced/Lyra/",
            "https://github.com/AVXAdvanced/Lyra/releases&calc.exe",
            "https://github.com/AVXAdvanced/Lyra/a b",
        ] {
            let url = trusted_release_url(bad);
            assert_eq!(url, releases_url(), "{bad}");
        }
    }
}
