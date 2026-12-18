use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    path::Path,
    process::Command,
};

pub struct Script {
    fish: bool,
    lines: Vec<String>,
}

impl Script {
    pub fn new() -> Self {
        Self {
            fish: env::var_os("SHELL")
                .is_some_and(|shell| Path::new(&shell).file_name() == Some(OsStr::new("fish"))),
            lines: Vec::new(),
        }
    }

    pub fn unset(&mut self, name: &str) {
        self.lines.push(if self.fish {
            format!("set -e {name};")
        } else {
            format!("unset {name};")
        });
    }

    pub fn export(&mut self, name: &str, value: &str) {
        self.lines.push(if self.fish {
            let quoted = value.replace('\\', "\\\\").replace('\'', "\\'");
            format!("set -gx {name} '{quoted}';")
        } else {
            let quoted = value.replace('\'', "'\"'\"'");
            format!("export {name}='{quoted}';")
        });
    }

    pub fn finish(self) -> String {
        self.lines.join("\n")
    }
}

pub fn execute(program: &OsStr, args: &[impl AsRef<OsStr>]) -> anyhow::Result<i32> {
    let mut command = Command::new(program);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        Ok(command.status()?.code().unwrap_or(1))
    }
}

pub fn execute_with_env(
    program: &OsStr,
    args: &[impl AsRef<OsStr>],
    environment: &BTreeMap<OsString, OsString>,
) -> anyhow::Result<i32> {
    let mut command = Command::new(program);
    command.args(args).env_clear().envs(environment);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        Ok(command.status()?.code().unwrap_or(1))
    }
}

pub fn opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "rundll32"
    } else {
        "xdg-open"
    }
}

pub fn open_browser(url: &str) -> anyhow::Result<()> {
    use anyhow::ensure;
    let variable_set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
    let disabled = variable_set("AWSESH_NO_BROWSER") || variable_set("CI");
    let headless =
        cfg!(target_os = "linux") && !variable_set("DISPLAY") && !variable_set("WAYLAND_DISPLAY");
    ensure!(!disabled && !headless, "browser opening is unavailable");
    ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "invalid browser URL"
    );
    let mut command = Command::new(opener());
    if cfg!(target_os = "windows") {
        command.arg("url.dll,FileProtocolHandler");
    }
    let status = command
        .arg(url)
        .stdout(std::process::Stdio::null())
        .status()?;
    ensure!(status.success(), "could not open the browser");
    Ok(())
}
