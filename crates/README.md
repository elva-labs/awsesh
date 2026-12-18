# Rust components

| Component | Responsibility |
|---|---|
| `sesh-sdk` | Rust SDK entry point for workflow, SSO, snapshots, credentials, storage, and profiles; usable without Node or a frontend |
| `sesh-cli`, `sesh-command-service` | OpenTUI, terminal commands, shell exports, and CLI-specific AWS directory selection |
| `sesh-workflow` | Session, account, credential, and access-set operations used by both native clients |
| `sesh-core` | Read-only snapshots of application state. Desktop snapshots contain display metadata, not access keys or SSO tokens. |
| `sesh-storage`, `sesh-credentials` | Persisted application records, credential tracking, and updates to the explicitly selected AWS directory |
| `sesh-sso` | Regional SSO portal and OIDC requests |
| `sesh-profiles`, `sesh-profile-access` | Profile definitions, optimistic access-set edits, scoped command environments, and `credential_process` |
| `sesh-projects` | Declarative `awsesh.toml` target discovery, validation, serialization, and worktree-aware trust storage shared across CLI, TUI, and Desktop |
| `sesh-dispatch` | Desktop workflow request dispatch; also builds the Linux executable used for a WSL workspace |
| `sesh-workspace`, `sesh-appearance` | Desktop workspace selection and WSL transport; local appearance preferences and theme resolution |
| `sesh-node` | Node-API binding used by the TypeScript SDK on Node and Bun |

Rust callers can depend on `sesh-sdk` by path and construct
`sesh_sdk::Workflow` with explicit `SnapshotPaths` and an AWS directory.
The `storage`, `sso`, `credentials`, and `profiles` modules also expose the
lower-level APIs independently.

The desktop binary is built from `packages/desktop`. On macOS and for the
Windows-local workspace, Rune calls the workflow in-process. Only a selected
WSL workspace uses a child process. A failed operation is not replayed against
another workspace.

The CLI, WSL executable, desktop binary, and Node addon each have a distributable
lockfile. Build those manifests with `cargo build --locked` or the documented
package scripts. Do not copy standalone library lockfiles into another client.

## Checking persistence changes

Use temporary application directories and a temporary AWS directory. Set `HOME`,
`USERPROFILE`, `XDG_CONFIG_HOME`, and `XDG_DATA_HOME` for subprocesses. For SSO
checks use synthetic tokens and explicit loopback service endpoints. Never use a
developer's real AWS files as fixtures.

The storage and credential writers use advisory locks and atomic file replacement.
They coordinate with other Rust writers that acquire the same locks, not with
arbitrary editors or older clients. Multi-file rollback after an I/O failure is
not a guarantee of crash atomicity.
