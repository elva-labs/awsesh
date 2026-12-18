//! Shared `awsesh.toml` project discovery, validation, serialization, and
//! worktree-aware trust storage used by the CLI, TUI, and Desktop app.

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDraft {
    pub name: String,
    pub account_id: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub sso_region: Option<String>,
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

    pub fn directory(&self) -> PathBuf {
        self.path.parent().unwrap_or(&self.path).to_path_buf()
    }
}

/// Validate, render, and atomically write `<directory>/awsesh.toml`, factoring out
/// shared `start_url` / `sso_region` / `region` values into `[defaults]`.
pub fn write_project_config(directory: &Path, drafts: &[TargetDraft]) -> Result<ProjectConfig> {
    ensure!(
        !drafts.is_empty(),
        "At least one target is required to save {PROJECT_CONFIG_FILE}"
    );
    let canonical_dir = fs::canonicalize(directory)
        .with_context(|| format!("could not resolve directory {}", directory.display()))?;
    ensure!(
        canonical_dir.is_dir(),
        "{} is not a directory",
        canonical_dir.display()
    );

    let mut seen = BTreeSet::new();
    let mut targets = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let name = draft.name.trim().to_owned();
        validate_target_name(&name)?;
        ensure!(seen.insert(name.clone()), "Duplicate target name '{name}'");
        let account_id = draft.account_id.trim().to_owned();
        ensure!(
            is_valid_account_id(&account_id),
            "Target '{name}' has invalid account_id '{account_id}': expected a 12-digit AWS account ID"
        );
        let role = draft
            .role
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(validate_role_name)
            .transpose()?;
        let region = draft
            .region
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(validate_region)
            .transpose()?;
        let start_url = draft
            .start_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(validate_start_url)
            .transpose()?;
        let sso_region = draft
            .sso_region
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(validate_region)
            .transpose()?;
        targets.push(ResolvedTarget {
            name,
            account_id,
            role,
            region,
            start_url,
            sso_region,
        });
    }

    let rendered = render_project_toml(&targets);
    let destination = canonical_dir.join(PROJECT_CONFIG_FILE);
    let mut temp = NamedTempFile::new_in(&canonical_dir)?;
    temp.write_all(rendered.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&destination)
        .map_err(|error| error.error)
        .with_context(|| format!("could not write {}", destination.display()))?;
    ProjectConfig::load(&destination)
}

fn shared_value<'a>(
    targets: &'a [ResolvedTarget],
    extract: impl Fn(&'a ResolvedTarget) -> Option<&'a str>,
) -> Option<&'a str> {
    let first = extract(targets.first()?)?;
    targets
        .iter()
        .all(|target| extract(target) == Some(first))
        .then_some(first)
}

fn toml_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn toml_key(name: &str) -> String {
    if name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        name.to_owned()
    } else {
        toml_string(name)
    }
}

pub fn render_project_toml(targets: &[ResolvedTarget]) -> String {
    let default_start_url = shared_value(targets, |target| target.start_url.as_deref());
    let default_sso_region = shared_value(targets, |target| target.sso_region.as_deref());
    let default_region = shared_value(targets, |target| target.region.as_deref());

    let mut out = String::new();
    if default_start_url.is_some() || default_sso_region.is_some() || default_region.is_some() {
        out.push_str("[defaults]\n");
        if let Some(url) = default_start_url {
            out.push_str(&format!("start_url = {}\n", toml_string(url)));
        }
        if let Some(sso_region) = default_sso_region {
            out.push_str(&format!("sso_region = {}\n", toml_string(sso_region)));
        }
        if let Some(region) = default_region {
            out.push_str(&format!("region = {}\n", toml_string(region)));
        }
    }

    for target in targets {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("[targets.{}]\n", toml_key(&target.name)));
        out.push_str(&format!(
            "account_id = {}\n",
            toml_string(&target.account_id)
        ));
        if let Some(role) = &target.role {
            out.push_str(&format!("role = {}\n", toml_string(role)));
        }
        if let Some(region) = target.region.as_deref()
            && default_region != Some(region)
        {
            out.push_str(&format!("region = {}\n", toml_string(region)));
        }
        if let Some(url) = target.start_url.as_deref()
            && default_start_url != Some(url)
        {
            out.push_str(&format!("start_url = {}\n", toml_string(url)));
        }
        if let Some(sso_region) = target.sso_region.as_deref()
            && default_sso_region != Some(sso_region)
        {
            out.push_str(&format!("sso_region = {}\n", toml_string(sso_region)));
        }
    }
    out
}

pub fn is_valid_account_id(value: &str) -> bool {
    value.len() == 12 && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn normalize_start_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

pub fn validate_role_name(raw: &str) -> Result<String> {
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

pub fn validate_target_name(name: &str) -> Result<()> {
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

pub fn validate_start_url(raw: &str) -> Result<String> {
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

pub fn validate_region(raw: &str) -> Result<String> {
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config_file: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sso_region: Option<String>,
    approved_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTargetSummary {
    pub name: String,
    pub account_id: String,
    pub role: Option<String>,
    pub region: Option<String>,
    pub start_url: Option<String>,
    pub sso_region: Option<String>,
    pub status: String,
    pub previous_account_id: Option<String>,
    pub previous_role: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedProject {
    pub scope_key: String,
    pub name: String,
    pub directory: String,
    pub config_file: Option<String>,
    pub display_path: String,
    pub file_exists: bool,
    pub parse_error: Option<String>,
    pub targets: Vec<ProjectTargetSummary>,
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

    fn record_path_for_key(&self, scope_key: &str) -> PathBuf {
        let prefix = &scope_key[..scope_key.len().min(32)];
        self.directory.join(format!("{prefix}.json"))
    }

    fn record_path(&self, scope: &TrustScope) -> PathBuf {
        self.record_path_for_key(&scope.key)
    }

    fn read_record_at(&self, path: &Path) -> Result<Option<TrustRecord>> {
        match fs::read_to_string(path) {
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

    fn write_record_at(&self, path: &Path, record: &TrustRecord) -> Result<()> {
        fs::create_dir_all(&self.directory)
            .with_context(|| format!("could not create {}", self.directory.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.directory, fs::Permissions::from_mode(0o700));
        }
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
        temp.persist(path)
            .map_err(|error| error.error)
            .with_context(|| format!("could not save trust record at {}", path.display()))?;
        Ok(())
    }

    pub fn status(&self, scope: &TrustScope, target: &ResolvedTarget) -> Result<TrustStatus> {
        let Some(record) = self.read_record_at(&self.record_path(scope))? else {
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
        self.approve_with_file(scope, None, targets)
    }

    pub fn approve_config(
        &self,
        config: &ProjectConfig,
        targets: &[&ResolvedTarget],
    ) -> Result<()> {
        self.approve_with_file(&config.scope, Some(&config.path), targets)
    }

    pub fn approve_with_file(
        &self,
        scope: &TrustScope,
        config_file: Option<&Path>,
        targets: &[&ResolvedTarget],
    ) -> Result<()> {
        let path = self.record_path(scope);
        let mut record = self.read_record_at(&path)?.unwrap_or_else(|| TrustRecord {
            version: 1,
            config_path: scope.display_path.clone(),
            config_file: config_file.map(|file| file.to_string_lossy().into_owned()),
            targets: BTreeMap::new(),
        });
        record.config_path = scope.display_path.clone();
        if let Some(file) = config_file {
            record.config_file = Some(file.to_string_lossy().into_owned());
        }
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
                    sso_region: target.sso_region.clone(),
                    approved_at: approved_at.clone(),
                },
            );
        }
        self.write_record_at(&path, &record)
    }

    pub fn revoke(&self, scope: &TrustScope, target_name: Option<&str>) -> Result<bool> {
        self.revoke_by_scope_key(&scope.key, target_name)
    }

    pub fn revoke_by_scope_key(&self, scope_key: &str, target_name: Option<&str>) -> Result<bool> {
        let path = self.record_path_for_key(scope_key);
        let Some(mut record) = self.read_record_at(&path)? else {
            return Ok(false);
        };
        match target_name {
            Some(name) => {
                let removed = record.targets.remove(name).is_some();
                if !removed {
                    return Ok(false);
                }
                if record.targets.is_empty() {
                    let _ = fs::remove_file(&path);
                } else {
                    self.write_record_at(&path, &record)?;
                }
                Ok(true)
            }
            None => {
                fs::remove_file(&path)?;
                Ok(true)
            }
        }
    }

    /// List every trusted project recorded in local storage, re-evaluating live
    /// `awsesh.toml` files on disk when present.
    pub fn list_projects(&self) -> Result<Vec<TrustedProject>> {
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("could not read {}", self.directory.display()));
            }
        };

        let mut projects = Vec::new();
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(scope_key) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            let Ok(Some(record)) = self.read_record_at(&path) else {
                continue;
            };
            projects.push(self.summarize_record(scope_key, record));
        }

        projects.sort_by(|left, right| {
            left.name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
                .then_with(|| left.directory.cmp(&right.directory))
        });
        Ok(projects)
    }

    pub fn summarize_config(&self, config: &ProjectConfig) -> Result<TrustedProject> {
        let dir = config.directory();
        let name = project_display_name(&dir, &config.scope.display_path);
        let mut targets = Vec::with_capacity(config.targets.len());
        for target in config.targets.values() {
            let status = self.status(&config.scope, target)?;
            targets.push(target_summary(target, status));
        }
        Ok(TrustedProject {
            scope_key: config.scope.key[..config.scope.key.len().min(32)].to_owned(),
            name,
            directory: dir.to_string_lossy().into_owned(),
            config_file: Some(config.path.to_string_lossy().into_owned()),
            display_path: config.scope.display_path.clone(),
            file_exists: true,
            parse_error: None,
            targets,
        })
    }

    fn summarize_record(&self, scope_key: String, record: TrustRecord) -> TrustedProject {
        let config_path = record.config_file.as_deref().map(PathBuf::from);
        if let Some(ref file) = config_path {
            if fs::symlink_metadata(file).is_ok() {
                match ProjectConfig::load(file) {
                    Ok(config) => {
                        let dir = config.directory();
                        let name = project_display_name(&dir, &config.scope.display_path);
                        let targets = config
                            .targets
                            .values()
                            .map(|target| {
                                let status = match record.targets.get(&target.name) {
                                    None => TrustStatus::Untrusted,
                                    Some(existing) if existing.digest == target.digest() => {
                                        TrustStatus::Trusted
                                    }
                                    Some(existing) => TrustStatus::Changed {
                                        previous_account_id: existing.account_id.clone(),
                                        previous_role: existing.role.clone(),
                                    },
                                };
                                target_summary(target, status)
                            })
                            .collect();
                        return TrustedProject {
                            scope_key,
                            name,
                            directory: dir.to_string_lossy().into_owned(),
                            config_file: Some(config.path.to_string_lossy().into_owned()),
                            display_path: record.config_path,
                            file_exists: true,
                            parse_error: None,
                            targets,
                        };
                    }
                    Err(error) => {
                        let dir = file.parent().unwrap_or(file);
                        let targets = saved_targets(&record);
                        return TrustedProject {
                            scope_key,
                            name: project_display_name(dir, &record.config_path),
                            directory: dir.to_string_lossy().into_owned(),
                            config_file: record.config_file,
                            display_path: record.config_path,
                            file_exists: true,
                            parse_error: Some(format!("{error:#}")),
                            targets,
                        };
                    }
                }
            }
        }

        let directory = config_path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_else(|| record.config_path.clone());
        let name = config_path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| project_display_name(dir, &record.config_path))
            .unwrap_or_else(|| record.config_path.clone());

        let targets = saved_targets(&record);
        TrustedProject {
            scope_key,
            name,
            directory,
            config_file: record.config_file,
            display_path: record.config_path,
            file_exists: false,
            parse_error: None,
            targets,
        }
    }
}

fn target_summary(target: &ResolvedTarget, status: TrustStatus) -> ProjectTargetSummary {
    let (label, previous_account_id, previous_role) = match status {
        TrustStatus::Trusted => ("trusted".into(), None, None),
        TrustStatus::Untrusted => ("untrusted".into(), None, None),
        TrustStatus::Changed {
            previous_account_id,
            previous_role,
        } => ("changed".into(), Some(previous_account_id), previous_role),
    };
    ProjectTargetSummary {
        name: target.name.clone(),
        account_id: target.account_id.clone(),
        role: target.role.clone(),
        region: target.region.clone(),
        start_url: target.start_url.clone(),
        sso_region: target.sso_region.clone(),
        status: label,
        previous_account_id,
        previous_role,
    }
}

fn saved_targets(record: &TrustRecord) -> Vec<ProjectTargetSummary> {
    record
        .targets
        .iter()
        .map(|(name, target)| ProjectTargetSummary {
            name: name.clone(),
            account_id: target.account_id.clone(),
            role: target.role.clone(),
            region: target.region.clone(),
            start_url: target.start_url.clone(),
            sso_region: target.sso_region.clone(),
            status: "trusted".into(),
            previous_account_id: None,
            previous_role: None,
        })
        .collect()
}

fn project_display_name(dir: &Path, fallback: &str) -> String {
    dir.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.to_owned())
}

fn sha256_hex(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn write_load_trust_and_list_round_trip() {
        let root = tempdir().expect("temp dir");
        let repo = root.path().join("my-monorepo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let store = TrustStore::new(&root.path().join("data"));

        let config = write_project_config(
            &repo,
            &[
                TargetDraft {
                    name: "dev".into(),
                    account_id: "123456789012".into(),
                    role: Some("AWSAdministratorAccess".into()),
                    region: Some("eu-north-1".into()),
                    start_url: Some("https://my-org.awsapps.com/start/".into()),
                    sso_region: Some("eu-north-1".into()),
                },
                TargetDraft {
                    name: "prod".into(),
                    account_id: "987654321098".into(),
                    role: Some("ReadOnly".into()),
                    region: Some("eu-west-1".into()),
                    start_url: Some("https://my-org.awsapps.com/start".into()),
                    sso_region: Some("eu-north-1".into()),
                },
            ],
        )
        .expect("write awsesh.toml");

        let written = fs::read_to_string(repo.join("awsesh.toml")).unwrap();
        assert!(written.contains("[defaults]"));
        assert!(written.contains("start_url = \"https://my-org.awsapps.com/start\""));
        assert!(written.contains("[targets.dev]"));
        assert!(written.contains("[targets.prod]"));

        let all: Vec<&ResolvedTarget> = config.targets.values().collect();
        store.approve_config(&config, &all).unwrap();

        let listed = store.list_projects().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "my-monorepo");
        assert!(listed[0].file_exists);
        assert_eq!(listed[0].targets.len(), 2);
        assert!(listed[0].targets.iter().all(|t| t.status == "trusted"));

        // Revoke by scope key removes it cleanly.
        assert!(
            store
                .revoke_by_scope_key(&listed[0].scope_key, None)
                .unwrap()
        );
        assert!(store.list_projects().unwrap().is_empty());
    }
}
