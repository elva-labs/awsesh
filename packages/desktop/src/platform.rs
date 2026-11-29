use crate::{Command, Sesh};
use rune::{App, Chord, ChordKey, ChordMod, KeyEvent, MenuItem, Tx};
use std::collections::BTreeMap;

pub struct ShortcutDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
}

pub fn shortcuts() -> Vec<ShortcutDefinition> {
    [
        ("search", "Search the current list", "mod+f"),
        ("commands", "Open command bar", "mod+k"),
        (
            "commands_alternative",
            "Open command bar (alternative)",
            "mod+p",
        ),
        ("new_session", "Add an SSO session", "mod+n"),
        ("edit_session", "Edit the current session", "mod+e"),
        ("set_credentials", "Set credentials explicitly", "mod+enter"),
        ("console", "Open AWS Console", "mod+o"),
        ("pin_account", "Toggle account favorites", "mod+d"),
        ("accounts", "Accounts", "mod+1"),
        ("credentials", "Credentials", "mod+2"),
        ("access_sets", "Access sets", "mod+3"),
        ("refresh", "Refresh the current list", "mod+r"),
        ("settings", "Settings", "mod+,"),
        ("toggle_sidebar", "Toggle sidebar", "mod+b"),
    ]
    .into_iter()
    .map(|(id, label, default)| ShortcutDefinition { id, label, default })
    .collect()
}

pub fn normalize_shortcut(value: &str) -> String {
    let mut rest = value;
    let mut modifiers = Vec::new();
    loop {
        let next = [
            ("platform-", "mod"),
            ("cmd-", "super"),
            ("super-", "super"),
            ("ctrl-", "ctrl"),
            ("alt-", "alt"),
            ("shift-", "shift"),
        ]
        .into_iter()
        .find_map(|(prefix, modifier)| rest.strip_prefix(prefix).map(|tail| (modifier, tail)));
        let Some((modifier, tail)) = next else { break };
        modifiers.push(modifier);
        rest = tail;
    }
    if modifiers.is_empty() {
        return value.to_owned();
    }
    modifiers.push(match rest {
        "-" => "minus",
        "+" => "plus",
        _ => rest,
    });
    modifiers.join("+")
}

pub fn shortcut_value(
    definition: &ShortcutDefinition,
    overrides: &BTreeMap<String, String>,
) -> String {
    overrides
        .get(definition.id)
        .cloned()
        .unwrap_or_else(|| definition.default.into())
}

pub fn shortcut_label(id: &str, overrides: &BTreeMap<String, String>) -> String {
    shortcuts()
        .iter()
        .find(|definition| definition.id == id)
        .and_then(|definition| {
            Chord::parse(&normalize_shortcut(&shortcut_value(definition, overrides))).ok()
        })
        .map(|chord| chord.label())
        .unwrap_or_else(|| "Unassigned".into())
}

pub fn validate_shortcuts(
    overrides: &BTreeMap<String, String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let definitions = shortcuts();
    let mut normalized = BTreeMap::new();
    let reserved = [
        "mod+q",
        "mod+w",
        "mod+m",
        "mod+h",
        "mod+alt+h",
        "mod+a",
        "mod+c",
        "mod+x",
        "mod+v",
        "mod+z",
        "mod+shift+z",
        "ctrl+y",
    ];
    for (id, value) in overrides {
        let definition = definitions
            .iter()
            .find(|definition| definition.id == id)
            .ok_or_else(|| anyhow::anyhow!("Unknown shortcut action: {id}"))?;
        if value.is_empty() {
            normalized.insert(id.clone(), String::new());
            continue;
        }
        anyhow::ensure!(
            value.len() <= 64
                && !value
                    .chars()
                    .any(|character| character.is_whitespace() || character.is_control()),
            "Use a single key combination"
        );
        let chord = Chord::parse(&normalize_shortcut(value))?;
        anyhow::ensure!(
            chord.has(ChordMod::Primary)
                || chord.has(ChordMod::Ctrl)
                || chord.has(ChordMod::Alt)
                || chord.has(ChordMod::Super)
                || matches!(chord.key(), ChordKey::Function(_)),
            "Include Command, Control or Option/Alt, or use a function key"
        );
        anyhow::ensure!(
            !reserved
                .iter()
                .filter_map(|value| Chord::parse(value).ok())
                .any(|fixed| chord.same_keys(&fixed, rune::KeyPlatform::current())),
            "This shortcut is reserved for text editing or window controls"
        );
        if Chord::parse(definition.default)
            .is_ok_and(|default| chord.same_keys(&default, rune::KeyPlatform::current()))
        {
            continue;
        }
        normalized.insert(id.clone(), chord.to_string());
    }
    let mut assigned: Vec<(Chord, &str)> = vec![];
    for definition in &definitions {
        let value = shortcut_value(definition, &normalized);
        if value.is_empty() {
            continue;
        }
        let chord = Chord::parse(&normalize_shortcut(&value))?;
        if let Some((_, other)) = assigned
            .iter()
            .find(|(other, _)| chord.same_keys(other, rune::KeyPlatform::current()))
        {
            anyhow::bail!(
                "{} is assigned to both {other} and {}",
                chord.label(),
                definition.label
            );
        }
        assigned.push((chord, definition.label));
    }
    Ok(normalized)
}

pub fn shortcut_action(
    event: &KeyEvent,
    tx: &Tx,
    overrides: &BTreeMap<String, String>,
) -> Option<&'static str> {
    shortcuts()
        .into_iter()
        .find(|definition| {
            Chord::parse(&normalize_shortcut(&shortcut_value(definition, overrides)))
                .is_ok_and(|chord| chord.matches_tx(event, tx))
        })
        .map(|definition| definition.id)
}

pub fn command(id: &str) -> Option<Command> {
    Some(match id {
        "commands" | "commands_alternative" => Command::Palette,
        "new_session" => Command::NewSession,
        "edit_session" => Command::EditSession,
        "set_credentials" => Command::SetCredentials,
        "console" => Command::Console,
        "pin_account" => Command::TogglePin,
        "accounts" => Command::Accounts,
        "credentials" => Command::Credentials,
        "access_sets" => Command::AccessSets,
        "refresh" => Command::Refresh,
        "settings" => Command::Settings,
        "toggle_sidebar" => Command::ToggleSidebar,
        _ => return None,
    })
}

pub fn menu_items(overrides: &BTreeMap<String, String>) -> Vec<MenuItem<Sesh>> {
    let mut items = vec![];
    for (title, menu, id, action) in [
        ("Settings…", "", "settings", Command::Settings),
        (
            "New SSO Session…",
            "File",
            "new_session",
            Command::NewSession,
        ),
        (
            "Edit SSO Session…",
            "File",
            "edit_session",
            Command::EditSession,
        ),
        (
            "Set Credentials",
            "File",
            "set_credentials",
            Command::SetCredentials,
        ),
        ("Open AWS Console", "File", "console", Command::Console),
        ("Accounts", "View", "accounts", Command::Accounts),
        (
            "Active Credentials",
            "View",
            "credentials",
            Command::Credentials,
        ),
        ("Access Sets", "View", "access_sets", Command::AccessSets),
        (
            "Toggle Sidebar",
            "View",
            "toggle_sidebar",
            Command::ToggleSidebar,
        ),
        ("Refresh", "View", "refresh", Command::Refresh),
        ("Commands…", "View", "commands", Command::Palette),
    ] {
        let handler: fn(&mut Sesh, &mut Tx) = match action {
            Command::Settings => |s, tx| s.dispatch(Command::Settings, tx),
            Command::NewSession => |s, tx| s.dispatch(Command::NewSession, tx),
            Command::EditSession => |s, tx| s.dispatch(Command::EditSession, tx),
            Command::SetCredentials => |s, tx| s.dispatch(Command::SetCredentials, tx),
            Command::Console => |s, tx| s.dispatch(Command::Console, tx),
            Command::Accounts => |s, tx| s.dispatch(Command::Accounts, tx),
            Command::Credentials => |s, tx| s.dispatch(Command::Credentials, tx),
            Command::AccessSets => |s, tx| s.dispatch(Command::AccessSets, tx),
            Command::ToggleSidebar => |s, tx| s.dispatch(Command::ToggleSidebar, tx),
            Command::Refresh => |s, tx| s.dispatch(Command::Refresh, tx),
            _ => |s, tx| s.dispatch(Command::Palette, tx),
        };
        let mut item = MenuItem::new(title, handler).keys_first();
        if !menu.is_empty() {
            item = item.menu(menu);
        }
        if let Some(definition) = shortcuts().iter().find(|definition| definition.id == id)
            && let Ok(shortcut) =
                normalize_shortcut(&shortcut_value(definition, overrides)).parse::<rune::Shortcut>()
        {
            item = item.key_equivalent(shortcut);
        }
        items.push(item);
    }
    let mut find = MenuItem::new("Find…", |s: &mut Sesh, tx| s.focus_search(tx))
        .menu("View")
        .keys_first();
    if let Some(definition) = shortcuts()
        .iter()
        .find(|definition| definition.id == "search")
        && let Ok(shortcut) =
            normalize_shortcut(&shortcut_value(definition, overrides)).parse::<rune::Shortcut>()
    {
        find = find.key_equivalent(shortcut);
    }
    items.push(find);
    items
}

pub fn menus(mut app: App<Sesh>) -> App<Sesh> {
    if !cfg!(target_os = "macos") {
        return app;
    }
    for item in menu_items(&BTreeMap::new()) {
        app = app.menu_item(item);
    }
    app
}

pub fn reveal_directory(path: &str) -> anyhow::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("explorer.exe")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(path).spawn()?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn open_access_set_shell(name: &str, _: bool) -> anyhow::Result<()> {
    use anyhow::{Context, bail};
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn quote(value: &OsStr) -> anyhow::Result<String> {
        let value = value.to_str().context("Terminal requires UTF-8 paths")?;
        Ok(format!("'{}'", value.replace('\'', "'\\''")))
    }

    let mut helper = crate::sdk::helper_command()?;
    helper.args(["access-set-shell", name]);
    let mut invocation = String::from("/usr/bin/env");
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "TMPDIR",
        "AWS_ENDPOINT_URL",
        "AWS_ENDPOINT_URL_SSO",
    ] {
        if let Some(value) = std::env::var_os(key) {
            invocation.push_str(&format!(" {key}={}", quote(&value)?));
        } else {
            // Terminal may have a different login environment from the desktop.
            invocation.insert_str("/usr/bin/env".len(), &format!(" -u {key}"));
        }
    }
    // Resolve the development helper without replacing the terminal's PATH.
    let program = Path::new(helper.get_program());
    let program = if program.is_absolute() {
        program.to_owned()
    } else if program.components().count() > 1 {
        std::env::current_dir()?.join(program)
    } else {
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&search_path)
            .map(|entry| entry.join(program))
            .find(|entry| entry.is_file())
            .with_context(|| format!("Cannot find {}", program.display()))?
    };
    invocation.push(' ');
    invocation.push_str(&quote(program.as_os_str())?);
    for argument in helper.get_args() {
        invocation.push(' ');
        invocation.push_str(&quote(argument)?);
    }
    let temporary = Command::new("/usr/bin/mktemp")
        .arg("-d")
        .arg(std::env::temp_dir().join("sesh-terminal.XXXXXXXX"))
        .output()
        .context("Cannot prepare Terminal launcher")?;
    if !temporary.status.success() {
        bail!(
            "Cannot prepare Terminal launcher: {}",
            String::from_utf8_lossy(&temporary.stderr).trim()
        );
    }
    let output =
        String::from_utf8(temporary.stdout).context("Terminal requires a UTF-8 temporary path")?;
    let directory = PathBuf::from(output.trim_end_matches('\n'));
    let script = directory.join(format!("Sesh - {name}.command"));
    let result = (|| {
        // Launch Services opens a .command in Terminal without an Automation permission prompt.
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n/bin/rm -f -- \"$0\"\n/bin/rmdir -- \"${{0%/*}}\"\nexec {invocation}\n"
            ),
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        let result = Command::new("/usr/bin/open")
            .args(["-b", "com.apple.Terminal"])
            .arg(&script)
            .output()
            .context("Cannot open Terminal")?;
        if !result.status.success() {
            bail!(
                "Cannot open Terminal: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            );
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_dir(&directory);
    }
    result
}

#[cfg(windows)]
pub fn open_access_set_shell(name: &str, wsl: bool) -> anyhow::Result<()> {
    use anyhow::{Context, bail};
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let mut command = if wsl {
        let mut helper = crate::sdk::bundled_helper("awsesh-sdk-linux-x64")?;
        #[cfg(debug_assertions)]
        if !helper.is_file() {
            helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("dist/Sesh/awsesh-sdk-linux-x64");
        }
        if !helper.is_file() {
            bail!("The bundled Linux SDK helper is missing. Rebuild or reinstall Sesh.");
        }
        let mut command = Command::new("wsl.exe");
        command
            .args([
                "--exec",
                "sh",
                "-lc",
                "exec \"$(wslpath -u \"$1\")\" access-set-shell \"$2\"",
                "sesh-sdk",
            ])
            .arg(helper)
            .arg(name);
        command
    } else {
        let mut command = crate::sdk::helper_command()?;
        command.args(["access-set-shell", name]);
        command
    };
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let mut child = command
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .context("Cannot open a terminal")?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn open_access_set_shell(_: &str, _: bool) -> anyhow::Result<()> {
    anyhow::bail!("Opening an Access Set shell is supported on macOS and Windows.")
}

pub fn apply_window_appearance(
    window: &rune::WindowHandle,
    mode: &str,
    dark: bool,
    translucent: bool,
) {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyObject;
        use objc2_app_kit::{
            NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua,
            NSAppearanceNameDarkAqua, NSView,
        };
        use raw_window_handle::RawWindowHandle;
        thread_local! {
            static APPEARANCE: std::cell::RefCell<Option<(usize, String)>> = const { std::cell::RefCell::new(None) };
        }
        let _ = window.with_raw_handle(|raw| {
            let RawWindowHandle::AppKit(handle) = raw.as_raw() else {
                return;
            };
            let identity = handle.ns_view.as_ptr().addr();
            if APPEARANCE.with(|current| {
                current
                    .borrow()
                    .as_ref()
                    .is_some_and(|(id, applied)| *id == identity && applied == mode)
            }) {
                return;
            }
            // AppKit's borrowed NSView is valid for this callback on Rune's UI thread.
            let object = unsafe { handle.ns_view.cast::<AnyObject>().as_ref() };
            let Some(native) = object.downcast_ref::<NSView>().and_then(NSView::window) else {
                return;
            };
            let appearance = match mode {
                "dark" => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }),
                "light" => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }),
                _ => None,
            };
            native.setAppearance(appearance.as_deref());
            APPEARANCE.with(|current| *current.borrow_mut() = Some((identity, mode.to_owned())));
        });
    }
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        use windows_sys::Win32::Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
        };
        use windows_sys::Win32::UI::Controls::MARGINS;
        thread_local! {
            static APPLIED: std::cell::Cell<Option<(isize, bool, bool)>> = const { std::cell::Cell::new(None) };
        }
        let _ = window.with_raw_handle(|raw| {
            let RawWindowHandle::Win32(handle) = raw.as_raw() else {
                return;
            };
            let configuration = (handle.hwnd.get(), dark, translucent);
            if APPLIED.with(|current| current.get() == Some(configuration)) {
                return;
            }
            let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            let theme = i32::from(dark);
            let backdrop: i32 = if translucent { 3 } else { 1 };
            let margin = if translucent { -1 } else { 0 };
            let margins = MARGINS {
                cxLeftWidth: margin,
                cxRightWidth: margin,
                cyTopHeight: margin,
                cyBottomHeight: margin,
            };
            // The HWND is borrowed from the live Rune window on its UI thread.
            unsafe {
                DwmSetWindowAttribute(hwnd, 20, std::ptr::from_ref(&theme).cast(), 4);
                DwmSetWindowAttribute(hwnd, 38, std::ptr::from_ref(&backdrop).cast(), 4);
                DwmExtendFrameIntoClientArea(hwnd, &margins);
            }
            APPLIED.with(|current| current.set(Some(configuration)));
        });
    }
    #[cfg(not(windows))]
    let _ = (window, mode, dark, translucent);
}

pub fn configure_window(window: &rune::WindowHandle) {
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SendMessageW, WM_SETICON,
        };
        let _ = window.with_raw_handle(|raw| {
            let RawWindowHandle::Win32(handle) = raw.as_raw() else {
                return;
            };
            let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            // Resource 1 is embedded by build.rs; LR_SHARED leaves its lifetime with Windows.
            unsafe {
                let module = GetModuleHandleW(std::ptr::null());
                let icon = LoadImageW(
                    module,
                    std::ptr::without_provenance(1),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_DEFAULTSIZE | LR_SHARED,
                );
                if !icon.is_null() {
                    SendMessageW(hwnd, WM_SETICON, 1, icon as isize);
                    SendMessageW(hwnd, WM_SETICON, 0, icon as isize);
                }
            }
        });
    }
    #[cfg(not(windows))]
    let _ = window;
}
