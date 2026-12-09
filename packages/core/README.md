# @awsesh/core

AWS SSO session management SDK for Node.js 20+ and Bun.
The package uses a Node-API addon to call the shared Rust SDK.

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

### `readNativeSnapshot()`

```typescript
import { readNativeSnapshot } from "@awsesh/core"

const snapshot = await readNativeSnapshot()
```

Reads the shared Rust core's startup snapshot as a JavaScript value. Each call
uses the process's current `XDG_CONFIG_HOME` and `XDG_DATA_HOME`, or the home
directory defaults. Sessions follow the consuming runtime's directory traversal
order. Use `createWorkflow(awsesh).snapshot()` for sessions selected by name or
directories provided through `createAwsesh()`.

The native addon is loaded on the first call. A package with a matching prebuild
runs on Node.js 20+ or Bun without the `awsesh` executable, Cargo, a compiler, or
an install script. Native operations require a prebuild for the current platform.

### `createWorkflow(awsesh)`

Presentation-independent operations for interactive clients, including the native
macOS app. Pass an `Awsesh` instance or a structurally compatible implementation.
Workflow operations call its methods, including replacements installed after
the workflow is created. Workflow results contain
display metadata, never AWS credentials or access tokens. All methods are asynchronous.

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
`collapseAccountGroup`, `assumeRole`, `renewCredential`, `assumeAccessSet`,
`consoleUrl`, `clearCredential`, `clearAllCredentials`, and `signOut`.

The five account layout operations are also available under `workflow.layout`.
They return the persisted `AccountLayout` without rebuilding a snapshot. The
top-level variants still return snapshots. At the SDK level, `accountLayout.updateAndGet`
returns the persisted layout, while `accountLayout.update` still returns `Promise<void>`.

Snapshots include sessions and their authentication status, cached accounts with
role/region/profile preferences and their pin and group, the session's collapsed
groups, active credential metadata, and the last selection and session.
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

`AWSClient` supports endpoint overrides through `AWS_ENDPOINT_URL_SSO`,
`AWS_ENDPOINT_URL_SSO_OIDC`, or `AWS_ENDPOINT_URL`, and shared config endpoints
in the selected `AWS_PROFILE`. Set `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true`
to disable endpoint overrides. The transport honors FIPS and dual-stack
endpoint selection, `AWS_MAX_ATTEMPTS`, proxy variables, and CA bundles.
`listAccountRoles` accepts an `AbortSignal`.
Service errors expose AWS names, response fields, and `$metadata`. Modeled
errors carry the same Smithy shape IDs as the AWS SDK, so current AWS SDK
`instanceof` checks work without an AWS SDK dependency. Prototype identity and
the AWS SDK's raw `$response` object are unavailable. The Rust HTTP client's
connection errors, retry timing, and adaptive retry behavior differ from the
AWS JavaScript SDK.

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

## Building SDK prebuilds

From `packages/core`, build each addon on a runner with the matching Rust target
and linker. Use a glibc baseline compatible with the supported Linux runtimes.
For musl targets, compile the shared library with
`RUSTFLAGS="-C target-feature=-crt-static"`.

```sh
bun run build:native aarch64-apple-darwin /absolute/path/to/prebuilds
```

The script lists accepted targets when run without arguments. Collect the
resulting `.node` files from the target builds in one directory outside `dist`,
then assemble and pack the SDK:

```sh
AWSESH_CORE_PREBUILDS=/absolute/path/to/prebuilds bun run build
cd dist
npm pack --ignore-scripts
```

The archive must contain the supplied prebuilds for its supported platforms.
