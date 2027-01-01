//! Tells whether a newer Vegit was released on GitHub.
//!
//! Only asked from Settings → About, never on its own. Nothing is downloaded or installed
//! here: the user gets the release page, which has the installer.

use std::time::Duration;

use serde_json::Value;

/// The version of this executable, from `Cargo.toml`.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The page of the newest release (GitHub redirects it to the right tag).
pub const LATEST_PAGE: &str = "https://github.com/Vegaxys/Vegit/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/Vegaxys/Vegit/releases/latest";

/// Where the check started from the settings stands.
pub enum UpdateCheck {
    NotAsked,
    Checking,
    UpToDate,
    /// The newer version, without the tag's `v`.
    Available(String),
    Failed(String),
}

/// Asks GitHub for the newest release (drafts and pre-releases don't count). The request is
/// anonymous: the repository is public, so it must not depend on the user's sign-in.
pub fn check() -> UpdateCheck {
    match latest_tag() {
        Ok(tag) => compare(CURRENT, &tag),
        Err(e) => UpdateCheck::Failed(e),
    }
}

fn latest_tag() -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).build().into();
    let mut resp = agent
        .get(LATEST_API)
        .header("User-Agent", "Vegit")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    match resp.status().as_u16() {
        200 => {}
        // Anonymous requests are limited to 60 an hour for each network address.
        403 | 429 => return Err("GitHub is limiting requests from this network. Try again later.".into()),
        status => return Err(format!("GitHub answered {status}.")),
    }
    let release: Value = resp.body_mut().read_json().map_err(|e| format!("Unexpected answer from GitHub: {e}"))?;
    release["tag_name"].as_str().map(str::to_string).ok_or_else(|| "Unexpected answer from GitHub: no version in it.".into())
}

fn compare(current: &str, tag: &str) -> UpdateCheck {
    match (parse(current), parse(tag)) {
        (Some(mine), Some(latest)) if latest > mine => UpdateCheck::Available(tag.trim_start_matches('v').to_string()),
        (Some(_), Some(_)) => UpdateCheck::UpToDate,
        _ => UpdateCheck::Failed(format!("Can't compare this version with the release \"{tag}\".")),
    }
}

/// `v1.2.3` or `1.2.3` as numbers, so that 0.10.0 comes after 0.9.0.
fn parse(version: &str) -> Option<[u64; 3]> {
    let parts: Vec<u64> = version.trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_release_is_an_update() {
        assert!(matches!(compare("0.6.0", "v0.6.1"), UpdateCheck::Available(v) if v == "0.6.1"));
        assert!(matches!(compare("0.9.0", "v0.10.0"), UpdateCheck::Available(_)));
        assert!(matches!(compare("0.6.0", "v0.6.0"), UpdateCheck::UpToDate));
        // A build made before its release is published.
        assert!(matches!(compare("0.7.0", "v0.6.0"), UpdateCheck::UpToDate));
    }

    #[test]
    fn an_unreadable_tag_is_reported_not_guessed() {
        assert!(matches!(compare("0.6.0", "nightly"), UpdateCheck::Failed(_)));
    }

    /// Talks to the real GitHub API; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn github_gives_the_latest_release() {
        let tag = latest_tag().expect("GitHub answers");
        assert!(parse(&tag).is_some(), "{tag}");
    }
}
