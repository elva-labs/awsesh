use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Local, Utc};
use icu_collator::{Collator, CollatorBorrowed};
use serde::Serialize;
use std::{
    env,
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

/// Match the original terminal's default locale comparison for displayed names.
pub fn display_collation() -> &'static CollatorBorrowed<'static> {
    static COLLATION: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    COLLATION.get_or_init(|| {
        Collator::try_new(Default::default(), Default::default())
            .expect("default collation is available in compiled ICU data")
    })
}

/// Resolve the credentials directory from the application's `config.json`,
/// falling back to the current user's `.aws` directory.
pub fn aws_directory(config: &Path) -> sesh_credentials::Result<PathBuf> {
    if let Some(directory) = wsl_directory(config) {
        return Ok(directory);
    }
    env::home_dir()
        .map(|home| home.join(".aws"))
        .ok_or_else(|| {
            sesh_credentials::Error::Invalid(
                "Cannot resolve the AWS directory without a home directory".into(),
            )
        })
}

#[cfg(not(windows))]
fn wsl_directory(_config: &Path) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn wsl_directory(config: &Path) -> Option<PathBuf> {
    use std::{fs, sync::OnceLock};

    static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
    let settings =
        serde_json::from_slice::<serde_json::Value>(&fs::read(config.join("config.json")).ok()?)
            .ok()?;
    if settings["useWslCredentials"].as_bool() != Some(true) {
        return None;
    }
    DIRECTORY
        .get_or_init(|| {
            let result = Command::new("wsl")
                .args(["sh", "-c", "wslpath -w ~/.aws"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            if !result.status.success() {
                return None;
            }
            let bytes = &result.stdout;
            let path = if bytes.starts_with(&[0xff, 0xfe]) || bytes.contains(&0) {
                let bytes = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
                let units: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units).ok()?
            } else {
                String::from_utf8(result.stdout).ok()?
            };
            let path = path.trim();
            (!path.is_empty()).then(|| PathBuf::from(path))
        })
        .clone()
}

pub fn display(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                '�'
            } else {
                character
            }
        })
        .collect()
}

pub fn paint(style: &str, text: &str) -> String {
    let enabled =
        env::var_os("NO_COLOR").is_none() && (io::stdout().is_terminal() || present("FORCE_COLOR"));
    if enabled {
        format!("\x1b[{style}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

pub fn info(message: &str) {
    println!("{}", paint("34", message));
}

pub fn success(message: &str) {
    println!("{}", paint("32", message));
}

pub fn failure(message: &str) -> i32 {
    eprintln!("{}", paint("31", message));
    1
}

pub fn key_value(key: &str, value: &str, indent: usize) {
    println!("{:indent$}{} {value}", "", paint("90", &format!("{key}:")));
}

pub fn json(value: &impl Serialize) -> Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, value)?;
    writeln!(output)?;
    Ok(())
}

pub fn local_date(date: DateTime<Utc>) -> String {
    date.with_timezone(&Local)
        .format("%-m/%-d/%Y, %-I:%M:%S %p")
        .to_string()
}

fn present(variable: &str) -> bool {
    env::var_os(variable).is_some_and(|value| !value.is_empty())
}

fn desktop_opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    }
}

pub fn open_path(label: &str, path: &Path) -> Result<i32> {
    info(&format!(
        "Opening {label} folder: {}",
        display(&path.to_string_lossy())
    ));
    let program = ["EDITOR", "VISUAL"]
        .iter()
        .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()))
        .unwrap_or_else(|| {
            println!(
                "{}",
                paint(
                    "33",
                    "No $EDITOR or $VISUAL set. Set one with: export EDITOR=nvim"
                )
            );
            info("Falling back to system file manager...");
            if cfg!(windows) {
                "explorer"
            } else {
                desktop_opener()
            }
            .into()
        });
    io::stdout().flush()?;
    Command::new(program).arg(path).status()?;
    Ok(0)
}

/// Run the CLI's `tui-eval` entry point with the interface on stderr and copy
/// the captured shell exports to stdout only after a successful exit.
pub fn run_picker_eval(session: Option<&str>) -> Result<i32> {
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "the account picker needs an interactive terminal"
    );
    let mut capture = tempfile::NamedTempFile::new()?;
    let mut child = Command::new(env::current_exe()?);
    child.arg("tui-eval").arg(capture.path());
    if let Some(session) = session {
        child.arg(format!("--session={session}"));
    }
    let status = child.stdout(Stdio::from(io::stderr())).status()?;
    if status.success() {
        let mut script = String::new();
        capture.read_to_string(&mut script)?;
        io::stdout().lock().write_all(script.as_bytes())?;
    }
    Ok(status.code().unwrap_or(1))
}

pub fn open_browser(url: &str) -> bool {
    if present("AWSESH_NO_BROWSER")
        || present("CI")
        || (cfg!(target_os = "linux") && !present("DISPLAY") && !present("WAYLAND_DISPLAY"))
        || !(url.starts_with("https://") || url.starts_with("http://"))
    {
        return false;
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new(desktop_opener())
    };
    let Ok(mut child) = command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    true
}

pub fn copy_to_clipboard(text: &str) -> bool {
    fn copy(program: &str, args: &[&str], text: &str) -> bool {
        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let written = child
            .stdin
            .take()
            .is_some_and(|mut input| input.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|status| status.success()) && written
    }

    if cfg!(target_os = "macos") {
        copy("pbcopy", &[], text)
    } else if cfg!(windows) {
        copy(
            "powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false); Set-Clipboard -Value ([Console]::In.ReadToEnd()) -ErrorAction Stop",
            ],
            text,
        )
    } else if cfg!(target_os = "linux") {
        (present("WAYLAND_DISPLAY") && copy("wl-copy", &[], text))
            || copy("xclip", &["-selection", "clipboard"], text)
            || copy("xsel", &["--clipboard", "--input"], text)
    } else {
        false
    }
}

pub fn choose<'a, T>(
    label: &str,
    options: &'a [T],
    show: impl Fn(&T) -> String,
    quiet: bool,
) -> Result<Option<&'a T>> {
    let mut output: Box<dyn Write> = if quiet {
        Box::new(io::stderr().lock())
    } else {
        Box::new(io::stdout().lock())
    };
    if !io::stdin().is_terminal()
        || !(if quiet {
            io::stderr().is_terminal()
        } else {
            io::stdout().is_terminal()
        })
    {
        return Err(anyhow!(
            "Select {label} in a terminal or specify it on the command line."
        ));
    }
    writeln!(output, "Select {label}:")?;
    for (index, option) in options.iter().enumerate() {
        writeln!(output, "  {}. {}", index + 1, display(&show(option)))?;
    }
    loop {
        write!(output, "Number (Enter to cancel): ")?;
        output.flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        let value = line.trim();
        if value.is_empty() {
            return Ok(None);
        }
        if let Some(option) = value
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| options.get(index))
        {
            return Ok(Some(option));
        }
    }
}
