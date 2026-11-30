# Desktop redesign proposal

The desktop app works, but it is slow to scan. Account rows take two lines and
repeat the same icon, so about eight accounts fit on screen. Roles are hidden
in a dropdown. Nothing shows what **Set credentials** writes, or which
credentials are close to expiring until you open the Credentials screen.

This proposal makes the account list denser and puts credential expiry first.
It is a mockup only. No app code changes yet.

![Accounts, dark](screenshots/accounts-dark.png)

## What changes

- **One-line account rows.** Name, account ID, and on the right the profile
  and time left when the account has live credentials. Roughly twice as many
  accounts fit.
- **One shape for time left.** A short bar that drains as credentials age.
  It appears in account rows, the credentials table and the profile preview.
  It uses the theme's primary color while live, warning under an hour, and
  error once expired.
- **Roles as a radio list.** One click to pick a role. The default role is
  starred, and any other role offers **Make default** on hover.
- **Profile preview.** The inspector shows the redacted block that Set
  credentials writes to `~/.aws/credentials`, plus how to use it
  (`--profile name`, or that `default` needs no flag).
- **Credentials table.** Profile, account, role and time left, with the
  soonest to expire first. A new **Renew** action rewrites a profile with the
  same account and role.
- **Signed-out organizations stay readable.** Cached accounts are not dimmed.
  Sign-in sits in the header and in the inspector, where it explains why you
  need it.
- **Quieter chrome.** The status bar goes away and short messages become
  toasts. Signed-out organizations use a hollow dot instead of a yellow
  warning icon. The Credentials entry in the sidebar shows an amber dot when
  something expires within the hour.
- **Command bar groups.** Commands are grouped by selected account,
  organizations and app, with shortcuts shown.

## Theme mapping

The default palette is cool grey with a deep teal accent. Every token maps onto
an existing `Palette` slot, so all bundled themes keep working.

| Design token | Theme slot | Default light | Default dark |
|---|---|---|---|
| Canvas (sidebar, window) | `background` | `#E6EBEA` | `#111716` |
| Sheet (list, inspector) | `backgroundPanel` | `#FAFCFB` | `#172020` |
| Raised (buttons, dialogs) | `backgroundMenu` | `#FFFFFF` | `#1F2928` |
| Sunken (inputs, preview) | `backgroundElement` | `#EFF3F2` | `#131A19` |
| Text | `text` | `#142120` | `#E1E9E7` |
| Secondary text | `textMuted` | `#586765` | `#95A4A1` |
| Lines | `border`, `borderSubtle` | `#D2DAD8` | `#2A3533` |
| Accent, live, signed in | `primary` | `#136D77` | `#58BDC4` |
| Expires within the hour | `warning` | `#A86A12` | `#E2A84B` |
| Expired, destructive | `error` | `#BF3B2A` | `#EE7B67` |

## Type

IBM Plex Sans for the interface and IBM Plex Mono for account IDs, profile
names, regions and the credentials preview. Rune already embeds Plex Mono.
Plex Sans would be bundled or named in `AppSpec::families` ahead of
`system-ui`. Sizes: 12 for labels, 13 for body and rows, 17 for pane titles,
21 for the inspector title.

## Implementation notes

- Most of the work is in `packages/desktop/src/ui.rs` (rows, inspector,
  credentials table, sidebar, dialogs) and `theme.rs` (default palette and
  slot mapping).
- Keep existing element keys where tests rely on them.
- **Renew** reuses the Set credentials request with the credential's account,
  role, profile and region.
- Not covered: the access sets UI from #140, and the Windows custom titlebar,
  which needs its own pass.

## Open questions

- Rename **Add SSO session** to **Add organization** to match the sidebar
  heading?
- Add **Renew** to the Credentials screen?
- Drop the status bar in favor of toasts?
- Bundle Plex Sans, or keep the system font and adopt only the layout?

## Prototype

Open [`prototype.html`](prototype.html) in a browser. It is interactive: pick
roles, set credentials, sign in, ⌘K for the command bar, ⌘-click or
Shift-click for multi-select. Jump to a scene with `?scene=` (`accounts`,
`unset`, `signedout`, `bulk`, `credentials`, `signin`, `commands`, `settings`)
and `&mode=light` or `&mode=dark`. Account names and IDs are sample data.

## Screenshots

| | |
|---|---|
| ![Accounts, light](screenshots/accounts-light.png) | ![Before credentials are set](screenshots/unset-light.png) |
| ![Credentials, dark](screenshots/credentials-dark.png) | ![Credentials, light](screenshots/credentials-light.png) |
| ![Signed out](screenshots/signedout-dark.png) | ![Sign-in](screenshots/signin-light.png) |
| ![Multi-select](screenshots/bulk-light.png) | ![Command bar](screenshots/commands-dark.png) |
| ![Settings](screenshots/settings-light.png) | |
