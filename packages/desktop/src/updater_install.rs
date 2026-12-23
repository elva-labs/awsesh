use crate::updater_release::{desktop_asset, validate_version};
use anyhow::{Context, Result};

/// Stages an update and starts a separate process that waits for the desktop to quit.
pub fn install(version: &str) -> Result<()> {
    validate_version(version)?;
    let asset = desktop_asset().context("Updates are not available on this platform")?;
    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    ))]
    return native::install(version, asset);
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64")
    )))]
    {
        let _ = asset;
        anyhow::bail!("Updates are not available on this platform")
    }
}

/// Executes the native macOS update swap when invoked with `--apply-update`.
/// Must be called at process entry before initializing any GUI or GPU state.
pub fn maybe_run_apply_update_from_args() {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    native::maybe_run_apply_update_from_args();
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

    pub fn install(version: &str, asset: &str) -> Result<()> {
        let executable =
            env::current_exe().context("Could not locate the running Sesh executable")?;
        let target = platform::target(&executable).context(PACKAGED_BUILD)?;
        platform::validate_target(&executable, target)?;
        let root = staging_directory(&platform::staging_parent(target)?)?;
        let archive = download_release(version, asset, root.path())?;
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

    #[cfg(target_os = "macos")]
    pub fn maybe_run_apply_update_from_args() {
        platform::maybe_run_apply_update_from_args();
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

        const APPLY_UPDATE_FLAG: &str = "--apply-update";

        pub fn start_swap(
            target: &Path,
            staged: &Path,
            root: &Path,
            marker: &Path,
            version: &str,
        ) -> Result<()> {
            if let Ok(executable) = env::current_exe()
                && executable.is_file()
            {
                let mut command = Command::new(&executable);
                isolated(
                    command
                        .arg(APPLY_UPDATE_FLAG)
                        .arg(std::process::id().to_string())
                        .arg(target)
                        .arg(staged)
                        .arg(root)
                        .arg(marker)
                        .arg(version)
                        .process_group(0),
                );
                if command.spawn().is_ok() {
                    return Ok(());
                }
            }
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

        pub fn maybe_run_apply_update_from_args() {
            let mut args = env::args_os();
            let _program = args.next();
            if args.next().as_deref() != Some(std::ffi::OsStr::new(APPLY_UPDATE_FLAG)) {
                return;
            }
            let code = match (
                args.next()
                    .and_then(|value| value.to_str().and_then(|s| s.parse::<i32>().ok())),
                args.next().map(PathBuf::from),
                args.next().map(PathBuf::from),
                args.next().map(PathBuf::from),
                args.next().map(PathBuf::from),
                args.next().and_then(|value| value.into_string().ok()),
            ) {
                (
                    Some(pid),
                    Some(target),
                    Some(staged),
                    Some(root),
                    Some(marker),
                    Some(version),
                ) => match apply_update_native(pid, &target, &staged, &root, &marker, &version) {
                    Ok(()) => 0,
                    Err(_) => 1,
                },
                _ => 1,
            };
            std::process::exit(code);
        }

        struct LockDirGuard(PathBuf);

        impl Drop for LockDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir(&self.0);
            }
        }

        struct OwnedFd(libc::c_int);

        impl Drop for OwnedFd {
            fn drop(&mut self) {
                if self.0 >= 0 {
                    unsafe {
                        libc::close(self.0);
                    }
                }
            }
        }

        fn log_update(message: &str) {
            let dir = env::var_os("TMPDIR")
                .filter(|value| !value.is_empty())
                .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
            let path = dir.join("sesh-update.log");
            if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
                use std::io::Write;
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                let now = sesh_blood::format_local_datetime(secs, false);
                let _ = writeln!(file, "{now} {message}");
            }
        }

        fn wait_for_pid_exit(pid: i32, timeout: std::time::Duration) -> bool {
            if pid <= 0 {
                return true;
            }
            let alive = unsafe { libc::kill(pid, 0) == 0 || *libc::__error() == libc::EPERM };
            if !alive {
                return true;
            }
            let kq = unsafe { libc::kqueue() };
            if kq < 0 {
                let deadline = std::time::Instant::now() + timeout;
                while std::time::Instant::now() < deadline {
                    let still_alive =
                        unsafe { libc::kill(pid, 0) == 0 || *libc::__error() == libc::EPERM };
                    if !still_alive {
                        return true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                return false;
            }
            let _kq = OwnedFd(kq);
            let change = libc::kevent {
                ident: pid as usize,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_EXIT,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let ts = libc::timespec {
                tv_sec: timeout.as_secs() as libc::time_t,
                tv_nsec: timeout.subsec_nanos() as libc::c_long,
            };
            let mut event: libc::kevent = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::kevent(kq, &change, 1, &mut event, 1, &ts) };
            if rc > 0 {
                return true;
            }
            if rc < 0 && unsafe { *libc::__error() } == libc::ESRCH {
                return true;
            }
            unsafe { libc::kill(pid, 0) != 0 && *libc::__error() == libc::ESRCH }
        }

        fn atomic_swap_bundles(staged: &Path, target: &Path, backup: &Path) -> Result<PathBuf> {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let staged_c = CString::new(staged.as_os_str().as_bytes())?;
            let target_c = CString::new(target.as_os_str().as_bytes())?;
            let rc = unsafe {
                libc::renamex_np(staged_c.as_ptr(), target_c.as_ptr(), libc::RENAME_SWAP)
            };
            if rc == 0 {
                return Ok(staged.to_path_buf());
            }
            fs::rename(target, backup).context("could not move the current bundle aside")?;
            if let Err(error) = fs::rename(staged, target) {
                let _ = fs::remove_dir_all(target);
                let _ = fs::rename(backup, target);
                return Err(error).context("could not move the update into place");
            }
            Ok(backup.to_path_buf())
        }

        fn spawn_bundle_direct(target: &Path) -> Result<Option<i32>> {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;

            let executable = target.join("Contents/MacOS/sesh");
            if executable.is_file() {
                let path_c = CString::new(executable.as_os_str().as_bytes())?;
                let argv = [path_c.as_ptr(), std::ptr::null()];
                let env_vars: Vec<CString> = env::vars_os()
                    .filter_map(|(k, v)| {
                        let mut entry = k.as_bytes().to_vec();
                        entry.push(b'=');
                        entry.extend_from_slice(v.as_bytes());
                        CString::new(entry).ok()
                    })
                    .collect();
                let mut envp: Vec<*const libc::c_char> =
                    env_vars.iter().map(|entry| entry.as_ptr()).collect();
                envp.push(std::ptr::null());

                let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
                let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
                let mut pid: libc::pid_t = 0;

                unsafe {
                    if libc::posix_spawnattr_init(&mut attr) == 0 {
                        let _ = libc::posix_spawnattr_setflags(
                            &mut attr,
                            libc::POSIX_SPAWN_SETPGROUP as libc::c_short,
                        );
                        let _ = libc::posix_spawnattr_setpgroup(&mut attr, 0);
                        let has_actions = libc::posix_spawn_file_actions_init(&mut actions) == 0;
                        if has_actions {
                            let devnull = c"/dev/null".as_ptr();
                            let _ = libc::posix_spawn_file_actions_addopen(
                                &mut actions,
                                libc::STDIN_FILENO,
                                devnull,
                                libc::O_RDONLY,
                                0,
                            );
                            let _ = libc::posix_spawn_file_actions_addopen(
                                &mut actions,
                                libc::STDOUT_FILENO,
                                devnull,
                                libc::O_WRONLY,
                                0,
                            );
                            let _ = libc::posix_spawn_file_actions_addopen(
                                &mut actions,
                                libc::STDERR_FILENO,
                                devnull,
                                libc::O_WRONLY,
                                0,
                            );
                        }
                        let rc = libc::posix_spawn(
                            &mut pid,
                            path_c.as_ptr(),
                            if has_actions {
                                &actions
                            } else {
                                std::ptr::null()
                            },
                            &attr,
                            argv.as_ptr() as *const *mut libc::c_char,
                            envp.as_ptr() as *const *mut libc::c_char,
                        );
                        if has_actions {
                            libc::posix_spawn_file_actions_destroy(&mut actions);
                        }
                        libc::posix_spawnattr_destroy(&mut attr);
                        if rc == 0 && pid > 0 {
                            return Ok(Some(pid));
                        }
                    }
                }
            }

            let status = isolated(Command::new("/usr/bin/open").arg(target)).status()?;
            ensure!(status.success(), "the update did not open");
            Ok(None)
        }

        fn wait_for_launch_confirmation(
            marker: &Path,
            child_pid: Option<i32>,
            timeout: std::time::Duration,
        ) -> bool {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;

            if !marker.exists() {
                return true;
            }
            let deadline = std::time::Instant::now() + timeout;
            let kq = unsafe { libc::kqueue() };
            let marker_fd = CString::new(marker.as_os_str().as_bytes())
                .ok()
                .map(|c| unsafe { libc::open(c.as_ptr(), libc::O_EVTONLY) })
                .unwrap_or(-1);

            if kq >= 0 && marker_fd >= 0 {
                let _kq = OwnedFd(kq);
                let _marker_fd = OwnedFd(marker_fd);
                let mut changes = Vec::with_capacity(2);
                changes.push(libc::kevent {
                    ident: marker_fd as usize,
                    filter: libc::EVFILT_VNODE,
                    flags: libc::EV_ADD | libc::EV_CLEAR,
                    fflags: libc::NOTE_DELETE | libc::NOTE_RENAME,
                    data: 0,
                    udata: std::ptr::null_mut(),
                });
                if let Some(pid) = child_pid {
                    changes.push(libc::kevent {
                        ident: pid as usize,
                        filter: libc::EVFILT_PROC,
                        flags: libc::EV_ADD | libc::EV_ONESHOT,
                        fflags: libc::NOTE_EXIT,
                        data: 0,
                        udata: std::ptr::null_mut(),
                    });
                }
                let _ = unsafe {
                    libc::kevent(
                        kq,
                        changes.as_ptr(),
                        changes.len() as libc::c_int,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null(),
                    )
                };
                if !marker.exists() {
                    return true;
                }
                loop {
                    let Some(remaining) =
                        deadline.checked_duration_since(std::time::Instant::now())
                    else {
                        return !marker.exists();
                    };
                    let ts = libc::timespec {
                        tv_sec: remaining.as_secs() as libc::time_t,
                        tv_nsec: remaining.subsec_nanos() as libc::c_long,
                    };
                    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
                    let rc = unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut event, 1, &ts) };
                    if !marker.exists() {
                        return true;
                    }
                    if rc > 0 && event.filter == libc::EVFILT_PROC {
                        return !marker.exists();
                    }
                    if rc == 0 {
                        return !marker.exists();
                    }
                }
            }

            if kq >= 0 {
                let _ = OwnedFd(kq);
            }
            if marker_fd >= 0 {
                let _ = OwnedFd(marker_fd);
            }
            while std::time::Instant::now() < deadline {
                if !marker.exists() {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            !marker.exists()
        }

        fn apply_update_native(
            parent_pid: i32,
            target: &Path,
            staged: &Path,
            root: &Path,
            marker: &Path,
            version: &str,
        ) -> Result<()> {
            apply_update_native_with_timeout(
                parent_pid,
                target,
                staged,
                root,
                marker,
                version,
                std::time::Duration::from_secs(120),
                std::time::Duration::from_secs(60),
            )
        }

        #[allow(clippy::too_many_arguments)]
        fn apply_update_native_with_timeout(
            parent_pid: i32,
            target: &Path,
            staged: &Path,
            root: &Path,
            marker: &Path,
            version: &str,
            exit_timeout: std::time::Duration,
            confirm_timeout: std::time::Duration,
        ) -> Result<()> {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;

            if !wait_for_pid_exit(parent_pid, exit_timeout) {
                log_update("Sesh did not exit");
                let _ = fs::remove_dir_all(root);
                bail!("Sesh did not exit");
            }

            let mut lock_path = marker.as_os_str().to_os_string();
            lock_path.push(".lock");
            let lock = PathBuf::from(lock_path);
            if fs::create_dir(&lock).is_err() {
                log_update("another update is in progress");
                let _ = fs::remove_dir_all(root);
                bail!("another update is in progress");
            }
            let _lock_guard = LockDirGuard(lock);

            if marker.exists() {
                log_update("a previous update is pending");
                let _ = fs::remove_dir_all(root);
                bail!("a previous update is pending");
            }

            let fallback_backup = root.join(".sesh-update-previous.app");
            let backup = match atomic_swap_bundles(staged, target, &fallback_backup) {
                Ok(backup) => backup,
                Err(error) => {
                    log_update(&format!("{error}"));
                    let _ = spawn_bundle_direct(target);
                    let _ = fs::remove_dir_all(root);
                    return Err(error);
                }
            };

            let restore = |child_pid: Option<i32>, remove_marker: bool, reason: &str| {
                log_update(reason);
                if let Some(pid) = child_pid {
                    unsafe {
                        let _ = libc::kill(pid, libc::SIGTERM);
                    }
                    let _ = wait_for_pid_exit(pid, std::time::Duration::from_secs(1));
                }
                if remove_marker {
                    let _ = fs::remove_file(marker);
                }
                let restored = atomic_swap_bundles(&backup, target, &root.join(".sesh-failed.app"))
                    .is_ok()
                    || (fs::remove_dir_all(target).is_ok() && fs::rename(&backup, target).is_ok());
                if restored {
                    log_update("restored the previous version");
                    let _ = spawn_bundle_direct(target);
                    let _ = fs::remove_dir_all(root);
                } else {
                    log_update(&format!(
                        "could not restore the previous version from {}",
                        backup.display()
                    ));
                }
            };

            let created = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(marker)
                .and_then(|mut file| file.write_all(version.as_bytes()));
            if let Err(error) = created {
                restore(None, false, "could not create the launch marker");
                return Err(error).context("could not create the launch marker");
            }

            let child_pid = match spawn_bundle_direct(target) {
                Ok(pid) => pid,
                Err(error) => {
                    restore(None, true, "the update did not open");
                    return Err(error);
                }
            };

            if !wait_for_launch_confirmation(marker, child_pid, confirm_timeout) {
                restore(child_pid, true, "the update did not start");
                bail!("the update did not start");
            }

            log_update(&format!("updated {}", target.display()));
            let _ = fs::remove_dir_all(&backup);
            let _ = fs::remove_dir_all(root);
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

            #[test]
            fn native_macos_swap_confirms_and_rolls_back_on_crash() -> Result<()> {
                use std::os::unix::fs::PermissionsExt;

                let work = tempfile::tempdir()?;
                let target = work.path().join("Sesh.app");
                let root = work.path().join(".sesh-update-native");
                let staged = root.join("staged/Sesh.app");
                let marker = marker(&target);
                fs::create_dir_all(&staged)?;

                // Confirmed swap: new executable removes marker and exits cleanly.
                let old_bin = bundle(&target, BUNDLE_ID, "1.6.1", "sesh")?;
                fs::write(
                    &old_bin,
                    "#!/bin/sh
exit 0
",
                )?;
                fs::set_permissions(&old_bin, fs::Permissions::from_mode(0o755))?;
                let new_bin = bundle(&staged, BUNDLE_ID, "1.7.0", "sesh")?;
                fs::write(
                    &new_bin,
                    format!(
                        "#!/bin/sh
rm -f '{}'
exit 0
",
                        marker.display()
                    ),
                )?;
                fs::set_permissions(&new_bin, fs::Permissions::from_mode(0o755))?;

                apply_update_native_with_timeout(
                    i32::MAX,
                    &target,
                    &staged,
                    &root,
                    &marker,
                    "1.7.0",
                    std::time::Duration::from_secs(2),
                    std::time::Duration::from_secs(5),
                )?;
                assert_eq!(plist_field(&target, "AWSESHReleaseVersion", run)?, "1.7.0");
                assert!(!marker.exists());
                assert!(!root.exists());

                // Crash rollback: new executable exits without clearing marker -> restores 1.7.0.
                let root2 = work.path().join(".sesh-update-rollback");
                let staged2 = root2.join("staged/Sesh.app");
                fs::create_dir_all(&staged2)?;
                let crashing_bin = bundle(&staged2, BUNDLE_ID, "1.8.0", "sesh")?;
                fs::write(
                    &crashing_bin,
                    "#!/bin/sh
exit 1
",
                )?;
                fs::set_permissions(&crashing_bin, fs::Permissions::from_mode(0o755))?;
                let restored_flag = work.path().join("restored");
                fs::write(
                    &old_bin,
                    format!(
                        "#!/bin/sh
touch '{}'
exit 0
",
                        restored_flag.display()
                    ),
                )?;
                fs::set_permissions(&old_bin, fs::Permissions::from_mode(0o755))?;

                let result = apply_update_native_with_timeout(
                    i32::MAX,
                    &target,
                    &staged2,
                    &root2,
                    &marker,
                    "1.8.0",
                    std::time::Duration::from_secs(2),
                    std::time::Duration::from_secs(5),
                );
                assert!(result.is_err());
                assert_eq!(plist_field(&target, "AWSESHReleaseVersion", run)?, "1.7.0");
                assert!(!marker.exists());
                assert!(!root2.exists());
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
