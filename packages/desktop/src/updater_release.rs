use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const RELEASES: &str = "https://github.com/elva-labs/awsesh/releases";
const LATEST: &str = "https://github.com/elva-labs/awsesh/releases/latest/download/release.json";
const RELEASE_LIST: &str = "https://api.github.com/repos/elva-labs/awsesh/releases?per_page=30";
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const CHECKSUM_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const MACOS_ASSET: &str = "awsesh-desktop-darwin-arm64.zip";
const WINDOWS_ASSET: &str = "awsesh-desktop-win32-x64.zip";
const SCOOP_COMMAND: &str = "scoop update awsesh-desktop";
const INVALID_VERSION: &str = "Expected a MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-beta.N version";

#[derive(Debug, Serialize)]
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct Decimal<'a>(&'a str);

impl<'a> Decimal<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        (!value.is_empty()
            && (value.len() == 1 || !value.starts_with('0'))
            && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(Self(value))
    }
}

impl PartialOrd for Decimal<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.len().cmp(&other.0.len()).then(self.0.cmp(other.0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Channel<'a> {
    Beta(Decimal<'a>),
    Stable,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version<'a> {
    components: [Decimal<'a>; 3],
    channel: Channel<'a>,
}

impl<'a> Version<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        let (base, channel) = match value.split_once("-beta.") {
            Some((base, beta)) => (base, Channel::Beta(Decimal::parse(beta)?)),
            None => (value, Channel::Stable),
        };
        let mut components = base.split('.');
        let version = Self {
            components: [
                Decimal::parse(components.next()?)?,
                Decimal::parse(components.next()?)?,
                Decimal::parse(components.next()?)?,
            ],
            channel,
        };
        components.next().is_none().then_some(version)
    }
}

pub fn validate_version(version: &str) -> Result<()> {
    Version::parse(version).context(INVALID_VERSION)?;
    Ok(())
}

trait ReleaseTransport {
    fn request(
        &self,
        url: &str,
        timeout: Duration,
    ) -> impl Future<Output = Result<reqwest::Response>> + Send;
}

impl ReleaseTransport for reqwest::Client {
    async fn request(&self, url: &str, timeout: Duration) -> Result<reqwest::Response> {
        let accept = if url == RELEASE_LIST {
            "application/vnd.github+json"
        } else {
            "*/*"
        };
        Ok(self
            .get(url)
            .header(reqwest::header::ACCEPT, accept)
            .timeout(timeout)
            .send()
            .await?)
    }
}

static RELEASE_CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> =
    std::sync::OnceLock::new();

fn release_client() -> Result<reqwest::Client> {
    RELEASE_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent("Sesh")
                .https_only(true)
                .pool_max_idle_per_host(2)
                .tcp_keepalive(Duration::from_secs(30))
                .build()
                .map_err(|error| error.to_string())
        })
        .clone()
        .map_err(|error| anyhow::anyhow!(error))
}

async fn get(
    transport: &impl ReleaseTransport,
    url: &str,
    timeout: Duration,
) -> Result<reqwest::Response> {
    let response = transport.request(url, timeout).await?;
    ensure!(
        response.status().is_success(),
        "Update server returned {}",
        response.status().as_u16()
    );
    Ok(response)
}

pub fn scoop_managed(executable: &Path) -> bool {
    executable.parent().is_some_and(|directory| {
        [
            ("scoop-manifest.json", "scoop-install.json"),
            ("manifest.json", "install.json"),
        ]
        .iter()
        .any(|(manifest, install)| {
            directory.join(manifest).is_file() && directory.join(install).is_file()
        })
    })
}

pub async fn check(version: &str) -> Result<Check> {
    check_with(version, DesktopPlatform::current(), None, release_client).await
}

async fn check_with<T: ReleaseTransport>(
    version: &str,
    platform: Option<DesktopPlatform>,
    executable: Option<&Path>,
    connect: impl FnOnce() -> Result<T>,
) -> Result<Check> {
    let current = Version::parse(version).context(INVALID_VERSION)?;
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
            None => std::env::current_exe().context("Cannot locate the running Sesh executable")?,
        };
        scoop_managed(&executable).then(|| SCOOP_COMMAND.to_owned())
    } else {
        None
    };
    let transport = connect()?;
    let url = match current.channel {
        Channel::Stable => LATEST,
        Channel::Beta(_) => RELEASE_LIST,
    };
    let response = get(&transport, url, CHECK_TIMEOUT).await?.json().await?;
    let latest = match current.channel {
        Channel::Stable => Some(stable_release(&response)?),
        Channel::Beta(_) => beta_release(&response, platform.asset())?,
    };
    Ok(Check {
        supported: true,
        available: latest.is_some_and(|(_, version)| version > current),
        url: latest.map(|(tag, _)| format!("{RELEASES}/tag/v{tag}")),
        version: latest.map(|(tag, _)| tag.to_owned()),
        command,
    })
}

fn stable_release(release: &Value) -> Result<(&str, Version<'_>)> {
    let version = release["version"]
        .as_str()
        .context("Invalid release metadata")?;
    let parsed = Version::parse(version).context("Invalid release metadata")?;
    ensure!(
        parsed.channel == Channel::Stable
            && release["tag"]
                .as_str()
                .and_then(|tag| tag.strip_prefix('v'))
                == Some(version),
        "Invalid release metadata"
    );
    Ok((version, parsed))
}

fn beta_release<'a>(releases: &'a Value, asset: &str) -> Result<Option<(&'a str, Version<'a>)>> {
    Ok(releases
        .as_array()
        .context("Invalid release list")?
        .iter()
        .filter_map(|release| {
            if release["draft"].as_bool() == Some(true) {
                return None;
            }
            let version = release["tag_name"].as_str()?.strip_prefix('v')?;
            let parsed = Version::parse(version)?;
            let assets = release["assets"].as_array()?;
            let contains = |name| {
                assets
                    .iter()
                    .any(|entry| entry["name"].as_str() == Some(name))
            };
            (contains(asset) && contains("SHA256SUMS")).then_some((version, parsed))
        })
        .max_by_key(|(_, parsed)| *parsed))
}

pub async fn download_release(version: &str, asset: &str, directory: &Path) -> Result<PathBuf> {
    download_with(version, asset, directory, release_client).await
}

async fn download_with<T: ReleaseTransport>(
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
    let sums = get(&transport, &format!("{base}/SHA256SUMS"), CHECKSUM_TIMEOUT)
        .await?
        .text()
        .await?;
    let expected = sums
        .lines()
        .find_map(|line| {
            let (digest, name) = line.trim().split_once("  ")?;
            (name == asset
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
            .then_some(digest)
        })
        .with_context(|| format!("The {version} release has no checksum for {asset}"))?;

    let mut response = get(&transport, &format!("{base}/{asset}"), DOWNLOAD_TIMEOUT).await?;
    let (file, temporary) = tempfile::NamedTempFile::new_in(directory)?.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut hash = Sha256::new();
    let mut received = false;
    while let Some(chunk) = response.chunk().await? {
        received |= !chunk.is_empty();
        hash.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    ensure!(received, "Empty update download");
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "The downloaded update does not match its published checksum"
    );
    let destination = directory.join(asset);
    temporary.persist_noclobber(&destination)?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FixtureTransport {
        routes: BTreeMap<String, String>,
        requested: Mutex<Vec<(String, Duration)>>,
    }

    impl FixtureTransport {
        fn route(mut self, url: &str, body: impl Into<String>) -> Self {
            self.routes.insert(url.to_owned(), body.into());
            self
        }

        fn requests(&self) -> Vec<(String, Duration)> {
            self.requested.lock().unwrap().clone()
        }

        async fn check(&self, version: &str, platform: DesktopPlatform) -> Result<Check> {
            check_with(version, Some(platform), Some(Path::new("sesh")), || {
                Ok(self)
            })
            .await
        }
    }

    impl ReleaseTransport for &FixtureTransport {
        async fn request(&self, url: &str, timeout: Duration) -> Result<reqwest::Response> {
            self.requested
                .lock()
                .unwrap()
                .push((url.to_owned(), timeout));
            let response = match self.routes.get(url) {
                Some(body) => http::Response::new(body.clone()),
                None => http::Response::builder()
                    .status(404)
                    .body("missing".to_owned())?,
            };
            Ok(response.into())
        }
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
                Version::parse(first)
                    .unwrap()
                    .cmp(&Version::parse(second).unwrap()),
                expected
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

    #[tokio::test]
    async fn assets_and_support_match_packaged_targets() {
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
        .await
        .unwrap();
        assert_eq!(
            serde_json::to_value(unsupported).unwrap(),
            json!({
                "supported": false, "available": false, "version": null, "url": null, "command": null,
            })
        );
    }

    #[tokio::test]
    async fn stable_uses_the_cdn_and_preserves_release_information_when_current() {
        let transport = FixtureTransport::default().route(LATEST, stable_metadata());
        let result = transport
            .check("1.6.0", DesktopPlatform::Macos)
            .await
            .unwrap();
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
        let current = transport
            .check("1.6.1", DesktopPlatform::Macos)
            .await
            .unwrap();
        assert!(!current.available);
        assert_eq!(current.version.as_deref(), Some("1.6.1"));
        assert_eq!(
            transport.requests(),
            vec![(LATEST.to_owned(), CHECK_TIMEOUT); 2]
        );
    }

    #[tokio::test]
    async fn stable_rejects_beta_metadata_from_the_latest_release_endpoint() {
        let transport = FixtureTransport::default().route(
            LATEST,
            json!({"tag": "v1.7.0-beta.1", "version": "1.7.0-beta.1"}).to_string(),
        );
        let error = transport
            .check("1.6.1", DesktopPlatform::Macos)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid release metadata");
        assert_eq!(transport.requests(), [(LATEST.to_owned(), CHECK_TIMEOUT)]);
    }

    #[tokio::test]
    async fn beta_selects_the_highest_published_release_with_both_assets() {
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
            .await
            .unwrap();
        assert!(newer.available);
        assert_eq!(newer.version.as_deref(), Some("1.7.0-beta.2"));
        let current = transport
            .check("1.7.0-beta.2", DesktopPlatform::Macos)
            .await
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
            .await
            .unwrap();
        assert!(stable.available);
        assert_eq!(stable.version.as_deref(), Some("1.7.0"));

        let transport = FixtureTransport::default().route(RELEASE_LIST, "[]");
        let empty = transport
            .check("1.7.0-beta.2", DesktopPlatform::Macos)
            .await
            .unwrap();
        assert!(!empty.available);
        assert_eq!(empty.version, None);
        assert_eq!(empty.url, None);
    }

    #[tokio::test]
    async fn checks_reject_invalid_versions_metadata_and_statuses() {
        let malformed = FixtureTransport::default()
            .route(LATEST, r#"{"version":"1.6.1","tag":"1.6.1"}"#)
            .route(RELEASE_LIST, "{}");
        let error = malformed
            .check("latest", DesktopPlatform::Macos)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), INVALID_VERSION);
        assert!(malformed.requests().is_empty());
        let error = malformed
            .check("1.6.0", DesktopPlatform::Macos)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid release metadata");
        let error = malformed
            .check("1.6.0-beta.1", DesktopPlatform::Macos)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid release list");
        let error = FixtureTransport::default()
            .check("1.6.0", DesktopPlatform::Macos)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Update server returned 404");
    }

    #[tokio::test]
    async fn scoop_receipts_route_checks_to_scoop() {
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
        assert_eq!(check().await.unwrap().command, None);
        for prefix in ["scoop-", ""] {
            let manifest = root.path().join(format!("{prefix}manifest.json"));
            let install = root.path().join(format!("{prefix}install.json"));
            fs::write(&manifest, "{}").unwrap();
            fs::create_dir(&install).unwrap();
            assert!(!scoop_managed(&executable));
            fs::remove_dir(&install).unwrap();
            fs::write(&install, "{}").unwrap();
            let result = check().await.unwrap();
            assert!(result.available);
            assert_eq!(result.command.as_deref(), Some(SCOOP_COMMAND));
            fs::remove_file(manifest).unwrap();
            fs::remove_file(install).unwrap();
        }
    }

    #[tokio::test]
    async fn only_a_verified_download_is_published_to_the_staging_directory() {
        let root = tempfile::tempdir().unwrap();
        let body = "packaged application";
        let digest = format!("{:x}", Sha256::digest(body));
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
        let saved = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&valid))
            .await
            .unwrap();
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
        let error = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&tampered))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "The downloaded update does not match its published checksum"
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 0);

        let unlisted = FixtureTransport::default().route(&sums, format!("{digest}  other.zip\n"));
        let error = download_with("1.6.1", MACOS_ASSET, root.path(), || Ok(&unlisted))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("has no checksum"));
        assert_eq!(unlisted.requests(), [(sums, CHECKSUM_TIMEOUT)]);
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[tokio::test]
    async fn downloads_validate_the_version_and_asset_before_requesting() {
        let root = tempfile::tempdir().unwrap();
        let never_connect =
            || -> Result<&FixtureTransport> { panic!("invalid downloads must not connect") };
        let error = download_with("../../evil", MACOS_ASSET, root.path(), never_connect)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), INVALID_VERSION);
        let error = download_with("1.6.1", "../evil.zip", root.path(), never_connect)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Invalid desktop release asset");
    }
}
