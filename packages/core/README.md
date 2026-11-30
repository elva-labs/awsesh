# @awsesh/core

AWS SSO session management SDK for Node.js 20+ and Bun.

## Installation

```sh
npm install @awsesh/core
# or
bun add @awsesh/core
```

## Quick Start

```typescript
import { createAwsesh } from "@awsesh/core"

const awsesh = createAwsesh({
  configDir: "/home/user/.config/awsesh",
  dataDir: "/home/user/.local/share/awsesh",
  awsDir: "/home/user/.aws",
})

// List available SSO sessions
const sessions = await awsesh.sessions.list()

// Authenticate and get credentials
const session = sessions[0]
const loginInfo = await awsesh.sso.startLogin(session)

// Open this URL in browser for user to authenticate
console.log(loginInfo.verificationUriComplete)

// Poll until user completes authentication
const token = await awsesh.sso.pollForToken(session, loginInfo)

// List accessible accounts
const accounts = await awsesh.sso.listAccounts(session, token.token)

// Get credentials for a role
const creds = await awsesh.sso.getCredentials(
  session,
  token.token,
  accounts[0].accountId,
  "AdministratorAccess"
)

console.log(creds.accessKeyId)
```

For a complete working example, see [awsesh-sdk-example](https://github.com/elva-labs/awsesh-sdk-example).

---

## API Reference

### `createWorkflow(awsesh)`

Presentation-independent operations for interactive clients, including the native
macOS app. Workflow results contain display metadata, never AWS credentials or
access tokens. All methods are asynchronous.

```typescript
import { createAwsesh, createWorkflow } from "@awsesh/core"

const workflow = createWorkflow(createAwsesh(options))
const login = await workflow.startLogin("production")
// Present login.url and login.code; pollLogin waits the AWS polling interval.
while (!(await workflow.pollLogin("production")).complete) {}
const state = await workflow.selectSession("production")
await workflow.loadRoles("production", state.accounts[0].accountId)
await workflow.assumeRole("production", state.accounts[0].accountId, "ReadOnly")
```

Available operations: `snapshot`, `selectSession` (optional force refresh),
`saveSession` (optional create-only flag), `removeSession`, `startLogin`,
`pollLogin`, `cancelLogin`, `loadRoles`, `preferRole`, `setRegion`, `setProfile`,
`pinAccount`, `setAccountGroup`, `renameAccountGroup`, `removeAccountGroup`,
`collapseAccountGroup`, `assumeRole`, `consoleUrl`, `clearCredential`, `signOut`,
and `setAppearance`.

The five account layout operations are also available under `workflow.layout`.
They return the persisted `AccountLayout` without rebuilding a snapshot. The
top-level variants still return snapshots. At the SDK level, `accountLayout.updateAndGet`
returns the persisted layout, while `accountLayout.update` still returns `Promise<void>`.

Snapshots include sessions and their authentication status, cached accounts with
role/region/profile preferences and their pin and group, the session's collapsed
groups, active credential metadata, last selection/session,
and the desktop appearance preference (`system`, `light`, or `dark`).
`signOut` removes local tokens and tracked credential profiles, not browser sessions.

### `createAwsesh(options)`

Creates an awsesh instance with all SDK functionality.

```typescript
interface AwseshOptions {
  configDir: string  // Directory for configuration (e.g., ~/.config/awsesh)
  dataDir: string    // Directory for data storage (e.g., ~/.local/share/awsesh)
  awsDir: string     // AWS directory (e.g., ~/.aws)
}

const awsesh = createAwsesh(options)
```

### Access Sets

Pass `ProfileBinding[]` (each binding has `alias`, `sessionName`, `accountId`,
and `roleName`) to `awsesh.profileSets.resolve(profiles)` to validate the
bindings and resolve their regions from the local SSO sessions. This requires
no login or AWS requests.

`awsesh.profileSets.withEnvironment(profiles, { credentialCommand }, run)`
calls `run(env)` with temporary AWS config and credentials file paths for the
named profiles. Pass `env` to the subprocess and await its exit in `run`; the
SDK deletes the files when the callback finishes. Each profile's
`credential_process` invokes the supplied command prefix with one opaque
binding argument. The helper should write
`JSON.stringify(await awsesh.profileSets.credentialProcess(binding))` to
stdout, using the same awsesh config and data directories. Errors should be
reported on stderr with a nonzero exit status.

Use `awsesh.profileGroups.save(name, profiles)` to save or replace a local
access set, `get(name)` to load it, `list()` to enumerate sets, and `remove(name)`
to remove a set. Removing an already absent set succeeds. Profile set resolution
and execution also accept bindings directly, without a saved set.

To assume a saved set, call `await createWorkflow(awsesh).assumeAccessSet(name)`.
Each account ID may appear only once in the set. The operation obtains all
members' role credentials before writing them under the named aliases and
returns their `ActiveCredential` records. It leaves the default profile alone.

### Workspace Bindings

`awsesh.workspaces` is also available as `createWorkflow(awsesh).workspaces`.
Lookups use real paths and walk from the supplied directory toward the root of
the current Git checkout (or the filesystem root outside Git). The nearest
personal binding takes precedence over shared declarations; otherwise the
nearest shared declaration wins.

| Method | Contract |
| --- | --- |
| `bind(folder, setName): Promise<void>` | Explicitly bind this exact folder to an existing local access set and approve its current targets. Rebinding replaces the local binding. The workspace follows edits to that set, but changed targets require approval. |
| `unbind(folder): Promise<void>` | Remove the personal binding at this exact folder. A shared or inherited binding may become effective. |
| `share(folder, setName): Promise<void>` | Write or replace this exact folder’s `.sesh/workspace.json` with a portable snapshot of an existing access set. Removes a personal override at the same folder. It rejects unrelated content and symlinks at the declaration path and does not approve the shared snapshot. To edit the snapshot from an access set, edit the set and share it again. |
| `describe(folder): Promise<WorkspaceDescription \| undefined>` | Return `{ root, name, kind, profiles, organizations }` for discovery without requiring a local SSO session or mapping. Each profile has `{ alias, accountId, roleName, org, region? }`; `kind` is `"personal"` or `"shared"`. For personal bindings, `org` is the local session name. `organizations` is empty for personal and legacy shared bindings. |
| `list(): Promise<WorkspaceDescription[]>` | Return current descriptions for known workspace roots on this host, sorted by root. Omit missing folders, roots that no longer have an effective binding of their own, and invalid or unreadable entries. No local SSO session, mapping, or approval is required. |
| `inspect(folder): Promise<WorkspaceBinding \| undefined>` | Return `{ root, revision, source, targets, trust }` with resolved local sessions and regions. `trust` is `"untrusted"`, `"changed"`, or `"trusted"`. Resolution errors, including missing or ambiguous mappings and invalid definitions, are reported as rejections. |
| `mapOrganization(org, sessionName): Promise<void>` | Record an explicit mapping to an existing local SSO session. When a portable identity is present, resolution requires that the mapped session match it. |
| `trust(folder, revision?): Promise<WorkspaceBinding>` | Approve the resolved workspace and return it with `trust: "trusted"`. Pass the revision from `inspect` to reject a stale review. |
| `withEnvironment(folder, { credentialCommand, env? }, run): Promise<T>` | Run `run(env)` with only the approved, pinned profiles in an isolated AWS environment, using the same credential helper contract as `profileSets.withEnvironment`. Rejects unapproved or changed grants. |
| `createWorkflow(awsesh).assumeWorkspace(folder): Promise<ActiveCredential[]>` | Explicitly assume an approved workspace and persist its named profiles. Uses the same all-member credential write and selection tracking as `assumeAccessSet`; `whoami` reports the set name and the default profile is left alone. Rejects unapproved or changed grants. |

`describe` and `inspect` return `undefined` when no binding exists. Listing,
discovery, inspection, sharing and approval do not authenticate, request
credentials, or modify AWS credential files.

The host-local index records canonical binding roots when a personal binding or
shared declaration is created, or when workspace lookup (for example, in the
CLI or TUI) encounters a valid definition. Looking up a subfolder records the
binding’s root. Existing bindings are enrolled as they are encountered; listing
does not scan for unopened repositories or backfill old personal bindings.

Sharing writes a version 2 declaration with the set `name`, `organizations`
(portable IDs mapped to `{ startUrl, ssoRegion }`), and `profiles` (full account
IDs, aliases, roles, organization IDs and pinned regions). A pinned region
comes from the author’s account-region preference, falling back to the
author’s session default. Both workspace assume and scoped execution use that
region regardless of the consumer’s defaults or preferences. The file contains
no local session names, tokens, or credentials. With no explicit mapping, a
portable identity resolves automatically when exactly one local session matches
the SSO region and HTTPS start URL (ignoring trailing slashes). A matching name
alone does not resolve an organization.

Version 1 declarations still require explicit organization mappings and use
the folder’s name for discovery and selection tracking. They can omit per-profile
regions, in which case workspace activation and scoped execution use the mapped
session’s default. Existing approvals remain valid for unchanged targets.

Persistent activation uses the same profile ownership checks as a saved access
set. If an edited workspace points an alias at a different account, role, or
local SSO session, clear the previously tracked profile before assuming it.

### Editor and desktop integrations

Pass the folder the user is working in: an editor's selected workspace folder,
the TUI's launch directory, or a directory chosen in the desktop app. For
multi-root editors, resolve each folder separately. Use `describe` to recommend
the configured set before the user maps organizations or signs in.

```ts
const binding = await workflow.workspaces.inspect(folder)
if (binding && binding.trust !== "trusted" && await confirmTargets(binding)) {
  await workflow.workspaces.trust(folder, binding.revision)
}
```

Here `confirmTargets` is your UI: show the source and each alias, session,
account ID and role. Passing the inspected revision prevents a grant edited
while the prompt was open from being approved unseen. Respect the host
editor's workspace trust before offering approval or execution.

For a **workspace terminal**, call `withEnvironment(folder, options, run)`.
Use a trusted installed CLI or bundled helper as `options.credentialCommand`
(for this CLI: `[absoluteAwseshPath, "access-set", "credential-process"]`).
The helper must use the same Sesh directories as the extension. Create the
terminal with the returned environment instead of merging it over inherited
AWS credentials. For VS Code, use `createTerminal({ cwd: folder, env,
strictEnv: true, name: "Sesh workspace" })` and keep `run` pending until **that
terminal** closes; returning early removes its config. Do not set a window-wide
`AWS_PROFILE`. Each command chooses its own alias. This applies when launching
a terminal, not retroactively to an existing shell.

### `profileNames.getAll(sessionName)`

Reads the configured CLI profile names for a session in one call. The result is
keyed first by account name, then by role name. An unconfigured session returns
an empty object.

```typescript
const profilesByAccount = await awsesh.profileNames.getAll("production")
const readOnlyProfile = profilesByAccount["Shared Services"]?.ReadOnly
```

---

## Sessions

Manage SSO session configurations.

### `sessions.list()`

Returns all configured SSO sessions.

```typescript
const sessions = await awsesh.sessions.list()
// Returns: SSOSession[]
```

### `sessions.get(name)`

Get a specific session by name.

```typescript
const session = await awsesh.sessions.get("my-org")
// Returns: SSOSession | undefined
```

### `sessions.save(session)`

Save or update a session.

```typescript
await awsesh.sessions.save({
  name: "my-org",
  startUrl: "https://my-org.awsapps.com/start",
  ssoRegion: "us-east-1",
  defaultRegion: "eu-west-1",
})
```

### `sessions.remove(name)`

Delete a session.

```typescript
await awsesh.sessions.remove("my-org")
```

### `sessions.exists(name)`

Check if a session exists.

```typescript
const exists = await awsesh.sessions.exists("my-org")
// Returns: boolean
```

### `sessions.count()`

Get the number of configured sessions.

```typescript
const count = await awsesh.sessions.count()
// Returns: number
```

### Session Type

```typescript
interface SSOSession {
  name: string
  startUrl: string      // e.g., "https://my-org.awsapps.com/start"
  ssoRegion: string     // e.g., "us-east-1"
  defaultRegion: string // e.g., "eu-west-1"
}
```

---

## SSO Operations

Core AWS SSO authentication and authorization.

### `sso.startLogin(session)`

Initiate device code flow authentication.

```typescript
const loginInfo = await awsesh.sso.startLogin(session)
// Returns: SSOLoginInfo
```

The returned `loginInfo` contains:

```typescript
interface SSOLoginInfo {
  verificationUri: string         // Base URL for verification
  verificationUriComplete: string // URL with code pre-filled (open this)
  userCode: string                // Code to enter manually
  deviceCode: string              // Internal device code
  interval: number                // Polling interval in seconds
  clientId: string
  clientSecret: string
  expiresAt: Date                 // When the login request expires
  startUrl: string
}
```

### `sso.pollForToken(session, loginInfo)`

Poll for authentication completion. Call this after the user has opened `verificationUriComplete` in their browser.

```typescript
const result = await awsesh.sso.pollForToken(session, loginInfo)
// Returns: { token: string, expiresAt: Date }
```

This will poll at the interval specified in `loginInfo` until:
- User completes authentication (returns token)
- Request expires (throws error)
- User denies access (throws error)

### `sso.listAccounts(session, token)`

List all AWS accounts accessible to the user.

```typescript
const accounts = await awsesh.sso.listAccounts(session, token)
// Returns: Array<{ accountId: string, accountName: string, emailAddress: string }>
```

### `sso.listRoles(session, token, accountId)`

List roles available for a specific account.

```typescript
const roles = await awsesh.sso.listRoles(session, token, "123456789012")
// Returns: Array<{ roleName: string, accountId: string }>
```

### `sso.getCredentials(session, token, accountId, roleName)`

Get temporary AWS credentials for a role.

```typescript
const creds = await awsesh.sso.getCredentials(
  session,
  token,
  "123456789012",
  "AdministratorAccess"
)
// Returns: RoleCredentials
```

```typescript
interface RoleCredentials {
  accessKeyId: string
  secretAccessKey: string
  sessionToken: string
  expiration: Date
}
```

### `sso.getDashboardUrl(session)`

Get the SSO dashboard URL for a session.

```typescript
const url = awsesh.sso.getDashboardUrl(session)
// Returns: string
```

### `sso.getAccountUrl(session, accountId, token, roleName)`

Get a federated console URL for direct access to an account.

```typescript
const url = await awsesh.sso.getAccountUrl(session, accountId, token, roleName)
// Returns: string
```

---

## Token Cache

Manage cached authentication tokens.

### `tokens.get(startUrl)`

Get a valid cached token for a start URL.

```typescript
const token = await awsesh.tokens.get("https://my-org.awsapps.com/start")
// Returns: TokenCache | undefined (undefined if expired or not found)
```

### `tokens.getWithExpired(startUrl)`

Get a cached token even if expired (useful for checking if re-auth is needed).

```typescript
const token = await awsesh.tokens.getWithExpired(startUrl)
// Returns: TokenCache | undefined
```

### `tokens.save(startUrl, token, expiresAt)`

Cache a token.

```typescript
await awsesh.tokens.save(
  "https://my-org.awsapps.com/start",
  tokenString,
  new Date("2024-12-31T23:59:59Z")
)
```

### `tokens.remove(startUrl)`

Remove a cached token.

```typescript
await awsesh.tokens.remove("https://my-org.awsapps.com/start")
```

### `tokens.isValid(cache)`

Check if a token cache entry is still valid.

```typescript
const valid = awsesh.tokens.isValid(tokenCache)
// Returns: boolean
```

### Token Type

```typescript
interface TokenCache {
  token: string
  expiresAt: Date
  startUrl: string
}
```

---

## Account Cache

Cache account lists for faster access.

### `accounts.get(sessionName)`

Get cached accounts for a session.

```typescript
const cache = await awsesh.accounts.get("my-org")
// Returns: AccountCache | undefined
```

### `accounts.save(sessionName, cache)`

Save account cache.

```typescript
await awsesh.accounts.save("my-org", {
  accounts: [...],
  lastUpdated: Date.now(),
})
```

### Account Types

```typescript
interface Account {
  accountId: string
  name: string
  roles: string[]
  rolesLoaded: boolean
  region?: string        // Optional custom region override
}

interface AccountCache {
  accounts: Account[]
  lastUpdated: number    // Unix timestamp
}
```

---

## Credentials

Write credentials to AWS credentials file.

### `credentials.write(profileName, creds, region?)`

Write credentials to `~/.aws/credentials`.

```typescript
await awsesh.credentials.write("my-profile", {
  accessKeyId: "AKIA...",
  secretAccessKey: "...",
  sessionToken: "...",
  expiration: new Date(),
}, "eu-west-1")
```

### `credentials.removeProfile(profileName)`

Remove a profile from credentials file.

```typescript
await awsesh.credentials.removeProfile("my-profile")
```

### `credentials.listProfiles()`

List all profiles in credentials file.

```typescript
const profiles = await awsesh.credentials.listProfiles()
// Returns: string[]
```

---

## Active Credentials

Track active credential sessions.

`clearSessionCredentials(sessionName, true)` and `clearAllCredentials(true)` remove
matching tracked profiles, including expired entries, in one AWS credentials
file read and at most one write. A write failure propagates before tracking is
cleared. The file update is not a cross-process transaction.

### `activeCredentials.list()`

List all active (non-expired) credentials.

```typescript
const active = await awsesh.activeCredentials.list()
// Returns: ActiveCredential[]
```

### `activeCredentials.save(credential)`

Save an active credential entry.

```typescript
await awsesh.activeCredentials.save({
  profileName: "my-profile",
  accountId: "123456789012",
  accountName: "Production",
  roleName: "AdminRole",
  sessionName: "my-org",
  expiration: "2024-12-31T23:59:59Z",
  isDefault: true,
})
```

### `activeCredentials.remove(accountId, roleName)`

Remove a specific active credential.

```typescript
await awsesh.activeCredentials.remove("123456789012", "AdminRole")
```

### `activeCredentials.cleanup()`

Remove all expired credentials from tracking.

```typescript
await awsesh.activeCredentials.cleanup()
```

### Active Credential Type

```typescript
interface ActiveCredential {
  profileName: string
  accountId: string
  accountName: string
  roleName: string
  sessionName: string
  expiration: string    // ISO date string
  isDefault: boolean
}
```

---

## Preferences

Store user preferences.

### `lastSelected.get()` / `lastSelected.save()`

Remember last selected session/account/role.

```typescript
const last = await awsesh.lastSelected.get()
// Returns: { session?: string, account?: string, role?: string }

await awsesh.lastSelected.save({ session: "my-org", account: "123456789012" })
```

### `lastSession.get()` / `lastSession.save()`

Remember last used SSO session.

```typescript
const sessionName = await awsesh.lastSession.get()
await awsesh.lastSession.save("my-org")
```

### `lastAccountPerSession.get()` / `lastAccountPerSession.save()`

Remember last selected account per session.

```typescript
const accountId = await awsesh.lastAccountPerSession.get("my-org")
await awsesh.lastAccountPerSession.save("my-org", "123456789012")
```

### `preferredRoles.get()` / `preferredRoles.save()`

Remember preferred role per account.

```typescript
const role = await awsesh.preferredRoles.get("my-org", "123456789012")
await awsesh.preferredRoles.save("my-org", "123456789012", "AdminRole")
```

### `profileNames.get()` / `profileNames.save()`

Remember custom profile names for account/role combinations.

```typescript
const profileName = await awsesh.profileNames.get("my-org", "Production", "AdminRole")
await awsesh.profileNames.save("my-org", "Production", "AdminRole", "prod-admin")
```

---

## Low-Level Exports

For advanced use cases, you can import individual classes:

```typescript
import { AWSClient, Credentials, Sessions, Storage } from "@awsesh/core"

// Direct AWS SSO client
const client = new AWSClient("us-east-1")
const loginInfo = await client.startSSOLogin("https://my-org.awsapps.com/start")

// Direct storage access
const storage = Storage.create({ dir: "/path/to/storage" })
await storage.write("key", { data: "value" })
const data = await storage.read("key")
```

---

## Types

All types are exported from the package:

```typescript
import type {
  AwseshOptions,
  SSOSession,
  SSOLoginInfo,
  TokenCache,
  TokenResult,
  Account,
  AccountCache,
  RoleCredentials,
  LastSelected,
  ActiveCredential,
  LastSetCredential,
} from "@awsesh/core"
```
