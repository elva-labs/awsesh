# awsesh

A modern AWS SSO session manager based on an SDK, with an interactive TUI, powerful CLI and a desktop app.

![awsesh hero](assets/hero.png)

## Features

- Interactive terminal UI for managing AWS SSO sessions
- Interactive CLI if that's more your jam
- Native desktop app (macOS and Windows) if you prefer to not use the terminal
- Fast fuzzy search across accounts and roles
- Multiple SSO profile support
- Automatic credential management
- Remappable keybindings
- Browser integration for quick AWS Console access
- Shell integration with environment variable exports
- Reusable SDK for building your own tools
- XDG Base Directory compliant

## Installation

Homebrew, Scoop, and release downloads install published builds. The architecture
and build instructions below describe the source in this checkout.

### Homebrew TUI/CLI (macOS/Linux)

```sh
brew tap elva-labs/elva
brew install awsesh
```

### Pre-built Binaries

Download the latest release from the [Releases page](https://github.com/elva-labs/awsesh/releases/latest).
Extract `awsesh` (or `awsesh.exe`) from the terminal archive and put it on your
`PATH`. On Linux, match your architecture and libc (GNU or musl); on x64
without AVX2, choose a `-baseline` archive. Homebrew also installs `sesh` as a
symlink to `awsesh`.

### macOS Desktop Application

Sesh supports Apple Silicon on macOS 13 or later.

```sh
brew install --cask elva-labs/elva/awsesh-desktop
```

### Windows Desktop Application

On Windows 11 x64, Sesh supports both local and WSL workspaces.

```powershell
scoop bucket add elva https://github.com/elva-labs/scoop-elva
scoop install elva/awsesh-desktop
```

### Build from Source

The native build uses [Bun](https://bun.sh) 1.4.4, Rust 1.99.0, and a host
toolchain: Xcode Command Line Tools on macOS, MSVC and the Windows SDK on
Windows, or a C compiler on GNU/Linux. For musl, x64 needs Zig and ARM64
needs a native ARM64 builder with `musl-gcc`.
The terminal build downloads and checks the SHA-256 digest of the pinned
OpenTUI native library. It requires Python 3 to extract that library.

```sh
git clone https://github.com/elva-labs/awsesh.git
cd awsesh
# Until the Rust migration lands on main:
git switch feat/shared-rust-core
bun install --frozen-lockfile
bun run build
bun run start --help
```

`bun run start` launches the already-built host binary. Rebuild after changing
the Rust code. Installed terminal archives contain the executable itself and do
not require Bun. Run `awsesh --licenses` to see the bundled native notices.

Run `bun run test:cli` after building the terminal, or set `AWSESH_CLI_BINARY`
to an extracted executable to test a specific archive. To run the SDK and desktop
packaging tests, build the native SDK addon for your host into
`packages/core/src/prebuilds` before running `bun run test`. For example, on macOS ARM64:

```sh
bun run packages/core/script/build-native.ts aarch64-apple-darwin packages/core/src/prebuilds
bun run test
AWSESH_CORE_PREBUILDS="$PWD/packages/core/src/prebuilds" bun run build:sdk
```

---

## Architecture

The two apps and both SDKs share the same Rust implementation of AWS and storage operations.

```mermaid
flowchart TD
    CLI["Terminal commands<br/>awsesh"] --> Terminal
    TUI["Interactive terminal UI<br/>OpenTUI"] --> Terminal
    Terminal["One terminal executable · Rust"] --> Core

    Desktop["Sesh Desktop · Rust / Rune"] -->|macOS or Windows workspace| Core
    Desktop -->|WSL workspace| Helper["Linux helper · Rust"]
    Helper --> Core

    RustApp["Your Rust application"] --> RustSDK
    JSApp["Your Node or Bun application"] --> TS["@awsesh/core<br/>TypeScript SDK"]
    TS --> Binding["Native binding · Rust"]
    Binding --> RustSDK["sesh-sdk<br/>Rust SDK"]
    RustSDK --> Core

    Core["Shared Rust implementation<br/>SSO login · sessions · credentials<br/>profiles · access sets · storage"]

    classDef shared fill:#164e63,stroke:#0891b2,color:#fff
    class Core shared
```

Local desktop operations run in-process. When you select a WSL workspace,
AWS operations run inside that Linux distribution; appearance settings stay on
Windows. See the [Rust component map](crates/README.md) for the individual crates.

Linux GNU release artifacts must not require symbols newer than `GLIBC_2.17`.
This is separate from the CPU requirement: the x64 baseline build must also run
without AVX2. Both checks apply to the packaged executable, not just to its Rust
compiler flags.

## Desktop Application

To build the desktop app, follow the [platform prerequisites](packages/desktop/README.md#development)
and run the command below. On Windows, packaging also requires `AWSESH_WSL_HELPER`
to point to the matching Linux x64 musl helper.

```sh
bun run build:desktop
```

![sesh desktop app](assets/mac-app.png)

---

## Interactive TUI

Launch the interactive terminal interface:

```sh
awsesh
```

![awsesh tui overview](assets/tui.gif)

### Navigation

| Key | Action |
|-----|--------|
| `j` / `k` or arrows | Navigate up/down |
| `Enter` | Select item |
| `Esc` | Go back or clear the current filter |
| `/` | Filter the current list |
| `Ctrl+P` | Open command palette |
| `?` | Show help |

### Managing SSO Profiles

![awsesh profile management](assets/profile-management.png)

| Key | Action |
|-----|--------|
| `a` | Add new SSO session |
| `e` | Edit selected profile |
| `d` | Delete selected profile |
| `s` | Open access sets |

### Account & Role Selection

![awsesh account selection](assets/account-selection.png)

| Key | Action |
|-----|--------|
| `r` | View roles for the selected account |
| `R` | Refresh account list |
| `o` | Choose a role to open in the AWS Console |
| `Ctrl+P` | Find **Set Region** or **Set CLI Profile** |

### Active Sessions

View and manage your active credential sessions:

![awsesh sessions](assets/sessions.png)

---

## CLI

![awsesh CLI walkthrough](assets/cli.gif)

### Quick Usage

```sh
# Set credentials
awsesh set

# Example: use the Engineering session's ReadOnly role in the Payments account
awsesh session Engineering Payments ReadOnly

# Check current identity
awsesh whoami

# List configured SSO sessions
awsesh sessions

# List cached accounts
awsesh accounts --cached
```

### Commands

| Command | Description |
|---------|-------------|
| `awsesh` | Launch interactive TUI |
| `awsesh set [sso] [account] [role]` | Set credentials interactively or directly |
| `awsesh whoami` | Show the current role or access set recorded by awsesh |
| `awsesh sessions` | List configured SSO sessions |
| `awsesh accounts [session]` | List AWS accounts; use `--cached` to read only local data |
| `awsesh credentials` | List active credentials tracked by awsesh |
| `awsesh session <sso> <account> [role]` | Use a cached SSO login (or pass `--account-id <12-digit-id>`) |
| `awsesh exec [target] -- <command>` | Run a command with scoped AWS credentials without mutating `~/.aws/credentials` |
| `awsesh trust [target]` | Review and approve targets defined in `awsesh.toml` (shared across git worktrees) |
| `awsesh auth <sso>` | Authenticate with SSO |
| `awsesh access-set list/define/replace/remove/exec` | Manage and assume saved AWS access sets |
| `awsesh migrate` | Migrate from old awsesh config |
| `awsesh config` | Open config directory |
| `awsesh data` | Open data directory |

### Options

```text
awsesh [options]

Options:
  -e, --eval              Output environment variables for shell eval
  -b, --browser           Open the AWS Console for the active default profile
      --licenses          Print bundled license notices
  -v, --version           Show version
  -h, --help              Show help
```

`awsesh set` and `awsesh session` also accept `--region` (`-r`), `--profile`
(`-p`), `--account-id`, `--start-url`, and `--role`. Use `awsesh <command> --help`
for that command’s arguments and options.

### Project Config (`awsesh.toml`) & Scoped `exec`

Commit a declarative `awsesh.toml` (containing only non-secret account/role metadata) to your repository root or package directory:

```toml
[defaults]
start_url = "https://my-org.awsapps.com/start"
sso_region = "eu-north-1"
region = "eu-north-1"

[targets.dev]
account_id = "123456789012"
role = "AWSAdministratorAccess"
```

Review and trust the repository targets once, then run commands with scoped credentials (without touching `~/.aws/credentials`):

```sh
awsesh trust
awsesh exec dev -- pnpm run deploy:dev
```

Trust approvals are keyed by the repository's shared Git common directory (`git_common_dir`), so linked Git worktrees (including headless AI agents) inherit the approval automatically while any modification to a target's account, role, region, or start URL invalidates trust until re-approved.

### Access Sets

- **Desktop:** Choose **Access sets** in the sidebar, then **Create access set** or select
  an existing set. Use **Add profile**, **Edit**, or **Remove** to manage its
  aliases. Double-click a saved set to assume it, or right-click it for
  **Assume set**, **Edit access set…** (including rename), or **Delete access set…**. Assuming obtains credentials for each
  member under its alias.
- **TUI:** Press `s` on the sessions screen. Press `a` to create a set, or
  `Enter` to inspect one. Inside a set, `a` adds a profile and `Enter` on a
  profile opens its actions. Press `d` to remove the highlighted profile, or
  press `d` in the sets list to delete the highlighted set. Both ask for
  confirmation. Press `o` to assume the set without leaving the TUI.

An access set contains one named profile per AWS account. Assuming the set
updates its named profiles in your normal AWS files, just as **Assume set**
does in the desktop and TUI. The CLI command returns without opening a shell.
The default profile stays unchanged: use `aws --profile <alias> …` to select a
member. After assuming a set, `awsesh whoami` shows the set name and its active
profiles. `awsesh whoami --json` reports the name in `accessSet` and the active
members in `profiles`. Use `aws --profile <alias> sts get-caller-identity` to
check which identity AWS uses for a member of the set.

In the TUI and desktop editors, leave the profile alias blank to use the
suggested account-and-role name (for example, `payments-dev-readonly`).
Each `--profile` takes an alias, an existing local SSO session name, a 12-digit
account ID, and an IAM role name.

```sh
awsesh access-set define delivery \
  --profile dev company 012345678901 Developer \
  --profile prod-read company 098765432109 ReadOnly
awsesh access-set list
awsesh auth company
awsesh access-set exec delivery
aws --profile dev sts get-caller-identity
aws --profile prod-read sts get-caller-identity
```

Pass `--` followed by a command to write the profiles to your normal AWS files,
run the command once, and return its exit status:

```sh
awsesh access-set exec delivery -- aws --profile dev sts get-caller-identity
```

To expose a set only to the current terminal and its child processes, use
`--eval` (`-e`) without a command. In Bash or Zsh:

```sh
eval "$(awsesh access-set exec delivery --eval)"
aws --profile dev sts get-caller-identity
aws --profile prod-read sts get-caller-identity
```

In Fish:

```fish
eval (env SHELL=(status fish-path) awsesh access-set exec delivery --eval | string collect)
```

The scoped environment clears inherited AWS credential selectors and has no
default profile. It uses a private cached config containing the aliases and
`credential_process` commands; it leaves your normal AWS files and `awsesh
whoami` unchanged. A scoped profile obtains role credentials on demand while
the cached SSO login is valid. If it expires, run `awsesh auth <session>` again.
Exit the shell to discard the scoped environment. Cached configs contain no
AWS keys and are cleaned up after 30 days on a subsequent scoped activation.

Use `replace <name>` (or run `define <name>` again) with the complete list of
bindings to update an access set, including after renaming a referenced SSO
session. `list --json` prints the saved definitions, and `remove <name>` removes
a saved definition. `awsesh access-sets` and `awsesh profiles` are aliases.

### Shell Integration

To select a role in the picker and apply its exports to your current shell, add
one of these helpers to your shell config. Use `awsesh` directly for commands
that print listings or help. Quit the picker after choosing a role to apply the
most recent successful selection.

**Bash/Zsh:**

```bash
awsesh_pick() {
    local exports
    exports=$(command awsesh --eval) || return "$?"
    eval "$exports"
}
```

**Fish:**

```fish
function awsesh_pick
    set -l exports "$(env SHELL=(status fish-path) awsesh --eval)"
    or return $status
    eval "$exports"
end
```

Selecting an individual role writes credentials and emits shell exports for the
credentials and session metadata. For shell-scoped access sets, use
`access-set exec --eval` as shown above.

- `AWS_PROFILE`
- `AWSESH_ACCOUNT_ID`
- `AWSESH_ACCOUNT_NAME`
- `AWSESH_ROLE_NAME`
- `AWSESH_SESSION_NAME`
- `AWS_REGION`
- `AWS_ACCESS_KEY_ID`
- `AWS_SECRET_ACCESS_KEY`
- `AWS_SESSION_TOKEN`
- `AWS_SESSION_EXPIRATION`

## SDKs

**Rust:** Depend on [`sesh-sdk`](crates/sesh-sdk/) by path. It exposes workflows,
SSO, credentials, profiles, and storage without Node or a frontend.

**TypeScript:** Install `@awsesh/core` for Node 20+ or Bun. In this source tree,
the TypeScript package calls the Rust SDK through a native addon; your application
does not need the `awsesh` executable. The install commands use the published
package, not your local build.

```sh
npm install @awsesh/core
# or
bun add @awsesh/core
```

```typescript
import { homedir } from "node:os"
import { join } from "node:path"
import { createAwsesh } from "@awsesh/core"

const home = homedir()
const awsesh = createAwsesh({
  configDir: join(process.env.XDG_CONFIG_HOME || join(home, ".config"), "awsesh"),
  dataDir: join(process.env.XDG_DATA_HOME || join(home, ".local/share"), "awsesh"),
  awsDir: join(home, ".aws"),
})

console.log(await awsesh.sessions.list())
```

See the [TypeScript SDK quick start](packages/core/README.md#quick-start) for
sign-in, account selection, and credential retrieval. The separate
[example app](https://github.com/elva-labs/awsesh-sdk-example) pins its own SDK
version; it does not automatically use this checkout.

---

## Themes

Awsesh includes 35 named themes shared by the TUI and native desktop app, plus
`system`. The TUI uses terminal colors when the terminal supplies them; desktop
uses its native palette in system mode. Both discover
custom JSON definitions in `~/.config/awsesh/themes/`, with independent selections.
In the TUI, open **Settings → Theme** and move through the list to preview each
theme. Select one to save it, or dismiss the picker to restore your previous colors.
See [the shared theme format](packages/themes/README.md).

![awsesh themes overview](assets/themes.gif)

---

## Migrating from Go Version

To upgrade an installation from the original Go version, preview the legacy
session definitions, then confirm the migration:

```sh
awsesh migrate --dry-run
awsesh migrate
```

Options:

- `--dry-run` - Preview changes without applying
- `--force` - Migrate even if new-format sessions exist; same-name sessions can be overwritten

The command saves the legacy `awsesh` definitions to `awsesh.bak` beside the
original, writes JSON session records, and removes `awsesh`, `awsesh-tokens`,
and `awsesh-accounts` after a successful conversion. It does not import old
tokens. Sign in again to populate the new cache. Do not remove the AWS `config`
or `credentials` files when troubleshooting a migration.

---

## Configuration

Set `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, or `XDG_CACHE_HOME` to override these defaults:

| Location | Purpose |
|----------|---------|
| `~/.config/awsesh/` | Configuration files |
| `~/.local/share/awsesh/` | Data storage (tokens, cache, preferences) |
| `~/.cache/awsesh/access-sets/` | Scoped access-set configuration |

### Settings

Access settings via `Ctrl+P` > Settings in the TUI, or edit `~/.config/awsesh/config.json`:

```json
{
  "theme": "github",
  "theme_mode": "dark"
}
```

---

## Releases

Start from a clean checkout with GitHub CLI authenticated for this repository.
Choose an unused version newer than the base and run these steps in the same
Bash or Zsh shell. Never move an existing tag or replace staged artifacts.

**1. Prepare a version PR**

```sh
read -r version  # Enter an unused version, for example 1.7.0 (without the v prefix).

git fetch origin main
git switch -c "release/v$version" origin/main
bun install --frozen-lockfile
bun run release:prepare "$version"
git add package.json bun.lock packages/*/package.json packages/desktop/Cargo.{toml,lock} crates/sesh-cli/Cargo.{toml,lock}
git commit -m "chore(release): prepare v$version"
git push -u origin "release/v$version"
gh pr create --base main --fill
```

Version-only PRs use a fast check when the exact `main` base passed full CI,
including the terminal and SDK matrices and the packaged Windows/WSL check.
Otherwise the required `ci` check waits for the full suite.

**2. Merge after review and CI, then tag the resulting commit**

The merged commit is read from the version PR, including rebase merges. Wait
for the **push to `main`** CI run for that exact SHA to succeed before tagging;
the PR run is not a substitute. If the release needs a later reviewed `main`
commit, use its successful push run and confirm it still carries the prepared
version.

```sh
git fetch origin main
commit=$(gh pr view "release/v$version" --json mergeCommit --jq '.mergeCommit.oid')
git tag "v$version" "$commit"
git push origin "v$version"
```

**3. Wait for staging to pass, review the candidate, then publish**

Pushing the tag builds the terminal archives, platform SDK prebuilds, and native
desktop packages. Staging assembles the SDK from the verified prebuilds. Publishing
uses the staged artifacts; it does not rebuild them.

If staging started before the `main` CI run finished, wait for that run to
succeed, then retry staging for the **same tag**. Do not move the tag or
publish an incomplete draft.

```sh
gh workflow run release.yml --ref "v$version" -f operation=publish -f tag="v$version"
```

---

## Acknowledgments

Thanks to [Anomaly](https://github.com/anomalyco) for [Rune](https://github.com/anomalyco/rune),
which powers the desktop interface, and [OpenTUI](https://github.com/anomalyco/opentui),
which powers the terminal interface. The structure of [OpenCode](https://github.com/anomalyco/opencode)
also inspired the awsesh refactor.

Thanks also to [Zeron](https://zeron.sh/), whose [open-source implementation](https://github.com/zeronsh/zeron) inspired the desktop app's look.

---

## License

MIT - see [LICENSE](LICENSE) for details.
