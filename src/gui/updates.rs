//! Looking for a newer release on GitHub.

pub const REPO_URL: &str = "https://github.com/AVXAdvanced/Lyra";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/AVXAdvanced/Lyra/releases/latest";

/// The check works, but stays switched off in the UI until releases are
/// published. Flip this to enable the "Check now" button and automatic checks.
pub const CHECKS_ENABLED: bool = false;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Without a leading `v`, e.g. `0.2.0`.
    pub version: String,
    /// `YYYY-MM-DD`, or empty if GitHub didn't say.
    pub date: String,
    /// Release notes as written on GitHub.
    pub notes: String,
    /// Page to download it from.
    pub url: String,
}

/// Asks GitHub for the latest release. `Ok(None)` means `current` is up to date
/// (or nothing has been released yet).
pub fn check(current: &str) -> Result<Option<Release>, String> {
    let response = ureq::get(LATEST_RELEASE_API)
        .header("User-Agent", concat!("Lyra/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call();
    let mut response = match response {
        Ok(r) => r,
        // GitHub answers 404 when a repository has no releases yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(format!("Couldn't reach GitHub ({e}).")),
    };
    let json: serde_json::Value =
        response.body_mut().read_json().map_err(|_| "GitHub sent an unexpected reply.".to_string())?;

    let tag = json["tag_name"].as_str().ok_or("GitHub sent an unexpected reply.")?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if !is_newer(&version, current) {
        return Ok(None);
    }
    Ok(Some(Release {
        version,
        date: json["published_at"].as_str().unwrap_or_default().chars().take(10).collect(),
        notes: json["body"].as_str().unwrap_or_default().trim().to_string(),
        url: json["html_url"].as_str().map_or_else(|| format!("{REPO_URL}/releases"), str::to_string),
    }))
}

/// A fake release so the update UI can be reviewed without a real one.
pub fn mock() -> Release {
    Release {
        version: next_minor(env!("CARGO_PKG_VERSION")),
        date: "2026-12-01".into(),
        notes: "Packages can now be opened by dropping them anywhere in the window.\n\
                Faster encryption for folders with many small files.\n\
                Fixed the staged list losing its scroll position."
            .into(),
        url: format!("{REPO_URL}/releases"),
    }
}

/// `0.2.100` -> `0.3.0`, so the mock is always newer than what's installed.
fn next_minor(v: &str) -> String {
    let [major, minor, _] = parse(v);
    format!("{major}.{}.0", minor + 1)
}

/// Compares `major.minor.patch`, ignoring any pre-release suffix.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    parse(candidate) > parse(current)
}

fn parse(v: &str) -> [u64; 3] {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let mut out = [0; 3];
    for (slot, part) in out.iter_mut().zip(core.split('.')) {
        *slot = part.trim().parse().unwrap_or(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("0.1.0-beta", "0.1.0"));
    }
}
