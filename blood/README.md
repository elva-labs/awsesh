# 100% Pure-Blood Rewrite (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) workspace rewriting **100% of `awsesh` — core AND both frontends (Desktop Metal GUI + CLI/TUI)** — in pure Blood with **zero Rust, zero Rune, and zero FFI overhead** on the pure-Blood frontend path.

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows/Linux `ui` support and unaudited crypto/TLS; ship `chore/rune-upgrade` for production). The Rune+Blood FFI bridge (`sesh_ffi` + `crates/sesh-blood`) remains intact alongside the pure-Blood frontends so both paths can be built, tested, and benchmarked side-by-side.

## Workspace Packages (9)

### Frontends (100% Pure Blood, Zero Rust / Zero Rune)

#### `sesh_desktop` (`3.63 MB` `--release --opt 3 --lto full`, Apple Metal + CoreText + Liquid Glass)
Native desktop GUI built directly on Blood's first-party `ui` + `ui.desktop` packages, wired in-process to `sesh_storage.load_direct_startup` (zero JSON serialization, zero FFI, zero binary packing):
- **3-pane native macOS layout**: collapsible sidebar (`224 px`) with sessions, auth-status badges, nav counts, and active default-profile indicator; toolbar with NEON SIMD `AccountSearchIndex` filtering, Refresh / Sign-in / Edit / `⌘K` actions; Fenwick-virtualized `ui.VList` account list (`O(visible rows)` on 1,000+ accounts); and `330 px` Inspector pane (pin, copy ID, role picker, region/profile inputs, Set Credentials `⌘⏎`, Open AWS Console `⌘O`, Open SSO Portal).
- **All screens & modals**: Accounts, Active Credentials, Access Sets, Settings (System/Light/Dark, 35+ bundled/custom themes, native macOS Liquid Glass / frost `Window.set_glass` translucency, reveal themes folder via `ui.desktop.DesktopSys.reveal_file`, live GitHub Auto-Updater check), plus New/Edit/Delete Session, SSO Device Code Sign-In, New Access Set, and Command Palette (`⌘K`).
- **Headless verification & tracing**: `--preview`, `--large`, `AWSESH_LAUNCH_TRACE` / `AWSESH_LAUNCH_TRACE_EXIT=1` / `RUNE_READY_DIR` support, and `ui.FakeShell` 1,000-account UI tests (`desktop_tests.blood`).

#### `sesh_cli` (`1.66 MB` `--release --opt 3 --lto full`, Pure-Blood CLI + Retained-Frame TUI)
Drop-in pure-Blood CLI + interactive keyboard TUI picker built on Blood's first-party `tui` + `terminal` + `ui.tokens` (zero C sources in `tui`, zero `tokio` / `clap` / `ratatui`):
- Interactive `tui [session]` picker (`j`/`k`/arrows, `Tab` session switch, `r` role cycle, `/` live NEON search, `Enter` select, `q`/`Esc` quit) tested with `tui.TestApp`.
- Full scriptable commands: `sessions [--json]`, `accounts [session] [--json]`, `credentials [--json]`, `access-set list [--json]`, `snapshot`, `config`, `data`, `--version`, `--help`.
- Cold CLI latency on Apple M1 Pro: **`4.89 ms`** (`--version`, `2.14 MB` RSS) and **`5.95 ms`** (`snapshot` on 1,000 accounts, `3.36 MB` RSS).

### Core & Infrastructure Packages (7)

#### `sesh_storage`
Full persistent state engine replacing `sesh-storage`, `sesh-profiles`, `sesh-credentials` state/store, `sesh-core` snapshot, and `sesh-appearance` catalog, plus:
- Direct zero-copy startup loader (`load_direct_startup` / `DirectStartup`) for pure-Blood frontends.
- Single-call binary desktop preload (`preload_binary_v1`) and streaming `std.json.Pull` account caches.

#### `sesh_core` (`sesh-core` standalone CLI ~2.4 MB)
Full SDK backend & live HTTPS/TLS 1.3 runtime (`http` + `tls` + `std.sys.TlsRoots`) for live AWS SSO OIDC/Portal calls, live GitHub Auto-Updater checks + verified atomic downloads, and the complete 28-operation JSON dispatcher.

#### `sesh_themes` (~503 KiB)
52-token theme JSON resolver + all 35 bundled themes using streaming `std.json.Pull` and reusable `ColorPool` / `HexColor` palettes (**6.55× faster** than Rust `serde_json::Value`).

#### `sesh_sso` (~601 KiB)
Zero-regex SIMD `[` jump `~/.aws/credentials` INI scanner (**2.81× faster** than Rust `regex` + `IndexMap`), pure-byte RFC3339 parser/formatter, and HTTP/1.1 keep-alive AWS SSO OIDC+Portal client (**1.82× faster** than `reqwest` + `tokio`).

#### `sesh_updater` (~489 KiB)
36-byte arbitrary-precision `VersionSpan` comparator, streaming `Pull` checker (**3.83× faster** than `serde_json::Value`), hardware `Sha256` over zero-copy `mmap_ro_os` (**5.82× faster** than Rust `sha2`), and streaming download+hash (**4.00× faster** than `reqwest` + `tokio::fs`).

#### `sesh_verify` (~261 KiB)
Zero-copy `mmap` ELF/PE/Scoop release verifier replacing Python/TS release scripts.

#### `sesh_ffi` (`libsesh_blood.a` + `sesh_blood.h`) & `crates/sesh-blood`
28-symbol C-ABI static library with `std.hot.box_new_shared<AccountSearchIndex>` NEON `u8x16` search (**1.54× faster** than Rust `Vec<String>::contains` on 1,000 accounts) powering the Rune+Blood hybrid desktop binary.

## Benchmarks (Apple M1 Pro, macOS arm64)

| Build | Binary Size | Peak RSS (1k accts) | `preload` (1k accts) | `startup.ready` | Frame 0 Presented | Spawn → Frame 0 → Exit |
|---|---:|---:|---:|---:|---:|---:|
| `v1.7.0-beta.4` (Old Rune + Rust) | `35.62 MB` | — | — | — | `157.29 ms` | — |
| `chore/rune-upgrade` (Pure Rust) | `32.11 MB` | `107.05 MB` | — | — | `151.42–166.09 ms` | `204.64 ms` |
| `spike/blood-rewrite` (Rune + Blood Hybrid) | `26.38 MB` | `105.06 MB` | `2.00 ms` | `67.78 ms` | `127.25 ms` | `199.64 ms` |
| **`spike/blood-ui` (100% Pure Blood Metal)** | **`3.63 MB`** | **`89.92 MB`** | **`1.57 ms`** | **`6.57 ms`** | `155.17 ms` | **`174.43 ms`** |

## Commands

```sh
cd blood
blood check
blood test sesh_verify sesh_themes sesh_sso sesh_updater sesh_storage sesh_core sesh_ffi sesh_desktop sesh_cli

# Build 100% Pure-Blood Desktop (Apple Metal, ~3.63 MB)
blood build sesh_desktop --release --opt 3 --lto full -o target/sesh-desktop
./target/sesh-desktop --preview

# Build 100% Pure-Blood CLI + TUI (~1.66 MB)
blood build sesh_cli --release --opt 3 --lto full -o target/sesh-cli
./target/sesh-cli --help
./target/sesh-cli tui
```
