use anyhow::{Result, ensure};
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

pub(crate) fn start_url(value: &str) -> Result<()> {
    let url = Url::parse(value)?;
    ensure!(
        url.scheme() == "https" && url.username().is_empty() && url.password().is_none(),
        "SSO start URL must use HTTPS"
    );
    Ok(())
}

pub(crate) fn region(value: &str) -> Result<()> {
    static REGION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A[a-z]{2}(?:-[a-z]+)+-[0-9]+\z").unwrap());
    ensure!(REGION.is_match(value), "Invalid AWS region");
    Ok(())
}

pub(crate) fn group(value: &str) -> Result<()> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[^\p{C}]{1,64}\z").unwrap());
    ensure!(
        value == value.trim() && GROUP.is_match(value),
        "Group names must be 1–64 characters without leading or trailing spaces"
    );
    Ok(())
}

pub(crate) fn profile(value: &str) -> Result<()> {
    static PROFILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,128}\z").unwrap());
    ensure!(
        value.is_empty() || PROFILE.is_match(value),
        "Invalid CLI profile name"
    );
    Ok(())
}
