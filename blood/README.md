# Blood utilities & experimental core spike (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) workspace remaking `awsesh` utilities, AWS SSO credentials/protocol logic, and the desktop auto-updater — plus a 14-symbol C-ABI static library (`libsesh_blood.a`) wired directly into `awsesh-desktop` via `crates/sesh-blood`:
- Zero `unsafe` in Blood, zero lint warnings (`blood lint`: 0 findings across all 5 packages), `@budget(max_heap_allocs: 0)` tests enforcing zero steady-state heap allocations on hot paths.
- Streaming zero-copy `std.json.Pull` + reusable `ColorPool` / `HexColor` palettes in `sesh_themes`.
- Zero-copy OS `mmap` (`std.sys.Fs.mmap_ro_os` / `std.ReadMap`), `.rodata` UTF-16LE needles, and zero-alloc byte validators in `sesh_verify`.
- Zero-regex SIMD `[` INI scanner, pure-byte RFC3339 parser, regional/FIPS/dualstack endpoint resolver, and persistent HTTP/1.1 keep-alive AWS SSO OIDC+Portal client in `sesh_sso`.
- Arbitrary-precision `VersionSpan`, streaming zero-DOM GitHub release checker, `SHA256SUMS` scanner, hardware-accelerated `std.crypto.Sha256` verification, and O(1)-RAM streaming HTTP downloader in `sesh_updater`.
- Static library (`libsesh_blood.a`) linked into `awsesh-desktop` via `crates/sesh-blood` (`sesh-appearance`, `sesh-credentials`, `sesh-sso`, and `updater_release`).

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows x86_64 support and unaudited crypto/TLS; do not ship Blood auth/crypto paths to production).

## Packages

### `sesh_verify` (~261 KB `--opt 3 --lto thin`)
Drop-in native replacement for `packages/scripts/verify-linux-elf.py`, `packages/desktop/script/scoop.ts`, and the binary/archive checks in `packages/desktop/script/verify-windows.ts`.

### `sesh_themes` (~503 KB `--opt 3 --lto thin`)
Zero-dependency Blood remake of `crates/sesh-appearance`'s 52-token theme JSON resolver (**6.55× faster** than Rust `serde_json::Value`, exact FNV-1a parity `9a1755cfdf792bf5`, 0 steady-state allocs).

### `sesh_sso` (~601 KB `--opt 3 --lto thin`)
Experimental remake of `crates/sesh-credentials` + `crates/sesh-sso`:
- Zero-regex SIMD `[` jump INI scanner (`1.52 µs/iter` on 50-profile `~/.aws/credentials`, **2.81× faster** than Rust `regex` + `IndexMap`, 0 steady-state allocs).
- Pure-byte Howard Hinnant RFC3339 parser, regional/FIPS/dualstack endpoint resolver, and pure-Blood `std.sys.Net` HTTP/1.1 keep-alive OIDC+Portal client (**1.82× faster** than Rust `reqwest` + `tokio` + `serde_json` on 600 loopback requests).

### `sesh_updater` (~489 KB `--opt 3 --lto thin`)
Experimental remake of `packages/desktop/src/updater_release.rs`:
- 36-byte arbitrary-precision `VersionSpan` parser/comparator (`18446744073709551616.0.0 < 18446744073709551617.0.0`), zero-DOM streaming `Pull` checker for `release.json` and 30-release GitHub API arrays (**3.83× faster** than Rust `serde_json::Value`, 0 steady-state allocs).
- Hardware-accelerated `std.crypto.Sha256` over zero-copy `mmap_ro_os` (**5.82× faster** than Rust `sha2` default on 31 MB archive) and 64 KiB streaming HTTP download + hash + atomic rename (**4.00× faster** than Rust `reqwest` + `tokio::fs` + `sha2`).

### `sesh_ffi` (`libsesh_blood.a` + `sesh_blood.h`) & `crates/sesh-blood`
14-symbol C-ABI facade statically linked into `awsesh-desktop` (+387 KiB stripped binary delta, zero extra dynamic libraries, 54/54 desktop Rust tests passing).

## Commands

```sh
cd blood
blood check
blood lint
blood test
blood bench
blood build sesh_ffi --release --opt 3 --lto thin --emit staticlib --emit-header target/sesh_blood.h -o target/libsesh_blood.a
```
