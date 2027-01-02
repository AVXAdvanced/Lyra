//! Looking for a newer release on GitHub.
//!
//! A release is only offered if it carries a manifest signed with one of
//! the release keys (see `lyra::release`). The manifest says how the update is
//! offered: normally, as important, as a manual download, or not at all.
//! Releases without one, with a signature that doesn't check out, or without
//! a download for this system are passed over for the newest one that can be
//! installed; the Updates page says so.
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

use lyra::release::{self, Importance, Manifest, VerifyError};
use serde::{Deserialize, Serialize};
use ureq::ResponseExt;

use super::i18n::tr;

pub const REPO_URL: &str = "https://github.com/AVXAdvanced/Lyra";
/// The license Lyra is under.
pub const LICENSE_URL: &str = "https://github.com/AVXAdvanced/Lyra/blob/main/LICENSE";
/// The README, shown below the files on the repository page.
pub const README_URL: &str = "https://github.com/AVXAdvanced/Lyra#readme";
/// The README's section on translations and how they're checked.
pub const TRANSLATIONS_URL: &str = "https://github.com/AVXAdvanced/Lyra#translations";
/// The newest releases, newest first (drafts aren't listed without a login).
const RELEASES_API: &str = "https://api.github.com/repos/AVXAdvanced/Lyra/releases?per_page=30";
/// How many releases newer than the running one have their manifest fetched
/// at most, looking past hidden ones and ones for other systems. Manifests are downloads, not API
/// requests, so they don't count against GitHub's hourly limit.
const MAX_CANDIDATES: usize = 10;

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
    // A browser resolves `..` (also written `%2e%2e`), which would lead out of
    // the repository again. Such an address isn't the same once it's parsed.
    let direct = url::Url::parse(url).is_ok_and(|parsed| parsed.as_str() == url);
    if in_repo && plain && direct { url.to_string() } else { releases_url() }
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
    /// An unstable build, says the signed manifest: shown with the orange logo.
    #[serde(default)]
    pub unstable: bool,
}

impl Release {
    /// Only what a tag says; the rest is empty.
    fn bare(version: &str, tag: &str) -> Self {
        Self {
            version: version.to_string(),
            date: String::new(),
            notes: String::new(),
            url: String::new(),
            tag: tag.to_string(),
            prerelease: false,
            importance: Importance::Normal,
            has_download: false,
            unstable: false,
        }
    }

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
    /// The release can't be used; why, and the details for the log.
    Blocked(Problem, String),
    /// Genuine, but in a format from after this Lyra.
    Newer { hidden: bool },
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
        ureq::Error::StatusCode(403 | 429) => tr!("GitHub is receiving too many requests from your network. Try again later."),
        ureq::Error::StatusCode(code) => tr!("GitHub returned an error ({}).", code),
        _ => tr!("GitHub could not be reached. Check your internet connection."),
    }
}

/// Downloads a small file from a release, refusing anything over `limit`.
/// `missing` is what it means if the release doesn't have it.
fn fetch_small(agent: &ureq::Agent, url: &str, limit: u64, missing: Problem) -> Result<Vec<u8>, ManifestError> {
    let mut response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => ManifestError::Blocked(missing, format!("{url} does not exist")),
        e => ManifestError::Network(network_error(e)),
    })?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| ManifestError::Network(tr!("GitHub could not be reached. Check your internet connection.")))
}

/// Downloads a release's manifest and signature and checks them with the
/// release keys built into this Lyra.
pub fn fetch_manifest(agent: &ureq::Agent, tag: &str, version: &str) -> Result<Manifest, ManifestError> {
    let untrusted = || ManifestError::Blocked(Problem::BadSignature, "unusable release tag".into());
    let manifest_url = asset_url(tag, release::MANIFEST_NAME).ok_or_else(untrusted)?;
    let signature_url = asset_url(tag, release::SIGNATURE_NAME).ok_or_else(untrusted)?;
    let manifest = fetch_small(agent, &manifest_url, release::MAX_MANIFEST_BYTES, Problem::NoManifest)?;
    let signature = fetch_small(agent, &signature_url, 4096, Problem::NoSignature)?;
    release::verify(&manifest, &signature, release::PUBLIC_KEYS, version).map_err(manifest_error)
}

fn manifest_error(e: VerifyError) -> ManifestError {
    let problem = match e {
        VerifyError::Newer { hidden } => return ManifestError::Newer { hidden },
        VerifyError::UnknownKey | VerifyError::BadSignature | VerifyError::Mismatch(_) => Problem::BadSignature,
        // it is signed, so it's a mistake rather than a danger
        VerifyError::Invalid(_) => Problem::NoManifest,
    };
    ManifestError::Blocked(problem, e.to_string())
}

/// Asks GitHub for the newest release that's offered to users: newer than
/// `current`, not a pre-release unless `prereleases`, with a valid signed
/// manifest that doesn't hide it. None in `latest` means there's none.
///
/// Newer releases without such a manifest are in `Found::blocked`, and so are
/// those that aren't for this system.
pub fn check(current: &str, prereleases: bool) -> Result<Found, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(CHECK_TIMEOUT))
        .user_agent(concat!("Lyra/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    check_api(&agent, current, prereleases).or_else(|e| {
        // The API's limit is shared by everyone behind the same address
        // (offices, VPNs), so it can be used up through no fault of ours.
        check_latest_page(&agent, current).ok_or(e)
    })
}

/// Finds the newest full release without GitHub's API, as long as it's newer
/// than `current` and not hidden. `None` says nothing about being up to date:
/// this can't look past a hidden release and doesn't know about pre-releases.
fn check_latest_page(agent: &ureq::Agent, current: &str) -> Option<Found> {
    let response = agent.head(LATEST_PAGE).call().ok()?;
    let url = response.get_uri().to_string();
    let tag = url.strip_prefix(REPO_URL)?.strip_prefix("/releases/tag/")?;
    let version = tag.trim_start_matches(['v', 'V']);
    if is_prerelease(version) || !is_newer(version, current) {
        return None;
    }
    let candidate = Candidate {
        // only the API has the date and notes; the next check that reaches it
        // adds them
        release: Release { url: trusted_release_url(&url), ..Release::bare(version, tag) },
        // not known yet: downloading them will tell
        has_manifest: true,
        has_signature: true,
    };
    let found = pick(vec![candidate], |tag, version| fetch_manifest(agent, tag, version)).ok()?;
    (found.latest.is_some() || found.blocked.is_some()).then_some(Found { complete: false, ..found })
}

fn check_api(agent: &ureq::Agent, current: &str, prereleases: bool) -> Result<Found, String> {
    let mut response = match agent.get(RELEASES_API).header("Accept", "application/vnd.github+json").call() {
        Ok(r) => r,
        // GitHub answers 404 when a repository has no releases yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(Found { complete: true, ..Default::default() }),
        Err(e) => return Err(network_error(e)),
    };
    let json: serde_json::Value =
        response.body_mut().read_json().map_err(|_| tr!("The response from GitHub could not be read. Try again later."))?;
    let list = json.as_array().ok_or_else(|| tr!("The response from GitHub could not be read. Try again later."))?;
    pick(candidates(list, current, prereleases), |tag, version| fetch_manifest(agent, tag, version))
}

/// A release that's newer than what's running, before its manifest is read.
struct Candidate {
    release: Release,
    has_manifest: bool,
    has_signature: bool,
}

/// The releases in GitHub's answer that are newer than `current`, newest first.
fn candidates(list: &[serde_json::Value], current: &str, prereleases: bool) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = list
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(true))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = tag.trim_start_matches(['v', 'V']);
            let marked = r["prerelease"].as_bool().unwrap_or(true) || is_prerelease(version);
            if (marked && !prereleases) || !is_newer(version, current) {
                return None;
            }
            // one that's still uploading is listed too, in another state
            let has_asset = |name: &str| {
                r["assets"].as_array().is_some_and(|assets| {
                    assets.iter().any(|a| {
                        a["name"].as_str() == Some(name) && a["state"].as_str().is_none_or(|s| s == "uploaded")
                    })
                })
            };
            Some(Candidate {
                release: Release {
                    date: r["published_at"].as_str().unwrap_or_default().chars().take(10).collect(),
                    notes: r["body"].as_str().unwrap_or_default().trim().to_string(),
                    url: r["html_url"].as_str().map_or_else(releases_url, trusted_release_url),
                    prerelease: marked,
                    ..Release::bare(version, tag)
                },
                has_manifest: has_asset(release::MANIFEST_NAME),
                has_signature: has_asset(release::SIGNATURE_NAME),
            })
        })
        .collect();
    found.sort_by(|a, b| compare(&b.release.version, &a.release.version));
    found
}

/// Goes through `candidates`, newest first, to the first one that can be
/// offered, noting the ones before it that can't be. `fetch` gets a release's
/// signed manifest, by tag and version.
fn pick(
    candidates: Vec<Candidate>,
    mut fetch: impl FnMut(&str, &str) -> Result<Manifest, ManifestError>,
) -> Result<Found, String> {
    let mut found = Found { complete: true, ..Default::default() };
    let mut fetched = 0;
    for Candidate { mut release, has_manifest, has_signature } in candidates {
        let problem = if !has_manifest {
            Problem::NoManifest
        } else if !has_signature {
            Problem::NoSignature
        } else {
            if fetched == MAX_CANDIDATES {
                break;
            }
            fetched += 1;
            match fetch(&release.tag, &release.version) {
                Ok(m) if m.importance == Importance::Hidden => continue,
                Ok(m) if !m.is_for_this_platform() => Problem::OtherSystem,
                Ok(m) => {
                    release.importance = m.importance;
                    release.has_download = m.asset_for_this_platform().is_some();
                    release.unstable = m.is_unstable();
                    found.latest = Some(release);
                    break;
                }
                Err(ManifestError::Newer { hidden: true }) => continue,
                // genuine, but beyond this Lyra: offered like any other
                // release that has to be installed by hand
                Err(ManifestError::Newer { hidden: false }) => {
                    release.importance = Importance::Manual;
                    found.latest = Some(release);
                    break;
                }
                Err(ManifestError::Network(e)) => return Err(e),
                Err(ManifestError::Blocked(problem, why)) => {
                    eprintln!("lyra: cannot offer release {}: {why}", release.tag);
                    problem
                }
            }
        };
        // the newest one, unless an older one is a reason to be careful
        let worse = found.blocked.as_ref().is_none_or(|b| problem.is_serious() && !b.problem.is_serious());
        if worse {
            found.blocked = Some(Blocked { version: shown_version(&release.version), problem });
        }
    }
    Ok(found)
}

/// A version nobody has vouched for, cut down to what versions are made of.
fn shown_version(version: &str) -> String {
    version.chars().filter(|&c| c.is_ascii_alphanumeric() || "-._+".contains(c)).take(32).collect()
}

/// Why a release can't be offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    /// Its manifest is missing or broken; it may still be uploading.
    NoManifest,
    /// Its signature is missing; it may still be uploading.
    NoSignature,
    /// It's not signed with a release key, or not for this release: it may
    /// not be from Lyra's developer at all.
    BadSignature,
    /// There's nothing wrong with it, but it has no download for this system.
    OtherSystem,
    /// It was installed here and didn't start, so the user went back. Only in
    /// records of Lyra up to 0.10.0, which didn't offer it again.
    DidNotStart,
}

impl Problem {
    /// Whether to warn about it, rather than only mention it.
    pub fn is_serious(self) -> bool {
        self == Self::BadSignature
    }
}

/// A release that's newer than the one on offer but can't be offered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    pub version: String,
    pub problem: Problem,
}

/// What a check found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The newest release that can be offered.
    pub latest: Option<Release>,
    /// A newer one that can't.
    pub blocked: Option<Blocked>,
    /// Whether this comes from the whole list of releases. Without GitHub's
    /// API only the newest full release is looked at.
    pub complete: bool,
}

/// How installing a release went wrong before. It's offered all the same, with
/// a warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    None,
    NotInstalled,
    /// It was installed, but didn't start, so the user went back.
    DidNotStart,
}

/// The outcome of the last successful check, kept next to the settings so a
/// restart doesn't mean asking GitHub again.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Record {
    /// Unix time of the last successful check; 0 for never.
    pub checked_at: i64,
    /// What that check found, if it was newer than what was running.
    pub latest: Option<Release>,
    /// A release newer than `latest` that can't be offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Blocked>,
    /// The version the user was last warned not to install, so each one is
    /// only warned about once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warned: Option<String>,
    /// The version that was installed but didn't start here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// The version that last could not be installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_installed: Option<String>,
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
        record.tidy();
        record
    }

    fn tidy(&mut self) {
        let record = self;
        if record.latest.as_ref().is_some_and(|r| !is_newer(&r.version, env!("CARGO_PKG_VERSION"))) {
            record.latest = None;
        }
        if record.blocked.as_ref().is_some_and(|b| !is_newer(&b.version, env!("CARGO_PKG_VERSION"))) {
            record.blocked = None;
        }
        if record.failed.as_ref().is_some_and(|v| !is_newer(v, env!("CARGO_PKG_VERSION"))) {
            record.failed = None;
        }
        if record.not_installed.as_ref().is_some_and(|v| !is_newer(v, env!("CARGO_PKG_VERSION"))) {
            record.not_installed = None;
        }
        // from an older Lyra: it's on offer again, after a new check
        if record.blocked.as_ref().is_some_and(|b| b.problem == Problem::DidNotStart) {
            record.blocked = None;
            record.checked_at = 0;
        }
    }

    /// Saves that `version` was installed, didn't start and has been removed
    /// again. Called while no other Lyra is running.
    pub fn did_not_start(version: &str) {
        let mut record = Self::load();
        record.set_failed(version);
        record.save();
    }

    fn set_failed(&mut self, version: &str) {
        self.failed = Some(version.to_string());
        // The new version may have saved the record, without itself as the
        // latest: look again right away, so it's back on offer.
        self.checked_at = 0;
    }

    /// Saves that `version` could not be installed.
    pub fn was_not_installed(&mut self, version: &str) {
        self.not_installed = Some(version.to_string());
        self.save();
    }

    /// What went wrong with `version` before.
    pub fn failure(&self, version: &str) -> Failure {
        if self.failed.as_deref() == Some(version) {
            Failure::DidNotStart
        } else if self.not_installed.as_deref() == Some(version) {
            Failure::NotInstalled
        } else {
            Failure::None
        }
    }

    /// Pre-releases were turned off: a pre-release found earlier is no
    /// longer on offer, and the next check shouldn't wait.
    pub fn forget_prerelease(&mut self) {
        if self.latest.as_ref().is_some_and(|r| r.prerelease) {
            self.latest = None;
            self.checked_at = 0;
        }
        if self.blocked.as_ref().is_some_and(|b| is_prerelease(&b.version)) {
            self.blocked = None;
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
    pub fn update(&mut self, now: i64, found: Found) {
        let Found { mut latest, mut blocked, complete } = found;
        if !complete {
            // only one release was looked at: keep what's known of the others
            if latest.is_none() {
                latest = self.latest.take_if(|old| blocked.as_ref().is_none_or(|b| b.version != old.version));
            }
            blocked = blocked.or_else(|| self.blocked.take());
        }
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
        self.blocked = blocked.filter(|b| latest.as_ref().is_none_or(|l| is_newer(&b.version, &l.version)));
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
                | Platform | Notes | Size |\n\
                |:--|:--|--:|\n\
                | macOS | `Lyra.dmg`, for Apple silicon and Intel | 24 MiB |\n\
                | Windows | `Lyra.exe`, for Windows 10 or later. Windows may ask for confirmation the first time a new version is opened, because few people have downloaded it yet. | 21 MiB |\n\
                | Linux | [Build from source]({REPO_URL}) | |\n\n\
                **Full Changelog**: {REPO_URL}/compare/{installed}...{version}"
        ),
        version,
        url: format!("{REPO_URL}/releases"),
        tag: String::new(),
        prerelease: false,
        importance,
        has_download: true,
        unstable: false,
    }
}

/// A fake release that can't be offered, newer than [`mock`]'s.
pub fn mock_blocked(problem: Problem) -> Blocked {
    Blocked { version: next_minor(&next_minor(env!("CARGO_PKG_VERSION"))), problem }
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
    use super::{
        Blocked, Candidate, Failure, Failures, Found, ManifestError, Problem, REPO_URL, Record, Release, Trigger, asset_url,
        candidates, is_due, is_newer, manifest_error, pick, releases_url, trusted_release_url,
    };
    use lyra::release::{Asset, Importance, Manifest, VerifyError};

    /// What a check that found `release` gives.
    fn offer(release: super::Release) -> Found {
        Found { complete: !release.date.is_empty(), latest: Some(release), blocked: None }
    }

    /// Asks the real GitHub API once. Not run by default:
    /// `cargo test --bin lyra live_check -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_check() {
        let latest = super::check("0.0.1", false).expect("GitHub answered").latest.expect("there are releases");
        assert!(!latest.version.is_empty() && latest.url.starts_with(super::REPO_URL));
        assert!(latest.importance != lyra::release::Importance::Hidden);
        assert_eq!(super::check(&latest.version, false).unwrap().latest, None);
    }

    /// The way around the API, against the real GitHub:
    /// `cargo test --bin lyra live_latest_page -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn live_latest_page() {
        let agent = super::agent();
        let latest = super::check_latest_page(&agent, "0.0.1").and_then(|f| f.latest).expect("there's a signed release");
        assert_eq!(latest.version, super::check("0.0.1", false).unwrap().latest.unwrap().version);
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

    fn manifest(version: &str, importance: Importance) -> Manifest {
        Manifest { format: 1, app: "lyra".into(), version: version.into(), importance, files: Vec::new() }
    }

    fn candidate(version: &str, has_manifest: bool, has_signature: bool) -> Candidate {
        Candidate { release: Release::bare(version, version), has_manifest, has_signature }
    }

    /// What `pick` settles on: the version on offer, and the blocked one.
    fn picked(
        list: Vec<Candidate>,
        fetch: impl FnMut(&str, &str) -> Result<Manifest, ManifestError>,
    ) -> (Option<String>, Option<(String, Problem)>) {
        let found = pick(list, fetch).unwrap();
        assert!(found.complete);
        (found.latest.map(|r| r.version), found.blocked.map(|b| (b.version, b.problem)))
    }

    #[test]
    fn says_why_the_newest_release_is_blocked() {
        let good = |_: &str, v: &str| Ok(manifest(v, Importance::Normal));
        let older = || candidate("0.9.0", true, true);
        for (manifest, signature, problem) in [
            (false, true, Problem::NoManifest),
            (true, false, Problem::NoSignature),
            (false, false, Problem::NoManifest),
        ] {
            let list = vec![candidate("0.9.1", manifest, signature), older()];
            // the newest one that can be verified is still on offer
            assert_eq!(picked(list, good), (Some("0.9.0".into()), Some(("0.9.1".into(), problem))));
        }
        assert_eq!(picked(vec![candidate("0.9.1", false, true)], good).0, None);
        assert_eq!(picked(vec![older()], good), (Some("0.9.0".into()), None));

        let forged = |_: &str, v: &str| match v {
            "0.9.1" => Err(manifest_error(VerifyError::UnknownKey)),
            v => Ok(manifest(v, Importance::Normal)),
        };
        let expected = (Some("0.9.0".into()), Some(("0.9.1".into(), Problem::BadSignature)));
        assert_eq!(picked(vec![candidate("0.9.1", true, true), older()], forged), expected);
        // a newer one that's only unfinished doesn't cover up the forged one
        let list = vec![candidate("0.9.2", true, false), candidate("0.9.1", true, true), older()];
        assert_eq!(picked(list, forged), expected);
    }

    #[test]
    fn knows_an_unstable_release() {
        for unstable in [false, true] {
            let fetch = |_: &str, v: &str| {
                let mut m = manifest(v, Importance::Normal);
                m.files = lyra::release::downloads(v)
                    .map(|(platform, name)| Asset { platform: platform.into(), name, size: 1, sha256: String::new(), unstable })
                    .into();
                Ok(m)
            };
            // on a system without releases there's nothing to offer
            if let Some(release) = pick(vec![candidate("0.12.0", true, true)], fetch).unwrap().latest {
                assert_eq!(release.unstable, unstable);
            }
        }
    }

    #[test]
    fn newer_format_is_offered_like_a_manual_release() {
        let fetch = |hidden| move |_: &str, _: &str| Err(manifest_error(VerifyError::Newer { hidden }));
        let found = pick(vec![candidate("0.9.0", true, true)], fetch(false)).unwrap();
        let release = found.latest.unwrap();
        assert_eq!((release.importance, release.installable()), (Importance::Manual, false));
        assert_eq!(found.blocked, None);
        assert_eq!(picked(vec![candidate("0.9.0", true, true)], fetch(true)), (None, None));
    }

    #[test]
    fn hidden_releases_and_lost_connections_block_nothing() {
        let hidden = |_: &str, v: &str| Ok(manifest(v, Importance::Hidden));
        assert_eq!(picked(vec![candidate("0.9.0", true, true)], hidden), (None, None));
        let offline = |_: &str, _: &str| Err(ManifestError::Network("offline".into()));
        assert_eq!(pick(vec![candidate("0.9.0", true, true)], offline), Err("offline".into()));
    }

    /// A release for other systems is passed over like one that can't be
    /// verified, whether or not there's an older one to offer instead.
    #[test]
    fn passes_over_releases_for_other_systems() {
        let fetch = |_: &str, v: &str| {
            let mut m = manifest(v, Importance::Normal);
            let platform = if v == "0.9.1" { "amiga" } else { lyra::release::platform().unwrap_or("none") };
            m.files.push(Asset { platform: platform.into(), name: "x".into(), size: 1, sha256: String::new(), unstable: false });
            Ok(m)
        };
        let other = Some(("0.9.1".into(), Problem::OtherSystem));
        assert_eq!(picked(vec![candidate("0.9.1", true, true)], fetch), (None, other.clone()));
        if lyra::release::platform().is_some() {
            let list = vec![candidate("0.9.1", true, true), candidate("0.9.0", true, true)];
            assert_eq!(picked(list, fetch), (Some("0.9.0".into()), other));
        }
        assert!(!Problem::OtherSystem.is_serious());
    }

    #[test]
    fn a_version_that_failed_is_still_offered() {
        let newer = super::mock(Importance::Normal);
        let mut record = Record::default();
        record.update(5, offer(newer.clone()));
        assert_eq!(record.failure(&newer.version), Failure::None);

        record.not_installed = Some(newer.version.clone());
        assert_eq!(record.failure(&newer.version), Failure::NotInstalled);
        // it was installed after all, but didn't start: that says more
        record.set_failed(&newer.version);
        assert_eq!(record.failure(&newer.version), Failure::DidNotStart);
        assert_eq!((record.latest.as_ref(), record.checked_at), (Some(&newer), 0));

        // a later check and a restart don't forget it, and others aren't affected
        record.update(6, offer(newer.clone()));
        record.tidy();
        assert_eq!(record.latest.as_ref(), Some(&newer));
        assert_eq!(record.failure(&newer.version), Failure::DidNotStart);
        assert_eq!(record.failure("99.0.0"), Failure::None);

        // it's running now, so it works
        let mut record = Record {
            failed: Some(env!("CARGO_PKG_VERSION").into()),
            not_installed: Some(env!("CARGO_PKG_VERSION").into()),
            ..Default::default()
        };
        record.tidy();
        assert_eq!((record.failed, record.not_installed), (None, None));
    }

    /// Lyra up to 0.10.0 blocked such a version.
    #[test]
    fn a_version_an_older_lyra_blocked_is_offered_again() {
        let json = r#"{"checked_at":5,"latest":null,"blocked":{"version":"99.0.0","problem":"did-not-start"},"failed":"99.0.0"}"#;
        let mut record: Record = serde_json::from_str(json).unwrap();
        record.tidy();
        assert_eq!((record.blocked.as_ref(), record.checked_at), (None, 0));
        assert_eq!(record.failure("99.0.0"), Failure::DidNotStart);
    }

    #[test]
    fn sorts_manifest_errors() {
        let problem = |e| match manifest_error(e) {
            ManifestError::Blocked(p, _) => p,
            other => panic!("{other:?}"),
        };
        for e in [VerifyError::UnknownKey, VerifyError::BadSignature, VerifyError::Mismatch("")] {
            assert_eq!(problem(e), Problem::BadSignature);
        }
        assert_eq!(problem(VerifyError::Invalid("")), Problem::NoManifest);
    }

    #[test]
    fn reads_githubs_list() {
        let asset = |name: &str, state: &str| serde_json::json!({ "name": name, "state": state });
        let release = |tag: &str, prerelease: bool, assets: Vec<serde_json::Value>| {
            serde_json::json!({ "tag_name": tag, "draft": false, "prerelease": prerelease, "assets": assets })
        };
        let list = [
            release("0.8.0", false, vec![]),
            release("0.9.0", false, vec![asset("lyra-update.json", "uploaded"), asset("lyra-update.json.sig", "uploaded")]),
            release("v0.9.1", false, vec![asset("lyra-update.json", "uploaded"), asset("lyra-update.json.sig", "starter")]),
            release("0.10.0-beta.1", true, vec![]),
        ];
        let read = |prereleases| -> Vec<(String, bool, bool)> {
            let found = candidates(&list, "0.8.0", prereleases);
            found.into_iter().map(|c| (c.release.version, c.has_manifest, c.has_signature)).collect()
        };
        // a file that's still uploading isn't there yet
        assert_eq!(read(false), [("0.9.1".into(), true, false), ("0.9.0".into(), true, true)]);
        assert_eq!(read(true)[0], ("0.10.0-beta.1".into(), false, false));
    }

    #[test]
    fn shown_versions_are_plain() {
        assert_eq!(super::shown_version("0.9.1"), "0.9.1");
        assert_eq!(super::shown_version("9.9 call\u{202e} <b>now</b>"), "9.9callbnowb");
        assert_eq!(super::shown_version(&"9".repeat(500)).len(), 32);
    }

    #[test]
    fn remembers_blocked_releases() {
        let release = |v: &str| Release { version: v.into(), ..super::mock(Importance::Normal) };
        let blocked = |v: &str| Some(Blocked { version: v.into(), problem: Problem::BadSignature });
        let state = |r: &Record| (r.latest.as_ref().map(|l| l.version.clone()), r.blocked.as_ref().map(|b| b.version.clone()));
        let mut record = Record::default();
        record.update(1, Found { latest: Some(release("0.9.0")), blocked: blocked("0.9.1"), complete: true });
        assert_eq!(state(&record), (Some("0.9.0".into()), Some("0.9.1".into())));
        // saved and read back; files from before this still load
        let json = serde_json::to_vec(&record).unwrap();
        assert_eq!(state(&serde_json::from_slice(&json).unwrap()), state(&record));
        assert_eq!(serde_json::from_str::<Record>(r#"{"checked_at": 5, "latest": null}"#).unwrap().blocked, None);

        // without the API only 0.9.1 is seen: 0.9.0 is still on offer
        record.update(2, Found { latest: None, blocked: blocked("0.9.1"), complete: false });
        assert_eq!(state(&record), (Some("0.9.0".into()), Some("0.9.1".into())));
        // unless it's the one that turned out to be bad
        record.update(3, Found { latest: None, blocked: blocked("0.9.0"), complete: false });
        assert_eq!(state(&record), (None, Some("0.9.0".into())));
        // fixed since, or taken down
        record.update(4, offer(release("0.9.0")));
        assert_eq!(state(&record), (Some("0.9.0".into()), None));
        record.update(5, Found { complete: true, ..Default::default() });
        assert_eq!(state(&record), (None, None));
    }

    #[test]
    fn keeps_newer_prerelease_when_found_without_the_api() {
        let full = super::mock(lyra::release::Importance::Normal);
        let beta = super::Release { version: "0.9.0-beta.1".into(), prerelease: true, ..full.clone() };
        let bare = super::Release { version: "0.8.1".into(), date: String::new(), notes: String::new(), ..full.clone() };
        let mut record = Record::default();
        record.update(1, offer(beta.clone()));
        record.update(2, offer(bare.clone()));
        assert_eq!((record.checked_at, record.latest.as_ref()), (2, Some(&beta)));
        // the finished version replaces its own beta
        let finished = super::Release { version: "0.9.0".into(), ..bare };
        record.update(3, offer(finished.clone()));
        assert_eq!(record.latest, Some(finished));
        // the API's answer always counts, even if it's older
        let older = super::Release { version: "0.8.1".into(), date: "2026-01-01".into(), ..full };
        record.update(4, offer(older.clone()));
        assert_eq!(record.latest, Some(older));
    }

    #[test]
    fn keeps_notes_when_found_without_the_api() {
        let full = super::mock(lyra::release::Importance::Normal);
        let bare = super::Release { date: String::new(), notes: String::new(), ..full.clone() };
        let mut record = Record::default();
        record.update(1, offer(full.clone()));
        record.update(2, offer(bare.clone()));
        assert_eq!((record.checked_at, record.latest.as_ref()), (2, Some(&full)));
        let newer = super::Release { version: "99.0.0".into(), ..bare };
        record.update(3, offer(newer.clone()));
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

    /// Lyra up to 0.10.0 also saved which release had been `seen`.
    #[test]
    fn older_records_still_load() {
        for json in [r#"{"checked_at":5,"latest":null}"#, r#"{"checked_at":5,"latest":null,"seen":"0.4.0"}"#] {
            let old: Record = serde_json::from_str(json).unwrap();
            assert_eq!((old.checked_at, old.latest, old.blocked), (5, None, None));
        }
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
            "https://github.com/AVXAdvanced/Lyra/../../evil/repo/releases",
            "https://github.com/AVXAdvanced/Lyra/%2e%2E/.%2e/evil/repo",
            "https://github.com/AVXAdvanced/Lyra/..",
        ] {
            let url = trusted_release_url(bad);
            assert_eq!(url, releases_url(), "{bad}");
        }
    }
}
