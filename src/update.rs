//! Looks for a newer release on GitHub. This is the only thing in Workbench
//! that uses the network, and it can be switched off in the sidebar.

use crate::Result;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

const LATEST: &str = "https://api.github.com/repos/appliedhorology/workbench/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/appliedhorology/workbench/releases/latest";
const DOWNLOADS: &str = "/appliedhorology/workbench/releases/download/";

pub struct Release {
    /// Where people can download it by hand.
    pub page: String,
    /// The Windows installer, when the release has one.
    pub installer: Option<String>,
}

/// The newest release if it is newer than this program, otherwise `None`.
/// Any failure (offline, rate limited, unexpected reply) also gives `None`.
pub fn latest() -> Option<Release> {
    let reply: Value = attohttpc::get(LATEST)
        .header("User-Agent", "Workbench")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()?;
    if !newer(reply["tag_name"].as_str()?, env!("CARGO_PKG_VERSION")) {
        return None;
    }
    let installer = reply["assets"]
        .as_array()?
        .iter()
        .filter_map(|asset| asset["browser_download_url"].as_str())
        .find(|url| url.ends_with("-setup.exe") && trusted(url))
        .map(String::from);
    Some(Release {
        page: RELEASES_PAGE.into(),
        installer,
    })
}

/// Downloads the installer into a temporary folder and returns its path.
pub fn download(url: &str) -> Result<PathBuf> {
    if !trusted(url) {
        return Err("The update is not from Workbench's GitHub releases.".into());
    }
    let name = Url::parse(url)?
        .path_segments()
        .and_then(|mut parts| parts.next_back().map(String::from))
        .unwrap_or_default();
    if !name.ends_with("-setup.exe")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err("The update file has an unexpected name.".into());
    }
    let folder = std::env::temp_dir().join("workbench-update");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    let response = attohttpc::get(url)
        .header("User-Agent", "Workbench")
        .timeout(Duration::from_secs(300))
        .send()?
        .error_for_status()?;
    let mut file = std::fs::File::create(&path)?;
    response.write_to(&mut file)?;
    Ok(path)
}

pub fn enabled(path: &Path) -> bool {
    std::fs::read_to_string(path).map_or(true, |text| text.trim() != "off")
}

pub fn save_enabled(path: &Path, on: bool) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, if on { "on" } else { "off" })?;
    Ok(())
}

fn trusted(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.path().starts_with(DOWNLOADS)
    })
}

fn newer(tag: &str, current: &str) -> bool {
    fn parts(version: &str) -> Option<Vec<u64>> {
        version
            .trim_start_matches('v')
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    }
    match (parts(tag), parts(current)) {
        (Some(mut tag), Some(mut current)) => {
            let length = tag.len().max(current.len());
            tag.resize(length, 0);
            current.resize(length, 0);
            tag > current
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_counts_as_newer() {
        assert!(newer("1.1", "1.0"));
        assert!(newer("v1.10.0", "1.9.3"));
        assert!(newer("2.0.0", "1.99.99"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("1.0", "1.0.0"));
        assert!(newer("1.0.1", "1.0"));
        assert!(!newer("0.9.0", "1.0.0"));
        assert!(!newer("nightly", "1.0.0"));
    }

    #[test]
    fn downloads_must_come_from_this_projects_github_releases() {
        let good = "https://github.com/appliedhorology/workbench/releases/download/1.1/Workbench-1.1-setup.exe";
        assert!(trusted(good));
        assert!(!trusted(&good.replace("https", "http")));
        assert!(!trusted(
            &good.replace("github.com", "github.com.example.org")
        ));
        assert!(!trusted(&good.replace("appliedhorology", "someone-else")));
        assert!(!trusted("https://example.com/Workbench-1.1-setup.exe"));
    }

    #[test]
    fn the_check_defaults_to_on_and_remembers_off() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings/updates");
        assert!(enabled(&path));
        save_enabled(&path, false).unwrap();
        assert!(!enabled(&path));
        save_enabled(&path, true).unwrap();
        assert!(enabled(&path));
    }
}
