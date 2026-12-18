use crate::{
    platform,
    resolve::{is_valid_account_id, normalize_start_url},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use url::Url;

pub const PROJECT_CONFIG_FILE: &str = "awsesh.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProjectConfig {
    #[serde(default)]
    defaults: RawDefaults,
    #[serde(default)]
    targets: BTreeMap<String, RawTarget>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDefaults {
    start_url: Option<String>,
    sso_region: Option<String>,
    region: Option<String>,
    role: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTarget {
    account_id: String,
    role: Option<String>,
    region: Option<String>,
    start_url: Option<String>,
    sso_region: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedTarget {
    pub name: String,
    pub account_id: String,
    pub role: Option<String>,
    pub region: Option<String>,
    pub start_url: Option<String>,
    pub sso_region: Option<String>,
}

impl ResolvedTarget {
    /// Deterministic fingerprint of all security-relevant target attributes.
    pub fn digest(&self) -> String {
        let payload = serde_json::json!([
            self.start_url.as_deref().unwrap_or(""),
            self.sso_region.as_deref().unwrap_or(""),
            self.account_id,
            self.role.as_deref().unwrap_or(""),
            self.region.as_deref().unwrap_or(""),
        ]);
        sha256_hex(&payload.to_string())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrustScope {
    /// Stable hash shared across all git worktrees of the same repository.
    pub key: String,
    /// Human-readable relative path (within repo) or canonical path.
    pub display_path: String,
}

#[derive(Clone, Debug)]
pub struct ProjectConfig {
    pub path: PathBuf,
    pub scope: TrustScope,
    pub targets: BTreeMap<String, ResolvedTarget>,
}

impl ProjectConfig {
    /// Walk up from `start_dir` looking for `awsesh.toml`, stopping after the nearest git root.
    pub fn discover(start_dir: &Path) -> Result<Option<Self>> {
        let canonical = fs::canonicalize(start_dir)
            .with_context(|| format!("could not resolve directory {}", start_dir.display()))?;
        let mut current = canonical.as_path();
        loop {
            let candidate = current.join(PROJECT_CONFIG_FILE);
            if let Ok(link_meta) = fs::symlink_metadata(&candidate) {
                let target_meta = fs::metadata(&candidate).with_context(|| {
                    format!(
                        "{} exists but could not be opened (broken symlink or inaccessible)",
                        candidate.display()
                    )
                })?;
                ensure!(
                    target_meta.is_file() && !link_meta.is_dir(),
                    "{} exists but is not a regular file",
                    candidate.display()
                );
                return Self::load(&candidate).map(Some);
            }
            if current.join(".git").exists() {
                return Ok(None);
            }
            let Some(parent) = current.parent() else {
                return Ok(None);
            };
            current = parent;
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let canonical = fs::canonicalize(path)
            .with_context(|| format!("could not resolve {}", path.display()))?;
        let text = fs::read_to_string(&canonical)
            .with_context(|| format!("could not read {}", canonical.display()))?;
        let raw: RawProjectConfig = toml::from_str(&text)
            .with_context(|| format!("invalid TOML in {}", canonical.display()))?;

        ensure!(
            !raw.targets.is_empty(),
            "{} must define at least one target under [targets.<name>]",
            canonical.display()
        );

        let default_start_url = raw
            .defaults
            .start_url
            .as_deref()
            .map(validate_start_url)
            .transpose()
            .with_context(|| format!("invalid [defaults].start_url in {}", canonical.display()))?;
        let default_sso_region = raw
            .defaults
            .sso_region
            .as_deref()
            .map(validate_region)
            .transpose()
            .with_context(|| format!("invalid [defaults].sso_region in {}", canonical.display()))?;
        let default_region = raw
            .defaults
            .region
            .as_deref()
            .map(validate_region)
            .transpose()
            .with_context(|| format!("invalid [defaults].region in {}", canonical.display()))?;
        let default_role = raw
            .defaults
            .role
            .as_deref()
            .map(validate_role_name)
            .transpose()
            .with_context(|| format!("invalid [defaults].role in {}", canonical.display()))?;

        let mut targets = BTreeMap::new();
        for (name, target) in raw.targets {
            validate_target_name(&name).with_context(|| {
                format!("invalid target name '{name}' in {}", canonical.display())
            })?;
            let account_id = target.account_id.trim().to_owned();
            ensure!(
                is_valid_account_id(&account_id),
                "target '{name}' in {} has invalid account_id '{}': expected a 12-digit AWS account ID",
                canonical.display(),
                account_id
            );
            let start_url = match target.start_url.as_deref() {
                Some(url) => Some(validate_start_url(url).with_context(|| {
                    format!(
                        "invalid start_url for target '{name}' in {}",
                        canonical.display()
                    )
                })?),
                None => default_start_url.clone(),
            };
            let sso_region = match target.sso_region.as_deref() {
                Some(region) => Some(validate_region(region).with_context(|| {
                    format!(
                        "invalid sso_region for target '{name}' in {}",
                        canonical.display()
                    )
                })?),
                None => default_sso_region.clone(),
            };
            let region = match target.region.as_deref() {
                Some(region) => Some(validate_region(region).with_context(|| {
                    format!(
                        "invalid region for target '{name}' in {}",
                        canonical.display()
                    )
                })?),
                None => default_region.clone(),
            };
            let role = match target.role.as_deref() {
                Some(role) => Some(validate_role_name(role).with_context(|| {
                    format!(
                        "invalid role for target '{name}' in {}",
                        canonical.display()
                    )
                })?),
                None => default_role.clone(),
            };

            targets.insert(
                name.clone(),
                ResolvedTarget {
                    name,
                    account_id,
                    role,
                    region,
                    start_url,
                    sso_region,
                },
            );
        }

        let scope = compute_trust_scope(&canonical);
        Ok(Self {
            path: canonical,
            scope,
            targets,
        })
    }

    pub fn target(&self, name: &str) -> Option<&ResolvedTarget> {
        self.targets.get(name)
    }
}

fn validate_role_name(raw: &str) -> Result<String> {
    let role = raw.trim();
    ensure!(
        (1..=64).contains(&role.len())
            && role
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+=,.@-".contains(&b)),
        "invalid IAM role name '{role}': expected 1-64 characters from [A-Za-z0-9_+=,.@-]"
    );
    Ok(role.to_owned())
}

fn validate_target_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "target names must be 1-128 ASCII letters, digits, '.', '-', or '_'"
    );
    Ok(())
}

fn validate_start_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).context("expected a valid HTTPS URL")?;
    ensure!(parsed.scheme() == "https", "start_url must use https://");
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "start_url must not contain credentials"
    );
    ensure!(
        parsed.query().is_none() && parsed.fragment().is_none(),
        "start_url must not contain a query string or fragment"
    );
    ensure!(parsed.host_str().is_some(), "start_url must have a host");
    Ok(normalize_start_url(parsed.as_str()))
}

fn validate_region(raw: &str) -> Result<String> {
    let region = raw.trim();
    let mut parts = region.split('-');
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let valid = first.len() == 2
        && first.bytes().all(|b| b.is_ascii_lowercase())
        && rest.len() >= 2
        && rest[..rest.len() - 1]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase()))
        && rest
            .last()
            .is_some_and(|last| !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()));
    ensure!(valid, "invalid AWS region '{region}'");
    Ok(region.to_owned())
}

/// Resolve the nearest git worktree root and its shared `git_common_dir` so that
/// linked git worktrees of the same repository share a single trust scope.
fn compute_trust_scope(config_path: &Path) -> TrustScope {
    let config_dir = config_path.parent().unwrap_or(config_path);
    if let Some((worktree_root, common_git_dir)) = find_git_common_dir(config_dir)
        && let Ok(relative) = config_path.strip_prefix(&worktree_root)
    {
        let normalized_relative = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let scope_input = format!(
            "git\0{}\0{}",
            common_git_dir.to_string_lossy(),
            normalized_relative
        );
        return TrustScope {
            key: sha256_hex(&scope_input),
            display_path: normalized_relative,
        };
    }

    let full = config_path.to_string_lossy().into_owned();
    TrustScope {
        key: sha256_hex(&format!("path\0{full}")),
        display_path: full,
    }
}

fn find_git_common_dir(start_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut current = start_dir;
    loop {
        let dot_git = current.join(".git");
        if let Ok(metadata) = fs::metadata(&dot_git) {
            let worktree_root = fs::canonicalize(current).ok()?;
            if metadata.is_dir() {
                let common = fs::canonicalize(&dot_git).ok()?;
                return Some((worktree_root, common));
            }
            if metadata.is_file() {
                let content = fs::read_to_string(&dot_git).ok()?;
                let raw_gitdir = content
                    .lines()
                    .find_map(|line| line.strip_prefix("gitdir:"))?
                    .trim();
                let gitdir_path = Path::new(raw_gitdir);
                let resolved_gitdir = if gitdir_path.is_absolute() {
                    gitdir_path.to_path_buf()
                } else {
                    worktree_root.join(gitdir_path)
                };
                let commondir_file = resolved_gitdir.join("commondir");
                let common = if let Ok(commondir) = fs::read_to_string(&commondir_file) {
                    let trimmed = commondir.trim();
                    let rel = Path::new(trimmed);
                    let joined = if rel.is_absolute() {
                        rel.to_path_buf()
                    } else {
                        resolved_gitdir.join(rel)
                    };
                    fs::canonicalize(joined).ok()?
                } else {
                    fs::canonicalize(resolved_gitdir).ok()?
                };
                return Some((worktree_root, common));
            }
        }
        current = current.parent()?;
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrustStatus {
    Trusted,
    Untrusted,
    Changed {
        previous_account_id: String,
        previous_role: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrustRecord {
    version: u8,
    config_path: String,
    targets: BTreeMap<String, ApprovedTarget>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApprovedTarget {
    digest: String,
    account_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_url: Option<String>,
    approved_at: String,
}

#[derive(Clone, Debug)]
pub struct TrustStore {
    directory: PathBuf,
}

impl TrustStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            directory: data_dir.join("storage").join("trust"),
        }
    }

    fn record_path(&self, scope: &TrustScope) -> PathBuf {
        self.directory.join(format!("{}.json", &scope.key[..32]))
    }

    fn read_record(&self, scope: &TrustScope) -> Result<Option<TrustRecord>> {
        let path = self.record_path(scope);
        match fs::read_to_string(&path) {
            Ok(content) => {
                let record: TrustRecord = serde_json::from_str(&content)
                    .with_context(|| format!("invalid trust record at {}", path.display()))?;
                if record.version != 1 {
                    bail!("unsupported trust record version {}", record.version);
                }
                Ok(Some(record))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
        }
    }

    fn write_record(&self, scope: &TrustScope, record: &TrustRecord) -> Result<()> {
        fs::create_dir_all(&self.directory)
            .with_context(|| format!("could not create {}", self.directory.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700));
        }
        let path = self.record_path(scope);
        let mut temp = NamedTempFile::new_in(&self.directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = temp
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600));
        }
        let json = serde_json::to_string_pretty(record)?;
        temp.write_all(json.as_bytes())?;
        temp.write_all(b"\n")?;
        temp.as_file().sync_all()?;
        temp.persist(&path)
            .map_err(|error| error.error)
            .with_context(|| format!("could not save trust record at {}", path.display()))?;
        Ok(())
    }

    pub fn status(&self, scope: &TrustScope, target: &ResolvedTarget) -> Result<TrustStatus> {
        let Some(record) = self.read_record(scope)? else {
            return Ok(TrustStatus::Untrusted);
        };
        let Some(existing) = record.targets.get(&target.name) else {
            return Ok(TrustStatus::Untrusted);
        };
        if existing.digest == target.digest() {
            Ok(TrustStatus::Trusted)
        } else {
            Ok(TrustStatus::Changed {
                previous_account_id: existing.account_id.clone(),
                previous_role: existing.role.clone(),
            })
        }
    }

    pub fn approve(&self, scope: &TrustScope, targets: &[&ResolvedTarget]) -> Result<()> {
        let mut record = self.read_record(scope)?.unwrap_or_else(|| TrustRecord {
            version: 1,
            config_path: scope.display_path.clone(),
            targets: BTreeMap::new(),
        });
        record.config_path = scope.display_path.clone();
        let now: DateTime<Utc> = Utc::now();
        let approved_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        for target in targets {
            record.targets.insert(
                target.name.clone(),
                ApprovedTarget {
                    digest: target.digest(),
                    account_id: target.account_id.clone(),
                    role: target.role.clone(),
                    region: target.region.clone(),
                    start_url: target.start_url.clone(),
                    approved_at: approved_at.clone(),
                },
            );
        }
        self.write_record(scope, &record)
    }

    pub fn revoke(&self, scope: &TrustScope, target_name: Option<&str>) -> Result<bool> {
        let Some(mut record) = self.read_record(scope)? else {
            return Ok(false);
        };
        match target_name {
            Some(name) => {
                let removed = record.targets.remove(name).is_some();
                if !removed {
                    return Ok(false);
                }
                if record.targets.is_empty() {
                    let _ = fs::remove_file(self.record_path(scope));
                } else {
                    self.write_record(scope, &record)?;
                }
                Ok(true)
            }
            None => {
                fs::remove_file(self.record_path(scope))?;
                Ok(true)
            }
        }
    }
}

fn sha256_hex(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))
}

pub fn print_target_summary(
    output: &mut impl Write,
    target: &ResolvedTarget,
    status: &TrustStatus,
) -> io::Result<()> {
    let label = match status {
        TrustStatus::Trusted => "trusted",
        TrustStatus::Untrusted => "untrusted",
        TrustStatus::Changed { .. } => "changed",
    };
    writeln!(output, "  {} [{}]", platform::display(&target.name), label)?;
    writeln!(
        output,
        "    Account:    {}",
        platform::display(&target.account_id)
    )?;
    if let Some(role) = &target.role {
        writeln!(output, "    Role:       {}", platform::display(role))?;
    }
    if let Some(region) = &target.region {
        writeln!(output, "    Region:     {}", platform::display(region))?;
    }
    if let Some(start_url) = &target.start_url {
        writeln!(output, "    Start URL:  {}", platform::display(start_url))?;
    }
    if let Some(sso_region) = &target.sso_region {
        writeln!(output, "    SSO Region: {}", platform::display(sso_region))?;
    }
    if let TrustStatus::Changed {
        previous_account_id,
        previous_role,
    } = status
    {
        writeln!(
            output,
            "    Previous:   {} ({})",
            platform::display(previous_account_id),
            platform::display(previous_role.as_deref().unwrap_or("unspecified role"))
        )?;
    }
    writeln!(output)
}

/// Discover `awsesh.toml` from `cwd`, look up `target_name`, and verify (or interactively
/// prompt on a TTY for) worktree-aware trust approval.
pub fn resolve_trusted_target(
    data_dir: &Path,
    cwd: &Path,
    target_name: &str,
) -> Result<std::result::Result<(ProjectConfig, ResolvedTarget), i32>> {
    let Some(config) = ProjectConfig::discover(cwd)? else {
        let status = platform::failure(&format!(
            "No {PROJECT_CONFIG_FILE} found in {} or any parent directory.",
            platform::display(&cwd.to_string_lossy())
        ));
        eprintln!("Add an {PROJECT_CONFIG_FILE} file or pass --account-id <12-digit-id> directly.");
        return Ok(Err(status));
    };
    let Some(target) = config.target(target_name).cloned() else {
        let status = platform::failure(&format!(
            "Target '{}' not found in {}.",
            platform::display(target_name),
            platform::display(&config.path.to_string_lossy())
        ));
        let available = config
            .targets
            .keys()
            .map(|key| platform::display(key))
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("Available targets: {available}");
        return Ok(Err(status));
    };

    let store = TrustStore::new(data_dir);
    let trust_status = store.status(&config.scope, &target)?;
    if trust_status != TrustStatus::Trusted {
        if io::stdin().is_terminal() && io::stderr().is_terminal() {
            let mut stderr = io::stderr().lock();
            match &trust_status {
                TrustStatus::Untrusted => writeln!(
                    stderr,
                    "Target '{}' in {} is not yet trusted:\n",
                    platform::display(&target.name),
                    platform::display(&config.scope.display_path)
                )?,
                TrustStatus::Changed { .. } => writeln!(
                    stderr,
                    "Target '{}' in {} has changed since it was last trusted:\n",
                    platform::display(&target.name),
                    platform::display(&config.scope.display_path)
                )?,
                TrustStatus::Trusted => {}
            }
            print_target_summary(&mut stderr, &target, &trust_status)?;
            write!(
                stderr,
                "Trust target '{}'? [y/N] ",
                platform::display(&target.name)
            )?;
            stderr.flush()?;
            drop(stderr);
            let mut response = String::new();
            io::stdin().read_line(&mut response)?;
            let answer = response.trim().to_ascii_lowercase();
            if !matches!(answer.as_str(), "y" | "yes") {
                eprintln!(
                    "Aborted; target '{}' was not trusted.",
                    platform::display(&target.name)
                );
                return Ok(Err(1));
            }
            store.approve(&config.scope, &[&target])?;
        } else {
            let reason = match trust_status {
                TrustStatus::Changed { .. } => "has changed since it was last approved",
                _ => "is not trusted yet",
            };
            let status = platform::failure(&format!(
                "Target '{}' in {} {reason}.",
                platform::display(&target.name),
                platform::display(&config.scope.display_path)
            ));
            eprintln!(
                "Run 'awsesh trust' in a terminal to review and approve targets for this repository."
            );
            return Ok(Err(status));
        }
    }

    Ok(Ok((config, target)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_defaults_and_target_overrides() {
        let root = tempdir().expect("temp dir");
        let path = root.path().join("awsesh.toml");
        fs::write(
            &path,
            r#"
[defaults]
start_url = "https://my-org.awsapps.com/start/"
sso_region = "eu-north-1"
region = "eu-north-1"

[targets.dev]
account_id = "123456789012"
role = "AWSAdministratorAccess"

[targets.prod]
account_id = "987654321098"
role = "ReadOnly"
region = "eu-west-1"
"#,
        )
        .unwrap();

        let config = ProjectConfig::load(&path).expect("load config");
        let dev = config.target("dev").expect("dev target");
        assert_eq!(dev.account_id, "123456789012");
        assert_eq!(dev.role.as_deref(), Some("AWSAdministratorAccess"));
        assert_eq!(dev.region.as_deref(), Some("eu-north-1"));
        assert_eq!(
            dev.start_url.as_deref(),
            Some("https://my-org.awsapps.com/start")
        );
        assert_eq!(dev.sso_region.as_deref(), Some("eu-north-1"));

        let prod = config.target("prod").expect("prod target");
        assert_eq!(prod.region.as_deref(), Some("eu-west-1"));
        assert_eq!(prod.role.as_deref(), Some("ReadOnly"));
    }

    #[test]
    fn rejects_invalid_config_fields() {
        let root = tempdir().expect("temp dir");
        let bad_account = root.path().join("bad-account.toml");
        fs::write(
            &bad_account,
            "[targets.dev]\naccount_id = \"not-12-digits\"\n",
        )
        .unwrap();
        assert!(ProjectConfig::load(&bad_account).is_err());

        let unknown_field = root.path().join("unknown.toml");
        fs::write(
            &unknown_field,
            "[targets.dev]\naccount_id = \"123456789012\"\ncommand = \"rm -rf /\"\n",
        )
        .unwrap();
        assert!(ProjectConfig::load(&unknown_field).is_err());

        let http_url = root.path().join("http.toml");
        fs::write(
            &http_url,
            "[targets.dev]\naccount_id = \"123456789012\"\nstart_url = \"http://insecure.example/start\"\n",
        )
        .unwrap();
        assert!(ProjectConfig::load(&http_url).is_err());

        let bad_role = root.path().join("bad-role.toml");
        fs::write(
            &bad_role,
            "[targets.dev]\naccount_id = \"123456789012\"\nrole = \"Admin\\nEvil\"\n",
        )
        .unwrap();
        assert!(ProjectConfig::load(&bad_role).is_err());
    }

    #[test]
    fn discovers_parent_config_and_stops_at_git_root() {
        let root = tempdir().expect("temp dir");
        // Outer config outside the git repo must NOT be picked up from inside the repo.
        fs::write(
            root.path().join("awsesh.toml"),
            "[targets.outer]\naccount_id = \"111111111111\"\n",
        )
        .unwrap();
        let repo = root.path().join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let nested = repo.join("apps/web");
        fs::create_dir_all(&nested).unwrap();

        assert!(ProjectConfig::discover(&nested).unwrap().is_none());

        fs::write(
            repo.join("awsesh.toml"),
            "[targets.dev]\naccount_id = \"123456789012\"\n",
        )
        .unwrap();
        let found = ProjectConfig::discover(&nested)
            .unwrap()
            .expect("found repo config");
        assert!(found.target("dev").is_some());
        assert!(found.target("outer").is_none());
    }

    #[test]
    fn linked_git_worktree_shares_trust_scope_and_detects_target_changes() {
        let root = tempdir().expect("temp dir");
        let data_dir = root.path().join("data");
        let store = TrustStore::new(&data_dir);

        // Create main repo with real .git directory and worktree metadata.
        let main_repo = root.path().join("monorepo");
        let git_common = main_repo.join(".git");
        let wt_gitdir = git_common.join("worktrees/agent-1");
        fs::create_dir_all(&wt_gitdir).unwrap();
        fs::write(wt_gitdir.join("commondir"), "../..\n").unwrap();

        let toml_v1 = r#"
[defaults]
start_url = "https://my-org.awsapps.com/start"
sso_region = "eu-north-1"
region = "eu-north-1"

[targets.dev]
account_id = "123456789012"
role = "Developer"
"#;
        fs::write(main_repo.join("awsesh.toml"), toml_v1).unwrap();

        // Create linked worktree pointing to .git/worktrees/agent-1.
        let worktree = root.path().join("worktree-agent-1");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", wt_gitdir.display()),
        )
        .unwrap();
        fs::write(worktree.join("awsesh.toml"), toml_v1).unwrap();

        let main_cfg = ProjectConfig::discover(&main_repo).unwrap().unwrap();
        let wt_cfg = ProjectConfig::discover(&worktree).unwrap().unwrap();
        assert_eq!(main_cfg.scope, wt_cfg.scope);

        let main_dev = main_cfg.target("dev").unwrap();
        let wt_dev = wt_cfg.target("dev").unwrap();
        assert_eq!(
            store.status(&wt_cfg.scope, wt_dev).unwrap(),
            TrustStatus::Untrusted
        );

        // Approve once in the main repo -> linked worktree is immediately trusted!
        store.approve(&main_cfg.scope, &[main_dev]).unwrap();
        assert_eq!(
            store.status(&wt_cfg.scope, wt_dev).unwrap(),
            TrustStatus::Trusted
        );

        // If an agent or PR edits the target in the worktree to point to prod, trust fails!
        fs::write(
            worktree.join("awsesh.toml"),
            toml_v1.replace("123456789012", "999999999999"),
        )
        .unwrap();
        let tampered_cfg = ProjectConfig::discover(&worktree).unwrap().unwrap();
        let tampered_dev = tampered_cfg.target("dev").unwrap();
        assert_eq!(
            store.status(&tampered_cfg.scope, tampered_dev).unwrap(),
            TrustStatus::Changed {
                previous_account_id: "123456789012".into(),
                previous_role: Some("Developer".into()),
            }
        );
    }
}
