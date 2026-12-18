use crate::platform;
use anyhow::Result;
use sesh_sso::{Account, AwsClient};
use sesh_storage::{Session, Storage, TokenCache};

#[derive(Clone, Debug)]
pub struct AccountQuery<'a> {
    pub account_id: &'a str,
    pub start_url: Option<&'a str>,
    pub sso_region: Option<&'a str>,
    pub session_name: Option<&'a str>,
}

pub struct ResolvedAccount {
    pub session: Session,
    pub token: TokenCache,
    pub account: Account,
}

#[derive(Debug)]
pub enum ResolveFailure {
    InvalidAccountId(String),
    NoSessions,
    SessionNotFound(String),
    OrganizationNotConfigured {
        start_url: String,
        sso_region: Option<String>,
    },
    NotAuthenticated {
        session_name: String,
    },
    AmbiguousAccount {
        account_id: String,
        matches: Vec<Session>,
    },
    AccountNotFound {
        account_id: String,
        unauthenticated_sessions: Vec<String>,
    },
}

impl ResolveFailure {
    pub fn report(&self, quiet: bool) -> i32 {
        let hint = |message: &str| {
            if quiet {
                eprintln!("{message}");
            } else {
                platform::info(message);
            }
        };
        match self {
            Self::InvalidAccountId(value) => {
                let status = platform::failure(&format!(
                    "Invalid AWS account ID '{}': expected a 12-digit number.",
                    platform::display(value)
                ));
                hint("Example: --account-id 123456789012");
                status
            }
            Self::NoSessions => {
                let status = platform::failure("No SSO sessions configured.");
                hint("Run 'awsesh' to configure an SSO session.");
                status
            }
            Self::SessionNotFound(name) => {
                let status = platform::failure(&format!(
                    "SSO session '{}' not found.",
                    platform::display(name)
                ));
                hint("Run 'awsesh sessions' to see available sessions.");
                status
            }
            Self::OrganizationNotConfigured {
                start_url,
                sso_region,
            } => {
                let description = match sso_region {
                    Some(region) => format!(
                        "{} ({})",
                        platform::display(start_url),
                        platform::display(region)
                    ),
                    None => platform::display(start_url),
                };
                let status = platform::failure(&format!(
                    "No local SSO session configured for {description}."
                ));
                hint(
                    "Run 'awsesh' to add this SSO organization, then authenticate with 'awsesh auth <session>'.",
                );
                status
            }
            Self::NotAuthenticated { session_name } => {
                let name = platform::display(session_name);
                let status = platform::failure(&format!("No valid token found for '{name}'."));
                hint(&format!("Run 'awsesh auth {name}' to authenticate first."));
                status
            }
            Self::AmbiguousAccount {
                account_id,
                matches,
            } => {
                let status = platform::failure(&format!(
                    "Account '{}' matches multiple local SSO sessions.",
                    platform::display(account_id)
                ));
                let details = matches
                    .iter()
                    .map(|session| {
                        format!(
                            "{} ({})",
                            platform::display(&session.name),
                            platform::display(&session.start_url)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                hint(&format!("Matching sessions: {details}"));
                let distinct_urls = matches
                    .iter()
                    .map(|session| normalize_start_url(&session.start_url))
                    .collect::<std::collections::BTreeSet<_>>();
                if distinct_urls.len() > 1 {
                    hint("Pass --start-url <URL> to disambiguate.");
                } else {
                    hint("Pass a specific session name to disambiguate.");
                }
                status
            }
            Self::AccountNotFound {
                account_id,
                unauthenticated_sessions,
            } => {
                let status = platform::failure(&format!(
                    "Account '{}' not found in any configured SSO session.",
                    platform::display(account_id)
                ));
                if !unauthenticated_sessions.is_empty() {
                    let list = unauthenticated_sessions
                        .iter()
                        .map(|name| platform::display(name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    hint(&format!(
                        "Sessions without a valid SSO token (not searched): {list}"
                    ));
                    hint("Run 'awsesh auth <session>' and try again.");
                }
                status
            }
        }
    }
}

pub fn is_valid_account_id(value: &str) -> bool {
    value.len() == 12 && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn normalize_start_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

/// Filter local SSO sessions according to explicit session name, start URL, and SSO region.
pub fn candidate_sessions(
    storage: &Storage,
    query: &AccountQuery<'_>,
) -> Result<std::result::Result<Vec<Session>, ResolveFailure>> {
    if !is_valid_account_id(query.account_id) {
        return Ok(Err(ResolveFailure::InvalidAccountId(
            query.account_id.to_owned(),
        )));
    }
    if let Some(name) = query
        .session_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return match storage.session(name)? {
            Some(session) => Ok(Ok(vec![session])),
            None => Ok(Err(ResolveFailure::SessionNotFound(name.to_owned()))),
        };
    }

    let sessions = storage.sessions()?;
    if sessions.is_empty() {
        return Ok(Err(ResolveFailure::NoSessions));
    }

    let start_url = query
        .start_url
        .map(normalize_start_url)
        .filter(|url| !url.is_empty());
    let sso_region = query
        .sso_region
        .map(str::trim)
        .filter(|region| !region.is_empty());

    let filtered: Vec<Session> = sessions
        .into_iter()
        .filter(|session| {
            start_url
                .as_deref()
                .is_none_or(|expected| normalize_start_url(&session.start_url) == expected)
                && sso_region.is_none_or(|expected| session.sso_region == expected)
        })
        .collect();

    if filtered.is_empty() {
        if let Some(url) = start_url {
            return Ok(Err(ResolveFailure::OrganizationNotConfigured {
                start_url: url,
                sso_region: sso_region.map(ToOwned::to_owned),
            }));
        }
        return Ok(Err(ResolveFailure::NoSessions));
    }

    Ok(Ok(filtered))
}

/// Find cached matches for `account_id` across `candidates` without network I/O.
pub fn find_cached_account_matches(
    storage: &Storage,
    candidates: &[Session],
    account_id: &str,
) -> Result<Vec<(Session, Account)>> {
    let mut matches = Vec::new();
    for session in candidates {
        let Some(cache) = storage.account_cache(&session.name)? else {
            continue;
        };
        if let Some(account) = cache
            .accounts
            .into_iter()
            .find(|account| account.account_id == account_id)
        {
            matches.push((
                session.clone(),
                Account {
                    account_id: account.account_id,
                    name: account.name,
                    roles: account.roles,
                    roles_loaded: account.roles_loaded,
                    region: account.region,
                },
            ));
        }
    }
    Ok(matches)
}

/// Resolve an account ID to `(Session, TokenCache, Account)` using local caches first
/// and falling back to live `list_accounts` queries for authenticated candidate sessions.
pub async fn resolve_account(
    storage: &Storage,
    query: &AccountQuery<'_>,
) -> Result<std::result::Result<ResolvedAccount, ResolveFailure>> {
    let candidates = match candidate_sessions(storage, query)? {
        Ok(candidates) => candidates,
        Err(failure) => return Ok(Err(failure)),
    };

    // Fast path: check local account caches first so we avoid unnecessary API calls.
    let cached = find_cached_account_matches(storage, &candidates, query.account_id)?;
    if cached.len() > 1 {
        return Ok(Err(ResolveFailure::AmbiguousAccount {
            account_id: query.account_id.to_owned(),
            matches: cached.into_iter().map(|(session, _)| session).collect(),
        }));
    }
    if let Some((session, account)) = cached.into_iter().next() {
        let Some(token) = storage.get_token(&session.start_url)? else {
            return Ok(Err(ResolveFailure::NotAuthenticated {
                session_name: session.name,
            }));
        };
        return Ok(Ok(ResolvedAccount {
            session,
            token,
            account,
        }));
    }

    // If narrowed to a single session via --start-url or explicit --session and it isn't
    // authenticated, report that directly instead of saying the account wasn't found.
    if candidates.len() == 1 {
        let session = &candidates[0];
        let Some(token) = storage.get_token(&session.start_url)? else {
            return Ok(Err(ResolveFailure::NotAuthenticated {
                session_name: session.name.clone(),
            }));
        };
        let client = AwsClient::new(&session.sso_region)?;
        let accounts = client.list_accounts(&token.token).await?;
        if let Some(account) = accounts
            .into_iter()
            .find(|account| account.account_id == query.account_id)
        {
            return Ok(Ok(ResolvedAccount {
                session: session.clone(),
                token,
                account,
            }));
        }
        return Ok(Err(ResolveFailure::AccountNotFound {
            account_id: query.account_id.to_owned(),
            unauthenticated_sessions: Vec::new(),
        }));
    }

    // Multiple candidate sessions with cold caches: query those with valid cached tokens.
    let mut live_matches = Vec::new();
    let mut unauthenticated = Vec::new();
    for session in candidates {
        let Some(token) = storage.get_token(&session.start_url)? else {
            unauthenticated.push(session.name);
            continue;
        };
        let client = AwsClient::new(&session.sso_region)?;
        let accounts = client.list_accounts(&token.token).await?;
        if let Some(account) = accounts
            .into_iter()
            .find(|account| account.account_id == query.account_id)
        {
            live_matches.push((session, token, account));
        }
    }

    match live_matches.len() {
        0 => Ok(Err(ResolveFailure::AccountNotFound {
            account_id: query.account_id.to_owned(),
            unauthenticated_sessions: unauthenticated,
        })),
        1 => {
            let (session, token, account) = live_matches.into_iter().next().unwrap();
            Ok(Ok(ResolvedAccount {
                session,
                token,
                account,
            }))
        }
        _ => Ok(Err(ResolveFailure::AmbiguousAccount {
            account_id: query.account_id.to_owned(),
            matches: live_matches
                .into_iter()
                .map(|(session, _, _)| session)
                .collect(),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use sesh_storage::{Account as CachedAccount, AccountCache};
    use tempfile::tempdir;

    fn make_session(name: &str, start_url: &str, sso_region: &str) -> Session {
        Session {
            name: name.into(),
            start_url: start_url.into(),
            sso_region: sso_region.into(),
            default_region: "eu-north-1".into(),
            is_china: None,
        }
    }

    fn cache_account(storage: &Storage, session_name: &str, account_id: &str, name: &str) {
        storage
            .save_account_cache(
                session_name,
                &AccountCache {
                    accounts: vec![CachedAccount {
                        account_id: account_id.into(),
                        name: name.into(),
                        roles: vec!["Admin".into()],
                        roles_loaded: true,
                        region: None,
                    }],
                    last_updated: 1,
                    role_scope: None,
                },
            )
            .expect("save account cache");
    }

    #[test]
    fn validates_12_digit_account_ids() {
        assert!(is_valid_account_id("123456789012"));
        assert!(!is_valid_account_id("12345678901"));
        assert!(!is_valid_account_id("1234567890123"));
        assert!(!is_valid_account_id("12345678901a"));
    }

    #[test]
    fn normalizes_start_urls_without_trailing_slashes() {
        assert_eq!(
            normalize_start_url(" https://my-org.awsapps.com/start/ "),
            "https://my-org.awsapps.com/start"
        );
    }

    #[tokio::test]
    async fn resolves_cached_account_across_sessions_and_disambiguates_with_start_url() {
        let root = tempdir().expect("temp dir");
        let storage = Storage::new(root.path().join("config"), root.path().join("data"));
        let org_a = make_session("org-a", "https://org-a.awsapps.com/start", "eu-north-1");
        let org_b = make_session("org-b", "https://org-b.awsapps.com/start", "us-east-1");
        storage.create_session(&org_a).expect("create org-a");
        storage.create_session(&org_b).expect("create org-b");
        storage
            .save_token(&org_a.start_url, "tok-a", Utc::now() + Duration::hours(1))
            .expect("save tok-a");
        storage
            .save_token(&org_b.start_url, "tok-b", Utc::now() + Duration::hours(1))
            .expect("save tok-b");

        cache_account(&storage, "org-a", "111111111111", "Dev A");
        cache_account(&storage, "org-b", "222222222222", "Dev B");

        // Unique match resolves automatically without --start-url.
        let resolved = resolve_account(
            &storage,
            &AccountQuery {
                account_id: "222222222222",
                start_url: None,
                sso_region: None,
                session_name: None,
            },
        )
        .await
        .unwrap()
        .expect("resolved");
        assert_eq!(resolved.session.name, "org-b");
        assert_eq!(resolved.account.name, "Dev B");

        // Ambiguous match across two orgs fails without --start-url.
        cache_account(&storage, "org-b", "111111111111", "Shared");
        let err = resolve_account(
            &storage,
            &AccountQuery {
                account_id: "111111111111",
                start_url: None,
                sso_region: None,
                session_name: None,
            },
        )
        .await
        .unwrap()
        .err()
        .expect("ambiguous");
        assert!(matches!(err, ResolveFailure::AmbiguousAccount { .. }));

        // Passing --start-url (even with trailing slash) disambiguates cleanly.
        let disambiguated = resolve_account(
            &storage,
            &AccountQuery {
                account_id: "111111111111",
                start_url: Some("https://org-b.awsapps.com/start/"),
                sso_region: None,
                session_name: None,
            },
        )
        .await
        .unwrap()
        .expect("disambiguated");
        assert_eq!(disambiguated.session.name, "org-b");
    }

    #[tokio::test]
    async fn reports_missing_org_and_expired_token() {
        let root = tempdir().expect("temp dir");
        let storage = Storage::new(root.path().join("config"), root.path().join("data"));
        let org_a = make_session("org-a", "https://org-a.awsapps.com/start", "eu-north-1");
        storage.create_session(&org_a).expect("create org-a");
        cache_account(&storage, "org-a", "111111111111", "Dev A");

        let missing_org = resolve_account(
            &storage,
            &AccountQuery {
                account_id: "111111111111",
                start_url: Some("https://unknown.awsapps.com/start"),
                sso_region: None,
                session_name: None,
            },
        )
        .await
        .unwrap()
        .err()
        .expect("missing org");
        assert!(matches!(
            missing_org,
            ResolveFailure::OrganizationNotConfigured { .. }
        ));

        let unauth = resolve_account(
            &storage,
            &AccountQuery {
                account_id: "111111111111",
                start_url: None,
                sso_region: None,
                session_name: None,
            },
        )
        .await
        .unwrap()
        .err()
        .expect("not authenticated");
        assert!(matches!(
            unauth,
            ResolveFailure::NotAuthenticated { ref session_name } if session_name == "org-a"
        ));
    }
}
