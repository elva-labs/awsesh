# Desktop redesign

The desktop app worked, but it was slow to scan. Account rows took two lines
and repeated the same icon, so about eight accounts fit on screen. Nothing
showed what **Set credentials** writes, or which credentials were close to
expiring until you opened the Credentials screen.

This redesign makes the account list denser and puts credential expiry first.
The screenshots are real snapshots of the app (`--scene … --snap`).

| Before | After |
|---|---|
| ![Before](screenshots/before-accounts.png) | ![After](screenshots/accounts.png) |

## What changed

- **One-line account rows.** Favorite, name, account ID and, when the account
  has credentials, the profile and time left. Rows are 36 points tall (28 in
  compact mode) instead of 74 (48).
- **One shape for time left.** A short bar drains as a credential ages. It
  appears in account rows, the credentials table and the profile preview, in
  the theme's primary color while live, warning under an hour, and error once
  expired.
- **Profile preview.** The inspector shows the redacted block that Set
  credentials writes to `~/.aws/credentials`, with the profile name, region and
  expiry, and how to use it (`--profile name`, or that `default` needs no
  flag). It keeps one height whether or not the profile exists, so the buttons
  below never move.
- **Credentials table.** Profile, account, role and time left. A new **Renew**
  action sets credentials again for the same account and role, and becomes the
  primary action when a credential expires within the hour.
- **Organization status.** Sidebar organizations use a filled dot when signed
  in and an outline when signed out, instead of a check or a yellow warning
  icon. The toolbar shows the organization, its account count and whether you
  are signed in, with a **Sign in** button when you are not. Cached accounts
  are no longer dimmed while signed out.
- **Credentials in the sidebar** show an amber dot when a credential has
  expired or expires within the hour.
- **Sign-in** shows the one-time code in its own box, with a line saying the
  app is waiting for approval in the browser, and **Open browser** as the
  accent button.
- **Settings** use label-and-control rows, with a segmented control for color
  mode.

## Theme mapping

The default palette is cool grey with a deep teal accent. Each surface maps
onto an existing `Palette` slot, so bundled themes keep working.

| Surface | Theme slot | Default light | Default dark |
|---|---|---|---|
| Window and sidebar | `backgroundPanel` | `#E6EBEA` | `#111716` |
| Account list, inspector, settings | `background` | `#FAFCFB` | `#172020` |
| Inputs and the profile preview | `backgroundElement` | `#EFF3F2` | `#131A19` |
| Buttons, menus and dialogs | `backgroundMenu` | `#FFFFFF` | `#1F2928` |
| Text | `text` | `#142120` | `#E1E9E7` |
| Secondary text | `textMuted` | `#586765` | `#95A4A1` |
| Lines | `borderSubtle` | `#D2DAD8` | `#2A3533` |
| Accent, live credentials, signed in | `primary` | `#136D77` | `#58BDC4` |
| Expires within the hour | `warning` | `#A86A12` | `#E2A84B` |
| Expired, destructive actions | `error` | `#BF3B2A` | `#EE7B67` |

## Kept as before

- **Roles stay in a dropdown.** A list of roles changes height when roles load
  and pushes the buttons around. The inspector is tested to stay still while
  roles load, and the dropdown keeps it that way.
- **The status bar stays.** It carries progress ("Setting credentials…") and
  errors. Moving those into toasts needs timing and dismissal rules of their
  own.
- **System fonts.** Rune only embeds Inter on native targets, so the app keeps
  `system-ui` and `ui-monospace`. The snapshots were rendered on Linux, so they
  show Inter and the Linux monospace font rather than SF Pro and SF Mono.
- **Command bar** structure, apart from sizes.

## Screenshots

| | |
|---|---|
| ![Overview, dark](screenshots/overview-dark.png) | ![Overview, light](screenshots/overview-light.png) |
| ![Credentials](screenshots/credentials.png) | ![Signed out](screenshots/signed-out.png) |
| ![Sign-in with the one-time code](screenshots/sign-in.png) | ![Settings](screenshots/settings.png) |

Regenerate them from `packages/desktop` with:

```sh
cargo run --features rune/tooling -- --scene overview --size 1200x780 --snap overview.png
```
