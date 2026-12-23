# Full Blood Core Rewrite (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) workspace replacing **100% of `awsesh`'s non-frontend core** — storage, profiles, preferences, access sets, credentials, AWS SSO (OIDC + Portal over live HTTPS/TLS 1.3), GitHub auto-updater, 35 bundled themes + custom theme engine, SDK workflow & 28-operation JSON dispatcher, zero-JSON binary desktop preload, NEON SIMD resident search index (`std.hot.box_new_shared`), and release verification utilities — statically linked into `awsesh-desktop` via a 28-symbol C-ABI library (`libsesh_blood.a`, `--lto full`) and `crates/sesh-blood`.

All Rust backend crates (`sesh-appearance`, `sesh-core`, `sesh-dispatch`, `sesh-workspace`, `reqwest`, `rustls`, `ring`, `hyper`, `tower`, `tokio`, `chrono`, `sha2`, `regex`, `icu_collator`) have been stripped from `packages/desktop/Cargo.toml`. Only the Rune GUI frontend, macOS/Windows native window chrome, `serde`/`serde_json`, `anyhow`, `tempfile`, and `sesh-blood` remain in the desktop binary (`127` total Cargo crates, down from `498` in `v1.7.0-beta.4` and `267` on pure-Rust `chore/rune-upgrade`; `26.38 MB` stripped fat-LTO binary, down from `35.62 MB` / `32.11 MB`).

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows x86_64 support and unaudited crypto/TLS; ship `chore/rune-upgrade` for production).

## Workspace Packages (7)

### `sesh_verify` (~261 KiB `--opt 3 --lto thin`)
Drop-in native replacement for `packages/scripts/verify-linux-elf.py`, `packages/desktop/script/scoop.ts`, and binary/archive checks in `packages/desktop/script/verify-windows.ts` using zero-copy OS `mmap` (`std.sys.Fs.mmap_ro_os`), `.rodata` UTF-16LE needles, and zero-alloc byte validators.

### `sesh_themes` (~503 KiB `--opt 3 --lto thin`)
Zero-dependency Blood remake of `crates/sesh-appearance`'s 52-token theme JSON resolver plus all 35 bundled theme definitions (`bundled.blood`), streaming zero-copy `std.json.Pull`, reusable `ColorPool` / `HexColor` palettes (**6.55× faster** than Rust `serde_json::Value`, exact FNV-1a parity `9a1755cfdf792bf5`, 0 steady-state allocs).

### `sesh_sso` (~601 KiB `--opt 3 --lto thin`)
Remake of `crates/sesh-credentials` + `crates/sesh-sso`:
- Zero-regex SIMD `[` jump INI scanner (`1.52 µs/iter` on 50-profile `~/.aws/credentials`, **2.81× faster** than Rust `regex` + `IndexMap`, 0 steady-state allocs).
- Pure-byte Howard Hinnant RFC3339 parser/formatter, regional/FIPS/dualstack endpoint resolver, and pure-Blood HTTP/1.1 keep-alive OIDC+Portal client (**1.82× faster** than Rust `reqwest` + `tokio` + `serde_json` on 600 loopback requests).

### `sesh_updater` (~489 KiB `--opt 3 --lto thin`)
Remake of `packages/desktop/src/updater_release.rs`:
- 36-byte arbitrary-precision `VersionSpan` parser/comparator (`18446744073709551616.0.0 < 18446744073709551617.0.0`), zero-DOM streaming `Pull` checker for `release.json` and 30-release GitHub API arrays (**3.83× faster** than Rust `serde_json::Value`, 0 steady-state allocs).
- Hardware-accelerated `std.crypto.Sha256` over zero-copy `mmap_ro_os` (**5.82× faster** than Rust `sha2` on 31 MB archive) and 64 KiB streaming HTTP download + hash + atomic rename (**4.00× faster** than Rust `reqwest` + `tokio::fs` + `sha2`).

### `sesh_storage`
Full persistent state engine replacing `sesh-storage`, `sesh-profiles`, `sesh-credentials` state/store, `sesh-core` snapshot, and `sesh-appearance` catalog:
- Sessions CRUD + full Unicode rename migration (account caches, all 6 preference files, credential tracking).
- Tokens + `role_scope`, streaming `std.json.Pull` account caches (`parse_account_cache_pull`), all 6 preferences + `AccountLayout` (all 6 operations), access sets (`profile-groups/group-*.json`), credential state (`active.json` + legacy compatibility + `~/.aws/credentials` INI).
- Single-load `desktopStartup` / `snapshot` JSON builder and full `configure_appearance_json` / custom theme directory manager.

### `sesh_core` (`sesh-core` standalone CLI ~2.4 MB `--opt 3 --lto thin`)
Full SDK backend & live HTTPS runtime replacing `sesh-workflow`, `sesh-dispatch`, and `sesh-workspace`:
- Uses Blood's first-party `http` + `tls` (TLS 1.3 via `std.sys.TlsRoots`) for live AWS SSO OIDC/Portal calls and live GitHub Auto-Updater checks + verified atomic downloads.
- Implements the complete 28-operation JSON SDK dispatcher (`dispatch_operation`) callable either from the standalone `sesh-core` binary or via FFI.

### `sesh_ffi` (`libsesh_blood.a` + `sesh_blood.h`) & `crates/sesh-blood`
28-symbol C-ABI static library (`--opt 3 --lto full`) featuring single-call zero-JSON binary desktop preload (`sesh_blood_preload_binary`) and a `psychoscript`-style resident flat-arena NEON `u8x16` search index (`std.hot.box_new_shared<AccountSearchIndex>`, **1.54× faster** than Rust `Vec<String>::contains` on 1,000 accounts, 0 steady-state allocs). Linked directly into `awsesh-desktop` with zero extra dynamic libraries (`otool -L` matches stock macOS frameworks) and 54/54 desktop Rust tests passing.

## Commands

```sh
cd blood
blood check
blood test sesh_verify sesh_themes sesh_sso sesh_updater sesh_storage sesh_core sesh_ffi
blood build sesh_ffi --release --opt 3 --lto thin --emit staticlib --emit-header target/sesh_blood.h -o target/libsesh_blood.a
blood build sesh_core --release --opt 3 --lto thin -o target/sesh-core
```
