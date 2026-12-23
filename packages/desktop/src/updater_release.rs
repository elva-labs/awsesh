use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

const MACOS_ASSET: &str = "awsesh-desktop-darwin-arm64.zip";
const WINDOWS_ASSET: &str = "awsesh-desktop-win32-x64.zip";
const INVALID_VERSION: &str = "Expected a MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-beta.N version";

#[derive(Debug, Deserialize, Serialize)]
pub struct Check {
    pub supported: bool,
    pub available: bool,
    pub version: Option<String>,
    pub url: Option<String>,
    pub command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DesktopPlatform {
    Macos,
    Windows,
}

impl DesktopPlatform {
    fn for_target(os: &str, arch: &str) -> Option<Self> {
        match (os, arch) {
            ("macos", "aarch64") => Some(Self::Macos),
            ("windows", "x86_64") => Some(Self::Windows),
            _ => None,
        }
    }

    fn current() -> Option<Self> {
        Self::for_target(std::env::consts::OS, std::env::consts::ARCH)
    }

    fn asset(self) -> &'static str {
        match self {
            Self::Macos => MACOS_ASSET,
            Self::Windows => WINDOWS_ASSET,
        }
    }
}

pub fn desktop_asset() -> Option<&'static str> {
    DesktopPlatform::current().map(DesktopPlatform::asset)
}

pub fn validate_version(version: &str) -> Result<()> {
    ensure!(
        sesh_blood::updater_validate_version(version.as_bytes()),
        INVALID_VERSION
    );
    Ok(())
}

#[cfg(test)]
pub fn scoop_managed(executable: &Path) -> bool {
    sesh_blood::updater_scoop_managed(executable)
}

/// Checks for stable or beta desktop updates via Blood's live HTTPS+TLS client.
pub fn check(version: &str) -> Result<Check> {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let raw = sesh_blood::updater_check_live_envelope(
        version,
        std::env::consts::OS,
        std::env::consts::ARCH,
        &exe,
    )
    .map_err(anyhow::Error::msg)?;
    let env: Value = serde_json::from_str(&raw)?;
    if env["ok"].as_bool() == Some(true) {
        Ok(serde_json::from_value(env["result"].clone())?)
    } else {
        Err(anyhow!(
            "{}",
            env["error"].as_str().unwrap_or("Update check failed")
        ))
    }
}

/// Downloads and verifies a release archive via Blood's live HTTPS+TLS + hardware SHA-256 engine.
pub fn download_release(version: &str, asset: &str, directory: &Path) -> Result<PathBuf> {
    let raw = sesh_blood::updater_download_live_envelope(version, asset, directory)
        .map_err(anyhow::Error::msg)?;
    let env: Value = serde_json::from_str(&raw)?;
    if env["ok"].as_bool() == Some(true) {
        let path_s = env["result"]
            .as_str()
            .context("Missing downloaded archive path")?;
        Ok(PathBuf::from(path_s))
    } else {
        Err(anyhow!(
            "{}",
            env["error"].as_str().unwrap_or("Update download failed")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::cmp::Ordering;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use std::sync::Mutex;
    use std::time::Duration;

    const RELEASES: &str = "https://github.com/elva-labs/awsesh/releases";
    const LATEST: &str = "https://github.com/elva-labs/awsesh/releases/latest/download/release.json";
    const RELEASE_LIST: &str = "https://api.github.com/repos/elva-labs/awsesh/releases?per_page=30";
    const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
    const CHECKSUM_TIMEOUT: Duration = Duration::from_secs(30);
    const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
    const SCOOP_COMMAND: &str = "scoop update awsesh-desktop";

    trait FixtureTransportTrait {
        fn get(&self, url: &str, timeout: Duration) -> Result<Vec<u8>>;
    }

    #[derive(Default)]
    struct FixtureTransport {
        routes: BTreeMap<String, Vec<u8>>,
        requested: Mutex<Vec<(String, Duration)>>,
    }

    impl FixtureTransport {
        fn route(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.routes.insert(url.to_owned(), body.into());
            self
        }

        fn requests(&self) -> Vec<(String, Duration)> {
            self.requested.lock().unwrap().clone()
        }

        fn check(&self, version: &str, platform: DesktopPlatform) -> Result<Check> {
            check_with(version, Some(platform), Some(Path::new("sesh")), || Ok(self))
        }
    }

    impl FixtureTransportTrait for &FixtureTransport {
        fn get(&self, url: &str, timeout: Duration) -> Result<Vec<u8>> {
            self.requested
                .lock()
                .unwrap()
                .push((url.to_owned(), timeout));
            match self.routes.get(url) {
                Some(body) => Ok(body.clone()),
                None => Err(anyhow!("Update server returned 404")),
            }
        }
    }

    fn check_with<T: FixtureTransportTrait>(
        version: &str,
        platform: Option<DesktopPlatform>,
        executable: Option<&Path>,
        connect: impl FnOnce() -> Result<T>,
    ) -> Result<Check> {
        validate_version(version)?;
        let Some(platform) = platform else {
            return Ok(Check {
                supported: false,
                available: false,
                version: None,
                url: None,
                command: None,
            });
        };
        let command = if platform == DesktopPlatform::Windows {
            let executable = match executable {
                Some(path) => path.to_owned(),
                None => std::env::current_exe()?,
            };
            scoop_managed(&executable).then(|| SCOOP_COMMAND.to_owned())
        } else {
            None
        };
        let transport = connect()?;
        let is_beta = version.contains("-beta.");
        let url = if is_beta { RELEASE_LIST } else { LATEST };
        let response_bytes = transport.get(url, CHECK_TIMEOUT)?;
        let latest = if is_beta {
            sesh_blood::updater_check_beta(
                &response_bytes,
                version.as_bytes(),
                platform.asset().as_bytes(),
            )
            .map_err(|()| anyhow!("Invalid release list"))?
        } else {
            Some(
                sesh_blood::updater_check_stable(&response_bytes, version.as_bytes())
                    .context("Invalid release metadata")?,
            )
        };
        Ok(Check {
            supported: true,
            available: latest.as_ref().is_some_and(|(avail, _)| *avail),
            url: latest
                .as_ref()
                .map(|(_, tag)| format!("{RELEASES}/tag/v{tag}")),
            version: latest.map(|(_, tag)| tag),
            command,
        })
    }

    fn download_with<T: FixtureTransportTrait>(
        version: &str,
        asset: &str,
        directory: &Path,
        connect: impl FnOnce() -> Result<T>,
    ) -> Result<PathBuf> {
        validate_version(version)?;
        ensure!(
            matches!(asset, MACOS_ASSET | WINDOWS_ASSET),
            "Invalid desktop release asset"
        );
        let transport = connect()?;
        let base = format!("{RELEASES}/download/v{version}");
        let sums = transport.get(&format!("{base}/SHA256SUMS"), CHECKSUM_TIMEOUT)?;
        let expected = sesh_blood::updater_find_sha256sum(&sums, asset.as_bytes())
            .with_context(|| format!("The {version} release has no checksum for {asset}"))?;
        let body = transport.get(&format!("{base}/{asset}"), DOWNLOAD_TIMEOUT)?;
        ensure!(!body.is_empty(), "Empty update download");
        ensure!(
            sesh_blood::updater_verify_sha256(&body, &expected),
            "The downloaded update does not match its published checksum"
        );
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        temp.write_all(&body)?;
        temp.flush()?;
        let destination = directory.join(asset);
        temp.persist_noclobber(&destination)?;
        Ok(destination)
    }

    fn stable_metadata() -> String {
        json!({"tag": "v1.6.1", "commit": "abc", "version": "1.6.1", "channel": "latest"})
            .to_string()
    }

    #[test]
    fn version_order_is_numeric_and_stable_follows_beta() {
        for (first, second, expected) in [
            ("1.6.1", "1.6.0", Ordering::Greater),
            ("1.6.0", "1.10.0", Ordering::Less),
            ("1.7.0-beta.2", "1.7.0-beta.10", Ordering::Less),
            ("1.7.0", "1.7.0-beta.3", Ordering::Greater),
            ("2.0.0", "2.0.0", Ordering::Equal),
            (
                "18446744073709551616.0.0",
                "18446744073709551617.0.0",
                Ordering::Less,
            ),
        ] {
            assert_eq!(
                sesh_blood::updater_compare_versions(first.as_bytes(), second.as_bytes()),
                Some(expected)
            );
        }
        for version in [
            "1.0",
            "v1.0.0",
            "1.0.0-rc.1",
            "1.0.0-beta.01",
            "01.0.0",
            "1.0.0\n",
            "1.0.0-beta.1+build",
        ] {
            assert!(validate_version(version).is_err(), "{version:?}");
        }
        validate_version("0.0.0-beta.0").unwrap();
    }

    #[test]
    fn assets_and_support_match_packaged_targets() {
        let asset = |os, arch| DesktopPlatform::for_target(os, arch).map(DesktopPlatform::asset);
        assert_eq!(asset("macos", "aarch64"), Some(MACOS_ASSET));
        assert_eq!(asset("windows", "x86_64"), Some(WINDOWS_ASSET));
        assert_eq!(asset("macos", "x86_64"), None);
        assert_eq!(
            desktop_asset(),
            asset(std::env::consts::OS, std::env::consts::ARCH)
        );

        let unsupported = check_with::<&FixtureTransport>(
            "1.6.0",
            DesktopPlatform::for_target("linux", "x86_64"),
            None,
            || panic!("unsupported platforms must not connect"),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(unsupported).unwrap(),
            json!({
                "supported": false, "available": false, "version": null, "url": null, "command": null,
            })
        );
    }

    #[test]
    fn stable_uses_the_cdn_and_preserves_release_information_when_current() {
        let transport = FixtureTransport::default().route(LATEST, stable_metadata());
        let result = transport.check("1.6.0", DesktopPlatform::Macos).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "supported": true,
                "available": true,
                "version": "1.6.1",
                "url": "https://github.com/elva-labs/awsesh/releases/tag/v1.6.1",
                "command": null,
            })
        );
        let current = transport.check("1.6.1", DesktopPlatform::Macos).unwrap();
        assert!(!current.available);
        assert_eq!(current.version.as_deref(), Some("1.6.1"));
        assert_eq!(
            transport.requests(),
            vec![(LATEST.to_owned(), CHECK_TIMEOUT); 2]
        );
    }

    #[test]
    fn stable_rejects_beta_metadata_from_the_latest_release_endpoint() {
        let transport = FixtureTransport::default().route(
            LATEST,
            json!({"tag": "v1.7.0-beta.1", "version": "1.7.0-beta.1"}).to_string(),
        );
        let error = transport
            .check("1.6.1", DesktopPlatform::Macos)
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid release metadata");
        assert_eq!(transport.requests(), [(LATEST.to_owned(), CHECK_TIMEOUT)]);
    }

    #[test]
    fn beta_selects_the_highest_published_release_with_both_assets() {
        let complete = json!([{"name": MACOS_ASSET}, {"name": "SHA256SUMS"}]);
        let mut releases = vec![
            json!({"tag_name": "v1.8.0-beta.1", "draft": true, "prerelease": true, "assets": complete}),
            json!({"tag_name": "v1.7.0-beta.3", "draft": false, "prerelease": true, "assets": [{"name": WINDOWS_ASSET}, {"name": "SHA256SUMS"}]}),
            json!({"tag_name": "v1.7.0-beta.2", "draft": false, "prerelease": true, "assets": complete}),
            json!({"tag_name": "v1.6.1", "draft": false, "prerelease": false, "assets": complete}),
            json!({"tag_name": "nightly", "draft": false, "prerelease": true, "assets": complete}),
            json!({"tag_name": "9.0.0", "assets": complete}),
            json!({"tag_name": "v9.0.0", "assets": [{"name": MACOS_ASSET}, null]}),
            Value::Null,
        ];
        let transport =
            FixtureTransport::default().route(RELEASE_LIST, json!(releases).to_string());
        let newer = transport
            .check("1.7.0-beta.1", DesktopPlatform::Macos)
            .unwrap();
        assert!(newer.available);
        assert_eq!(newer.version.as_deref(), Some("1.7.0-beta.2"));
        let current = transport
            .check("1.7.0-beta.2", DesktopPlatform::Macos)
            .unwrap();
        assert!(!current.available);
        assert_eq!(current.version.as_deref(), Some("1.7.0-beta.2"));
        assert_eq!(
            transport.requests(),
            vec![(RELEASE_LIST.to_owned(), CHECK_TIMEOUT); 2]
        );

        releases.push(json!({"tag_name": "v1.7.0", "assets": complete}));
        let transport =
            FixtureTransport::default().route(RELEASE_LIST, json!(releases).to_string());
        let stable = transport
            .check("1.7.0-beta.2", DesktopPlatform::Macos)
            .unwrap();
        assert!(stable.available);
        assert_eq!(stable.version.as_deref(), Some("1.7.0"));

        let transport = FixtureTransport::default().route(RELEASE_LIST, "[]");
        let empty = transport
            .check("1.7.0-beta.2", DesktopPlatform::Macos)
            .unwrap();
        assert!(!empty.available);
        assert_eq!(empty.version, None);
        assert_eq!(empty.url, None);
    }

    #[test]
    fn checks_reject_invalid_versions_metadata_and_statuses() {
        let malformed = FixtureTransport::default()
            .route(LATEST, r#"{"version":"1.6.1","tag":"1.6.1"}"#)
            .route(RELEASE_LIST, "{}");
        let error = malformed
            .check("latest", DesktopPlatform::Macos)
            .unwrap_err();
        assert_eq!(error.to_string(), INVALID_VERSION);
        assert!(malformed.requests().is_empty());
        let error = malformed.check("1.6.0", DesktopPlatform::Macos).unwrap_err();
        assert_eq!(error.to_string(), "Invalid release metadata");
        let error = malformed
            .check("1.6.0-beta.1", DesktopPlatform::Macos)
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid release list");
        let error = FixtureTransport::default()
            .check("1.6.0", DesktopPlatform::Macos)
            .unwrap_err();
        assert_eq!(error.to_string(), "Update server returned 404");
    }

    #[test]
    fn scoop_receipts_route_checks_to_scoop() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("sesh.exe");
        let transport = FixtureTransport::default().route(LATEST, stable_metadata());
        let check = || {
            check_with(
                "1.6.0",
                Some(DesktopPlatform::Windows),
                Some(&executable),
                || Ok(&transport),
            )
        };
        assert_eq!(check().unwrap().command, None);
        for prefix in ["scoop-", ""] {
            let manifest = root.path().join(format!("{prefix}manifest.json"));
            let install = root.path().join(format!("{prefix}install.json"));
            fs::write(&manifest, "{}").unwrap();
            fs::create_dir(&install).unwrap();
            assert!(!scoop_managed(&executable));
            fs::remove_dir(&install).unwrap();
            fs::write(&install, "{}").unwrap();
            let result = check().unwrap();
            assert!(result.available);
            assert_eq!(result.command.as_deref(), Some(SCOOP_COMMAND));
            fs::remove_file(manifest).unwrap();
            fs::remove_file(install).unwrap();
        }
    }

    #[test]
    fn only_a_verified_download_is_published_to_the_staging_directory() {
        let root = tempfile::tempdir().unwrap();
        let body = "packaged application";
        let digest = sesh_blood::sha256_hex(body.as_bytes());
        let sums = format!("{RELEASES}/download/v1.6.1/SHA256SUMS");
        let archive = format!("{RELEASES}/download/v1.6.1/{MACOS_ASSET}");
        let valid = FixtureTransport::default()
            .route(
                &sums,
                format!(
                    "{:064}  awsesh-linux-x64.tar.gz\n{digest}  {MACOS_ASSET}\r\n",
                    0
                ),
            )
            .route(&archive, body);
        let saved = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&valid)).unwrap();
        assert_eq!(saved, root.path().join(MACOS_ASSET));
        assert_eq!(fs::read_to_string(&saved).unwrap(), body);
        assert_eq!(
            valid.requests(),
            [
                (sums.clone(), CHECKSUM_TIMEOUT),
                (archive.clone(), DOWNLOAD_TIMEOUT)
            ]
        );
        fs::remove_file(saved).unwrap();

        let tampered = FixtureTransport::default()
            .route(&sums, format!("{digest}  {MACOS_ASSET}\n"))
            .route(&archive, "something else");
        let error = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&tampered)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The downloaded update does not match its published checksum"
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 0);

        let unlisted = FixtureTransport::default().route(&sums, format!("{digest}  other.zip\n"));
        let error = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&unlisted)).unwrap_err();
        assert!(error.to_string().contains("has no checksum"));
        assert_eq!(unlisted.requests(), [(sums, CHECKSUM_TIMEOUT)]);
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn downloads_validate_the_version_and_asset_before_requesting() {
        let root = tempfile::tempdir().unwrap();
        let never_connect =
            || -> Result<&FixtureTransport> { panic!("invalid downloads must not connect") };
        let error = download_with("../../evil", MACOS_ASSET, root.path(), never_connect)
            .unwrap_err();
        assert_eq!(error.to_string(), INVALID_VERSION);
        let error = download_with("1.6.1", "../evil.zip", root.path(), never_connect).unwrap_err();
        assert_eq!(error.to_string(), "Invalid desktop release asset");
    }
}
