use crate::updater_release::{desktop_asset, validate_version};
use anyhow::{Context, Result};

/// Stages an update and starts a separate process that waits for the desktop to quit.
pub async fn install(version: &str) -> Result<()> {
    validate_version(version)?;
    let asset = desktop_asset().context("Updates are not available on this platform")?;
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    ))]
    return native::install(version, asset).await;
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    )))]
    {
        let _ = asset;
        anyhow::bail!("Updates are not available on this platform")
    }
}

/// Called once the desktop has started successfully, so the swap can discard its backup.
pub fn confirm_launch() {
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    ))]
    native::confirm_launch();
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(windows, target_arch = "x86_64")
))]
mod native {
    use crate::{update::VERSION, updater_release::download_release};
    use anyhow::{Context, Result, bail, ensure};
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{Command, Output, Stdio},
    };

    const PACKAGED_BUILD: &str = "Updates can only be installed from a packaged Sesh build";

    pub async fn install(version: &str, asset: &str) -> Result<()> {
        let executable =
            env::current_exe().context("Could not locate the running Sesh executable")?;
        let target = platform::target(&executable).context(PACKAGED_BUILD)?;
        platform::validate_target(&executable, target)?;
        let root = staging_directory(&platform::staging_parent(target)?)?;
        let archive = download_release(version, asset, root.path()).await?;
        let extracted = root.path().join("staged");
        fs::create_dir(&extracted).context("Could not create the update extraction directory")?;
        let staged = platform::extract(&archive, &extracted, target, version)?;
        fs::remove_file(archive).context("Could not remove the downloaded archive")?;
        platform::start_swap(
            target,
            &staged,
            root.path(),
            &platform::marker(target),
            version,
        )?;
        // The detached swap owns the staging directory after it has accepted the handoff.
        let _ = root.keep();
        Ok(())
    }

    fn staging_directory(parent: &Path) -> Result<tempfile::TempDir> {
        let mut builder = tempfile::Builder::new();
        builder.prefix(".sesh-update-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        builder
            .tempdir_in(parent)
            .context("Could not create the update staging directory")
    }

    pub fn confirm_launch() {
        let Ok(executable) = env::current_exe() else {
            return;
        };
        let Some(target) = platform::target(&executable) else {
            return;
        };
        remove_marker(&platform::marker(target), VERSION);
        remove_legacy_marker(target, &platform::legacy_marker());
    }

    fn remove_legacy_marker(target: &Path, marker: &Path) {
        if fs::symlink_metadata(marker).is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.len() == 0
                && metadata
                    .modified()
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age <= std::time::Duration::from_secs(60))
        }) && platform::has_legacy_backup(target)
        {
            remove_marker(marker, "");
        }
    }

    fn remove_marker(path: &Path, version: &str) {
        if fs::symlink_metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == version.len() as u64)
            && fs::read_to_string(path).is_ok_and(|contents| contents == version)
        {
            let _ = fs::remove_file(path);
        }
    }

    fn writable(path: &Path) -> bool {
        tempfile::NamedTempFile::new_in(path)
            .and_then(|probe| probe.close())
            .is_ok()
    }

    fn require_writable(
        directories: &[&Path],
        update_command: &str,
        writable: impl Fn(&Path) -> bool,
    ) -> Result<()> {
        ensure!(
            directories.iter().all(|directory| writable(directory)),
            "Sesh cannot replace itself here. Update with: {update_command}"
        );
        Ok(())
    }

    fn isolated(command: &mut Command) -> &mut Command {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
    }

    fn run(command: &mut Command) -> Result<Output> {
        let program = PathBuf::from(command.get_program());
        let output = command
            .output()
            .with_context(|| format!("Could not run {}", program.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = stderr.trim();
            if message.is_empty() {
                bail!("{} failed: {}", program.display(), output.status);
            }
            bail!("{} failed: {message}", program.display());
        }
        Ok(output)
    }

    #[cfg(target_os = "macos")]
    mod platform {
        use super::*;
        use std::os::unix::process::CommandExt;

        const BUNDLE_ID: &str = "se.elva.awsesh.desktop";
        const BREW_COMMAND: &str = "brew upgrade --cask awsesh-desktop";
        const SWAP: &str = include_str!("../update/macos-swap.sh");

        pub fn target(executable: &Path) -> Option<&Path> {
            let binaries = executable.parent()?;
            let contents = binaries.parent()?;
            let bundle = contents.parent()?;
            (executable.file_name()? == "sesh"
                && binaries.file_name()? == "MacOS"
                && contents.file_name()? == "Contents"
                && bundle.extension()? == "app"
                && fs::symlink_metadata(bundle).is_ok_and(|metadata| metadata.is_dir())
                && contents.join("Info.plist").is_file())
            .then_some(bundle)
        }

        pub fn validate_target(_executable: &Path, target: &Path) -> Result<()> {
            ensure!(
                plist_field(target, "CFBundleIdentifier", run)? == BUNDLE_ID,
                "{PACKAGED_BUILD}"
            );
            require_writable(&[&staging_parent(target)?, target], BREW_COMMAND, writable)
        }

        // Keep the new and previous bundles on the same filesystem for atomic renames.
        pub fn staging_parent(target: &Path) -> Result<PathBuf> {
            target
                .parent()
                .map(Path::to_path_buf)
                .context(PACKAGED_BUILD)
        }

        pub fn marker(target: &Path) -> PathBuf {
            let mut path = target.as_os_str().to_os_string();
            path.push(".sesh-update-pending");
            PathBuf::from(path)
        }

        pub fn legacy_marker() -> PathBuf {
            ["TMPDIR", "TMP", "TEMP"]
                .into_iter()
                .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()))
                .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
                .join("sesh-update-pending")
        }

        pub fn has_legacy_backup(target: &Path) -> bool {
            let Some(parent) = target.parent() else {
                return false;
            };
            let previous = parent.join(".sesh-update-previous.app");
            target.file_name().is_some_and(|name| name == "Sesh.app")
                && previous.join("Contents/MacOS/awsesh-sdk").is_file()
                && plist_field(&previous, "CFBundleIdentifier", run).is_ok_and(|id| id == BUNDLE_ID)
                && plist_field(target, "CFBundleIdentifier", run).is_ok_and(|id| id == BUNDLE_ID)
                && plist_field(target, "AWSESHReleaseVersion", run)
                    .is_ok_and(|version| version == VERSION)
        }

        fn plist_field(
            bundle: &Path,
            key: &str,
            execute: impl Fn(&mut Command) -> Result<Output>,
        ) -> Result<String> {
            let output = execute(
                Command::new("/usr/bin/plutil")
                    .args(["-extract", key, "raw", "-o", "-"])
                    .arg(bundle.join("Contents/Info.plist")),
            )?;
            Ok(String::from_utf8(output.stdout)?.trim().to_owned())
        }

        fn team_identifier(
            bundle: &Path,
            execute: impl Fn(&mut Command) -> Result<Output>,
        ) -> Result<Option<String>> {
            let output = execute(
                Command::new("/usr/bin/codesign")
                    .args(["-dv", "--verbose=2"])
                    .arg(bundle),
            )?;
            Ok(String::from_utf8_lossy(&output.stderr)
                .lines()
                .find_map(|line| line.strip_prefix("TeamIdentifier="))
                .filter(|team| !team.is_empty() && *team != "not set")
                .map(str::to_owned))
        }

        pub fn extract(
            archive: &Path,
            extracted: &Path,
            target: &Path,
            version: &str,
        ) -> Result<PathBuf> {
            run(Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(archive)
                .arg(extracted))?;
            let staged = extracted.join("Sesh.app");
            verify_bundle(&staged, target, version, run)?;
            Ok(staged)
        }

        fn verify_bundle(
            staged: &Path,
            target: &Path,
            version: &str,
            execute: impl Fn(&mut Command) -> Result<Output>,
        ) -> Result<()> {
            ensure!(
                fs::symlink_metadata(staged).is_ok_and(|metadata| metadata.is_dir())
                    && plist_field(staged, "CFBundleIdentifier", &execute)? == BUNDLE_ID
                    && plist_field(staged, "AWSESHReleaseVersion", &execute)? == version
                    && plist_field(staged, "CFBundleExecutable", &execute)? == "sesh"
                    && staged.join("Contents/MacOS/sesh").is_file(),
                "The downloaded update is not the expected Sesh release"
            );
            execute(
                Command::new("/usr/bin/codesign")
                    .args(["--verify", "--deep", "--strict"])
                    .arg(staged),
            )?;
            execute(
                Command::new("/usr/sbin/spctl")
                    .args(["--assess", "--type", "execute"])
                    .arg(staged),
            )?;
            if let Some(team) = team_identifier(target, &execute)? {
                ensure!(
                    team_identifier(staged, execute)?.as_deref() == Some(team.as_str()),
                    "The downloaded update is signed by a different developer"
                );
            }
            Ok(())
        }

        pub fn start_swap(
            target: &Path,
            staged: &Path,
            root: &Path,
            marker: &Path,
            version: &str,
        ) -> Result<()> {
            let script = root.join("swap.sh");
            fs::write(&script, SWAP).context("Could not write the update script")?;
            isolated(
                Command::new("/bin/sh")
                    .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
                    .arg(script)
                    .arg(std::process::id().to_string())
                    .arg(target)
                    .arg(staged)
                    .arg(root)
                    .arg(marker)
                    .arg(version)
                    .process_group(0),
            )
            .spawn()
            .context("Could not start the update script")?;
            Ok(())
        }

        #[cfg(test)]
        mod tests {
            use super::*;
            use std::os::unix::process::ExitStatusExt;
            use std::{cell::RefCell, process::ExitStatus};

            fn bundle(path: &Path, id: &str, version: &str, executable: &str) -> Result<PathBuf> {
                let contents = path.join("Contents");
                fs::create_dir_all(contents.join("MacOS"))?;
                fs::write(
                    contents.join("Info.plist"),
                    format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                         <plist version=\"1.0\"><dict>\
                         <key>CFBundleIdentifier</key><string>{id}</string>\
                         <key>AWSESHReleaseVersion</key><string>{version}</string>\
                         <key>CFBundleExecutable</key><string>{executable}</string>\
                         </dict></plist>"
                    ),
                )?;
                let binary = contents.join("MacOS").join(executable);
                fs::write(&binary, "")?;
                Ok(binary)
            }

            #[test]
            fn packaged_layout_and_permissions_use_the_bundle_volume() -> Result<()> {
                let root = tempfile::tempdir()?;
                let app = root.path().join("A copy of Sesh.app");
                let binary = bundle(&app, BUNDLE_ID, "1.6.1", "sesh")?;
                assert_eq!(target(&binary), Some(app.as_path()));
                assert_eq!(target(&root.path().join("target/debug/sesh")), None);
                assert_eq!(target(&app.join("Contents/MacOS/awsesh-sdk")), None);
                assert_eq!(staging_parent(&app)?, root.path());
                {
                    use std::os::unix::fs::PermissionsExt;
                    let staging = staging_directory(&staging_parent(&app)?)?;
                    assert_eq!(
                        fs::metadata(staging.path())?.permissions().mode() & 0o777,
                        0o700
                    );
                }
                assert_eq!(
                    marker(&app),
                    root.path().join("A copy of Sesh.app.sesh-update-pending")
                );
                validate_target(&binary, &app)?;
                for denied in [root.path(), app.as_path()] {
                    let error =
                        require_writable(&[root.path(), &app], BREW_COMMAND, |path| path != denied)
                            .expect_err("either location must be writable");
                    assert_eq!(
                        error.to_string(),
                        "Sesh cannot replace itself here. Update with: brew upgrade --cask awsesh-desktop"
                    );
                }
                Ok(())
            }

            #[test]
            fn verifies_staged_metadata_signatures_gatekeeper_and_team() -> Result<()> {
                let root = tempfile::tempdir()?;
                let current = root.path().join("Current.app");
                let staged = root.path().join("Staged.app");
                let operations = RefCell::new(Vec::new());
                let verify = |staged_team: &str, failing_check: Option<&str>| {
                    verify_bundle(&staged, &current, "1.6.1", |command| {
                        if command.get_program() == "/usr/bin/plutil" {
                            return run(command);
                        }
                        let option = command.get_args().next().context("missing option")?;
                        let option = option.to_str().context("invalid option")?;
                        operations.borrow_mut().push(option.to_owned());
                        if failing_check == Some(option) {
                            bail!("{option} failed");
                        }
                        let expected = if command.get_args().last() == Some(current.as_os_str()) {
                            "TEAM1"
                        } else {
                            staged_team
                        };
                        Ok(Output {
                            status: ExitStatus::from_raw(0),
                            stdout: Vec::new(),
                            stderr: format!("TeamIdentifier={expected}\n").into_bytes(),
                        })
                    })
                };
                for (id, version, executable) in [
                    ("unrelated.bundle", "1.6.1", "sesh"),
                    (BUNDLE_ID, "1.6.0", "sesh"),
                    (BUNDLE_ID, "1.6.1", "other"),
                ] {
                    bundle(&staged, id, version, executable)?;
                    assert!(verify("TEAM1", None).is_err());
                    assert!(operations.borrow().is_empty());
                }
                bundle(&staged, BUNDLE_ID, "1.6.1", "sesh")?;
                assert!(verify("TEAM1", Some("--verify")).is_err());
                assert_eq!(operations.take(), ["--verify"]);
                assert!(verify("TEAM1", Some("--assess")).is_err());
                assert_eq!(operations.take(), ["--verify", "--assess"]);
                assert_eq!(
                    verify("TEAM2", None)
                        .expect_err("developer must match")
                        .to_string(),
                    "The downloaded update is signed by a different developer"
                );
                assert_eq!(operations.take(), ["--verify", "--assess", "-dv", "-dv"]);
                verify("TEAM1", None)?;
                Ok(())
            }

            #[test]
            fn legacy_marker_requires_the_old_helper_backup_next_to_the_current_release()
            -> Result<()> {
                let root = tempfile::tempdir()?;
                let app = root.path().join("Sesh.app");
                let previous = root.path().join(".sesh-update-previous.app");
                let unrelated = root.path().join("Unrelated.app");
                let marker = root.path().join("sesh-update-pending");
                fs::write(&marker, "")?;
                bundle(&app, BUNDLE_ID, VERSION, "sesh")?;
                remove_legacy_marker(&app, &marker);
                assert!(marker.exists());
                bundle(&previous, BUNDLE_ID, "1.6.0", "awsesh-sdk")?;
                bundle(&unrelated, BUNDLE_ID, VERSION, "sesh")?;
                remove_legacy_marker(&unrelated, &marker);
                assert!(marker.exists());
                remove_legacy_marker(&app, &marker);
                assert!(!marker.exists());
                Ok(())
            }
        }
    }

    #[cfg(windows)]
    mod platform {
        use super::*;
        use crate::updater_release::scoop_managed;
        use std::{
            ffi::OsStr,
            os::windows::{fs::MetadataExt, process::CommandExt},
            thread,
            time::{Duration, Instant},
        };

        const SWAP: &str = include_str!("../update/windows-swap.ps1");
        const SCOOP_COMMAND: &str = "scoop update awsesh-desktop";
        const PACKAGE_FILES: [&str; 3] = ["sesh.exe", "awsesh-sdk-linux-x64", "LICENSE"];
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

        pub fn target(executable: &Path) -> Option<&Path> {
            let directory = executable.parent()?;
            (executable
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("sesh.exe")
                && directory.join("LICENSE").is_file()
                && directory.join("awsesh-sdk-linux-x64").is_file())
            .then_some(directory)
        }

        pub fn validate_target(executable: &Path, target: &Path) -> Result<()> {
            ensure!(
                !scoop_managed(executable),
                "Scoop manages this installation. Update with: {SCOOP_COMMAND}"
            );
            require_writable(&[target], SCOOP_COMMAND, writable)
        }

        pub fn staging_parent(_target: &Path) -> Result<PathBuf> {
            Ok(env::temp_dir())
        }

        pub fn marker(target: &Path) -> PathBuf {
            target.join(".sesh-update-pending")
        }

        pub fn legacy_marker() -> PathBuf {
            env::temp_dir().join("sesh-update-pending")
        }

        pub fn has_legacy_backup(target: &Path) -> bool {
            let backup = target.join(".sesh-update-previous");
            backup.join("sesh.exe").is_file() && backup.join("awsesh-sdk.exe").is_file()
        }

        fn system_directory() -> PathBuf {
            env::var_os("SystemRoot")
                .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
                .join("System32")
        }

        pub fn extract(
            archive: &Path,
            extracted: &Path,
            _target: &Path,
            _version: &str,
        ) -> Result<PathBuf> {
            run(Command::new(system_directory().join("tar.exe"))
                .creation_flags(CREATE_NO_WINDOW)
                .arg("-xf")
                .arg(archive)
                .arg("-C")
                .arg(extracted))?;
            let staged = extracted.join("Sesh");
            ensure!(
                fs::symlink_metadata(&staged).is_ok_and(|metadata| metadata.is_dir()
                    && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0),
                "The downloaded update is missing the Sesh directory"
            );
            for name in PACKAGE_FILES {
                ensure!(
                    fs::symlink_metadata(staged.join(name))
                        .is_ok_and(|metadata| metadata.is_file()
                            && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0),
                    "The downloaded update is missing {name}"
                );
            }
            ensure!(
                fs::read_dir(&staged)?.count() == PACKAGE_FILES.len(),
                "The downloaded update contains unexpected files"
            );
            Ok(staged)
        }

        pub fn start_swap(
            target: &Path,
            staged: &Path,
            root: &Path,
            marker: &Path,
            version: &str,
        ) -> Result<()> {
            let script = root.join("swap.ps1");
            let ready = root.join("ready");
            let acknowledgement = root.join("ack");
            fs::write(&script, SWAP).context("Could not write the update script")?;
            let pid = std::process::id().to_string();
            launch_script(
                &script,
                &[
                    OsStr::new("-AppPid"),
                    OsStr::new(&pid),
                    OsStr::new("-Target"),
                    target.as_os_str(),
                    OsStr::new("-Staged"),
                    staged.as_os_str(),
                    OsStr::new("-Root"),
                    root.as_os_str(),
                    OsStr::new("-Marker"),
                    marker.as_os_str(),
                    OsStr::new("-Version"),
                    OsStr::new(version),
                ],
                &ready,
                &acknowledgement,
            )
        }

        fn launch_script(
            script: &Path,
            arguments: &[&OsStr],
            ready: &Path,
            acknowledgement: &Path,
        ) -> Result<()> {
            let mut child = isolated(
                Command::new(system_directory().join(r"WindowsPowerShell\v1.0\powershell.exe"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                    ])
                    .arg(script)
                    .args(arguments)
                    .arg("-Ready")
                    .arg(ready)
                    .arg("-Ack")
                    .arg(acknowledgement),
            )
            .spawn()
            .context("Could not start the update script")?;
            let deadline = Instant::now() + Duration::from_secs(10);
            let result = loop {
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        break Err(anyhow::anyhow!(
                            "The update script exited before it was ready: {status}"
                        ));
                    }
                    Err(error) => break Err(error).context("Could not check the update script"),
                }
                if ready.is_file() {
                    break fs::write(acknowledgement, "")
                        .context("Could not acknowledge the update script");
                }
                if Instant::now() >= deadline {
                    break Err(anyhow::anyhow!("The update script did not become ready"));
                }
                thread::sleep(Duration::from_millis(50));
            };
            if result.is_err() {
                let _ = child.kill();
                let _ = child.wait();
            }
            result
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            const HANDOFF_FIXTURE_DIRECTORY: &str = "AWSESH_TEST_HANDOFF_DIRECTORY";
            const HANDOFF_FIXTURE_SCRIPT: &str = "AWSESH_TEST_HANDOFF_SCRIPT";

            #[test]
            fn native_powershell_handoff_outlives_the_parent_and_rejects_early_exit() -> Result<()>
            {
                let directory = tempfile::Builder::new().prefix("sesh handoff ").tempdir()?;
                let (_, module) = module_path!().split_once("::").context("fixture module")?;
                let fixture = format!("{module}::run_powershell_fixture");
                let parent = |name: &str, body: &str| {
                    let root = directory.path().join(name);
                    fs::create_dir(&root)?;
                    fs::write(root.join("fixture.ps1"), body)?;
                    let result = Command::new(env::current_exe()?)
                        .args(["--ignored", "--exact", &fixture, "--nocapture"])
                        .env(HANDOFF_FIXTURE_DIRECTORY, &root)
                        .env(HANDOFF_FIXTURE_SCRIPT, name)
                        .output()?;
                    ensure!(
                        result.status.success(),
                        "Fixture parent failed: {}\n{}\n{}",
                        result.status,
                        String::from_utf8_lossy(&result.stdout),
                        String::from_utf8_lossy(&result.stderr)
                    );
                    Ok::<_, anyhow::Error>(root)
                };
                let root = parent(
                    "accepted",
                    r#"
param([int]$AppPid, [string]$Completed, [string]$Ready, [string]$Ack)
$ErrorActionPreference = 'Stop'
$process = Get-Process -Id $AppPid
$null = $process.Handle
[IO.File]::WriteAllText($Ready, '')
$deadline = (Get-Date).AddSeconds(10)
while (-not (Test-Path -LiteralPath $Ack)) {
  if ((Get-Date) -ge $deadline) { exit 2 }
  Start-Sleep -Milliseconds 50
}
if (-not $process.WaitForExit(10000)) { exit 3 }
[IO.File]::WriteAllText($Completed, '')
"#,
                )?;
                assert!(root.join("ready").is_file());
                assert!(root.join("ack").is_file());
                let completed = root.join("completed");
                let deadline = Instant::now() + Duration::from_secs(10);
                while !completed.is_file() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(50));
                }
                assert!(completed.is_file(), "PowerShell did not survive its parent");

                let rejected = parent("rejected", "exit 7")?;
                assert!(rejected.join("rejected").is_file());
                assert!(!rejected.join("ready").exists());
                assert!(!rejected.join("ack").exists());
                assert!(!rejected.join("completed").exists());
                Ok(())
            }

            #[test]
            #[ignore = "fixture subprocess for native_powershell_handoff"]
            fn run_powershell_fixture() -> Result<()> {
                let root = PathBuf::from(
                    env::var_os(HANDOFF_FIXTURE_DIRECTORY).context("missing fixture directory")?,
                );
                let pid = std::process::id().to_string();
                let result = launch_script(
                    &root.join("fixture.ps1"),
                    &[
                        OsStr::new("-AppPid"),
                        OsStr::new(&pid),
                        OsStr::new("-Completed"),
                        root.join("completed").as_os_str(),
                    ],
                    &root.join("ready"),
                    &root.join("ack"),
                );
                if env::var(HANDOFF_FIXTURE_SCRIPT)?.as_str() == "rejected" {
                    let error = result.expect_err("an early exit cannot authorize restart");
                    assert!(
                        error.to_string().contains("exited before it was ready"),
                        "{error}"
                    );
                    fs::write(root.join("rejected"), "")?;
                } else {
                    result?;
                }
                Ok(())
            }

            #[test]
            fn native_layout_and_scoop_installations_are_distinguished() -> Result<()> {
                let root = tempfile::tempdir()?;
                let binary = root.path().join("sesh.exe");
                fs::write(&binary, "")?;
                assert_eq!(target(&binary), None);
                fs::write(root.path().join("awsesh-sdk-linux-x64"), "")?;
                fs::write(root.path().join("LICENSE"), "")?;
                assert_eq!(target(&binary), Some(root.path()));
                assert_eq!(target(&root.path().join("awsesh-sdk.exe")), None);
                assert_eq!(
                    marker(root.path()),
                    root.path().join(".sesh-update-pending")
                );
                validate_target(&binary, root.path())?;
                for prefix in ["", "scoop-"] {
                    let manifest = root.path().join(format!("{prefix}manifest.json"));
                    let install = root.path().join(format!("{prefix}install.json"));
                    fs::write(&manifest, "{}")?;
                    fs::write(&install, "{}")?;
                    assert_eq!(
                        validate_target(&binary, root.path())
                            .expect_err("Scoop owns the install")
                            .to_string(),
                        "Scoop manages this installation. Update with: scoop update awsesh-desktop"
                    );
                    fs::remove_file(manifest)?;
                    fs::remove_file(install)?;
                }
                assert_eq!(
                    require_writable(&[root.path()], SCOOP_COMMAND, |_| false)
                        .expect_err("target must be writable")
                        .to_string(),
                    "Sesh cannot replace itself here. Update with: scoop update awsesh-desktop"
                );
                Ok(())
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_expected_launch_version_clears_the_marker() -> Result<()> {
            let root = tempfile::tempdir()?;
            let marker = root.path().join("pending");
            remove_marker(&marker, "1.6.1");
            fs::write(&marker, "1.6.0")?;
            remove_marker(&marker, "1.6.1");
            assert!(marker.exists());
            fs::write(&marker, "1.6.1")?;
            remove_marker(&marker, "1.6.1");
            assert!(!marker.exists());
            Ok(())
        }
    }
}
