# Sesh desktop client

The native awsesh client is written in Rust and uses [Anomaly’s Rune](https://github.com/anomalyco/rune)
for its interface. The workspace includes an organization sidebar, searchable
account list, account inspector and credential management.

## Installation and support

| Platform | Target | Distribution |
|---|---|---|
| macOS | Apple Silicon ARM64, macOS 13+ | Homebrew cask `elva-labs/elva/awsesh-desktop` |
| Windows | Windows 11 x64 | Scoop package `elva/awsesh-desktop` or unsigned portable ZIP from Releases |

Install the macOS app into `/Applications`:

```sh
brew install --cask elva-labs/elva/awsesh-desktop
```

Install the Windows app with [Scoop](https://scoop.sh):

```powershell
scoop bucket add elva https://github.com/elva-labs/scoop-elva
scoop install elva/awsesh-desktop
```

Alternatively, download `awsesh-desktop-win32-x64.zip` from the
[latest release](https://github.com/elva-labs/awsesh/releases/latest), extract
it, and run `Sesh\sesh.exe`. See
[Windows package](#windows-package).

### Updates

Sesh checks GitHub Releases shortly after launch and every six hours. Settings
shows the installed version with **Check for updates**; when a newer release
exists, the sidebar and Settings offer **Update and restart**, which is also in
the command palette. Stable builds follow the latest stable release; beta
builds also see newer betas.

After confirmation, a native worker downloads the platform archive and checks
it against the release's `SHA256SUMS`. Checks and installation do not use the
AWS workspace, even when WSL is selected. On macOS, the staged bundle must have
the expected identifier, executable and release version, pass signature and
Gatekeeper verification, and match the installed signing team when one is present.

Sesh flushes preferences and quits. A separate script then replaces the whole
`Sesh.app` on macOS or the packaged files in the portable folder on Windows.
Windows PowerShell acknowledges the handoff before Sesh quits and relaunches
Sesh through Explorer. The previous files are kept until the new application
confirms its version-specific launch marker. If replacement or launch fails,
or startup is not confirmed within a minute, the script attempts to restore
and relaunch the previous version. See `sesh-update.log` in the user's temporary
directory for the outcome.

Homebrew and portable installs update in the app. The cask declares
`auto_updates`, so `brew upgrade` leaves a self-updated app alone. Sesh never
replaces files that Scoop manages: when it finds Scoop's `scoop-manifest.json`
and `scoop-install.json` next to itself, it shows `scoop update awsesh-desktop` and copies
the command instead. If Sesh cannot write to its install location, it shows the
package-manager command to run instead. Updates only install from packaged
builds; `dev:desktop` can check but not install.

If you ran an unreleased Windows portable build from #156, upgrade manually
once: quit Sesh and extract the new ZIP into a fresh folder. The old updater
requires `awsesh-sdk.exe`, which the new package omits. Scoop installs still
update with `scoop update awsesh-desktop`. Published builds through v1.6.2
predate that updater. On macOS, the native app recognizes the old updater's
fresh temporary launch marker for a standard `Sesh.app` when the expected
backup is present.

## Development

Requires Rust 1.99.0 and Bun 1.4.4. From the repository root:

```sh
bun install
bun run dev:desktop
```

Platform prerequisites:

- macOS: Apple Silicon Mac and Xcode.
- Windows: Windows 11 x64, Visual Studio Build Tools 2022 with the "Desktop
  development with C++" workload (MSVC and the Windows SDK).

`dev:desktop` runs a debug build. On Windows the debug build keeps a console
window for diagnostics; release builds do not.

`rune` and `rune-kit` are pinned to the same Git revision in `Cargo.toml`
(across the shared and target-specific dependency tables); keep those revisions
aligned when upgrading the framework. Rune ships zero vendored crates and
requires no `[patch.crates-io]` entries.

### Verification and previews

```sh
cd packages/desktop
cargo test --locked
cargo run -- --preview
cargo run --features rune/tooling -- --scene expanded --size 1200x780 --snap expanded.png --chrome
cargo run --features rune/tooling -- --scene folded --size 1200x780 --snap folded.png --chrome
```

`--preview` and the named snapshot scenes use sample data, skip workspace access,
and do not save window geometry. Other scenes include `settings`,
`credentials`, `credentials-selected`, `authenticated`, `session-form`,
`commands` and `large` (1,000 accounts across ten groups). Headless snapshot and
script tooling requires `--features rune/tooling` when building or running
(in both debug and release builds, since `Cargo.toml` sets `default-features = false`).
`--chrome` checks that app controls clear the native macOS buttons.
Rune also accepts `--script`, `--video`, `--tree` and `--trace` for deterministic
interaction and motion inspection. With `rune/tooling` enabled, use
`--window-script FILE.json` instead of `--script` to replay input in a real
window.

### Launch performance benchmarking

```sh
bun run bench:desktop
bun run bench:desktop -- --baseline /Applications/Sesh.app/Contents/MacOS/sesh --scenarios all --rounds 7
```

`script/benchmark-launch.ts` measures real release launches across isolated
fixtures (`empty`, `populated`, `large`, and `cold-metal`), interleaving rounds
when `--baseline` is supplied. Pass `AWSESH_LAUNCH_TRACE=<file>` (and
optionally `AWSESH_LAUNCH_TRACE_EXIT=1`) to record Rune and Sesh launch marks,
frame timings, and first-frame text metrics without changing normal runs.

## Build

```sh
bun run build:desktop
```

`script/build.ts` dispatches on the host. Neither package requires Bun, Node,
Rust, the CLI or this checkout at runtime.

### macOS

Produces `packages/desktop/dist/Sesh.app`. The build targets ARM64 with a macOS
13.0 deployment target and is ad-hoc signed for local use. Stable and beta
release versions are preserved in Rust Settings and the `AWSESHReleaseVersion`
bundle field; Apple's short version uses the numeric base. CI uses its positive
`GITHUB_RUN_NUMBER` as the bundle build version; local builds use the numeric
base. Rune renders with its native Metal backend; no separately installed Metal
compiler is required.

### Windows

Set `AWSESH_WSL_HELPER` to the path of the prebuilt `awsesh-sdk` from the same
source revision. On a Linux x64 build host with the musl toolchain installed:

```sh
cargo build --manifest-path crates/sesh-dispatch/Cargo.toml --release --locked \
  --target x86_64-unknown-linux-musl --bin awsesh-sdk
```

The Windows build packages that executable alongside `sesh.exe` and produces
`packages/desktop/dist/awsesh-desktop-win32-x64.zip`.

## Windows package

Releases attach this ZIP as a release asset. The Scoop manifest (package
`awsesh-desktop`) is maintained in
[elva-labs/scoop-elva](https://github.com/elva-labs/scoop-elva). The ZIP extracts to:

```text
Sesh/
  sesh.exe
  awsesh-sdk-linux-x64
  LICENSE
```

Run `sesh\sesh.exe`. The helper is discovered relative to the executable, so the
package works from any directory, including paths with spaces or non-ASCII
characters.

Build properties:

- Static CRT. The package imports no `vcruntime140.dll` or `msvcp140.dll` and
  needs no Visual C++ Redistributable.
- The application's embedded manifest declares `PerMonitorV2` DPI awareness, so the window
  is crisp at 150% and 200% scaling. It requests `asInvoker`, so no elevation.
- The executable carries the Sesh icon (resource ID 1), product metadata
  (`ProductName`, `CompanyName`, `FileDescription`) and `AWSESHReleaseVersion`.
- Version is `MAJOR.MINOR.PATCH`; the full release string, including any
  `-beta.N`, is preserved in the string metadata and application Settings.

The package is unsigned. Windows SmartScreen may warn on first launch. Signing
is not part of this build.

### WSL workspace

On Windows, Settings > Integration > **Use WSL workspace** makes the native
desktop app use the same AWS workspace as the CLI/TUI in the default WSL distro,
under its default user. This is shared storage, not copying or synchronizing two
sets of files:

- SSO session definitions: Linux `~/.config/awsesh/sessions/`.
- SSO tokens, account/role caches, preferences, last selections and credential
  tracking: Linux `~/.local/share/awsesh/storage/`.
- AWS credentials: Linux `~/.aws/credentials`.

The Windows application launches the bundled Rust Linux helper through `wsl.exe`
when WSL is selected; AWS workflow operations then run inside Linux. No Bun, Node
or awsesh installation is required in WSL. An x64 WSL distribution is required. The
helper runs through `sh -lc`, so the Linux login environment's `XDG_CONFIG_HOME`
and `XDG_DATA_HOME` overrides apply. Exports only made in an interactive shell
are not necessarily available to the helper.

Desktop appearance, shortcuts, themes and window geometry stay on Windows.
**Settings > Appearance > Compact account list** fits more accounts on screen while
still showing the account ID and last-used profile. The
workspace selector is stored separately in Windows
`~/.config/awsesh/workspace.json` (or under `XDG_CONFIG_HOME`):

```json
{ "useWslWorkspace": true }
```

Switching waits until the app is idle, starts and checks the new helper, then
reloads its workspace. Failed switches leave the previous workspace selected.
If an already-selected WSL workspace cannot start, AWS operations fail rather
than silently using Windows data; Settings remains available to switch back.
Windows and WSL data are not automatically migrated or merged. The earlier
credential-only `useWslCredentials` setting is not promoted to a full workspace
selection; enable the new toggle explicitly.

The desktop refreshes its snapshot every 30 seconds; Refresh can show CLI/TUI
changes sooner. This does not add cross-process locking to the existing storage
format, so simultaneous writes from multiple clients still have the existing
read-modify-write race limitation.

For development, build the bundled Linux helper with `bun run build:desktop`
before enabling WSL mode in `dev:desktop`.

CI opens the packaged Windows app with sample data. Its Ubuntu WSL 2 checks use
the native desktop service to switch into temporary workspaces with the packaged
Linux helper. They also verify recovery after a helper exits during a mutation.
Release staging runs the same checks before uploading the Windows package.

## Architecture

- `src/main.rs`: transient state, navigation, preference debounce and serialized
  requests on a background worker that wakes Rune when responses arrive.
- `src/ui.rs`: Rune workspace, virtualized account sections, inspectors, settings,
  dialogs and the animated titlebar island.
- `src/platform.rs`: platform shortcuts, application menus and Windows acrylic.
- `src/select.rs`: searchable Rune component options.
- `src/theme.rs`: resolved palette transport types and the Rune/rune-kit adapter.
- `src/window_state.rs`: native window geometry persistence.
- `src/sdk.rs`: local workflow routing through `sesh-dispatch`, appearance through
  `sesh-appearance`, and Windows workspace selection and Linux helper transport
  through `sesh-workspace`.
- `src/update.rs`: update checks, install state and the restart once an update is
  staged.
- `src/updater_release.rs` and `src/updater_install.rs`: release selection,
  checksum verification, package and permission checks, staging and launch confirmation.
- `update/`: the shell and PowerShell swap scripts embedded in the native
  executable. `script/update.test.ts` exercises these same files with disposable
  installations rather than launching a real app.
- `build.rs`: Windows icon, application manifest and VERSIONINFO resources.
- `script/`: host dispatcher, per-platform packaging, package validation and the
  Scoop manifest generator.

Account sections construct rows lazily with stable account-ID keys. Search text,
group names and visible-list projections are cached and invalidated when snapshots,
queries or collapsed groups change. Account menus are built only when opened.

Foreground requests run serially off the UI thread. Background account
revalidation can run while the worker handles foreground requests. The WSL helper
stays alive across requests and closes with the app. Snapshots exclude access
tokens, device secrets and role credentials. The app shares the CLI/TUI's XDG
configuration and data directories and `~/.aws`.

The macOS toolbar design was inspired by
[Zeron](https://github.com/zeronsh/zeron). Rune keeps the real AppKit traffic lights
at `(18, 14)` while the sidebar folds and the rounded island fades in underneath.
The native controls, sidebar toggle and command search remain stationary; the organization toolbar and
account pane follow the sidebar. Interruptions retarget the existing spring, and
Rune honors the system's reduced-motion preference. Sidebar toggles animate from
the toolbar, keyboard shortcut, settings and native menu.
The titlebar retains native dragging, double-click and fullscreen behavior.
Windows uses Rune's custom titlebar with native resize/snap integration and
system acrylic when translucency is enabled.

## Limitations

- Rune is pre-release; framework updates require rechecking native titlebar,
  accessibility and platform behavior.
- AWS path overrides (`AWS_CONFIG_FILE`, `AWS_SHARED_CREDENTIALS_FILE`,
  `AWS_PROFILE`) are not honored; the helper always uses `~/.aws`, matching macOS.
