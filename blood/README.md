# Blood utilities spike (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) workspace remaking pure, non-cryptographic `awsesh` utilities using idioms from [`anomalyco/blood-benchmarks`](https://github.com/anomalyco/blood-benchmarks), [`anomalyco/thorn`](https://github.com/anomalyco/thorn), and the Blood language/performance skills:
- Zero `unsafe`, zero lint warnings (`blood lint`: 0 findings), `@budget(max_heap_allocs: 0)` tests enforcing zero steady-state heap allocations on hot paths.
- Streaming zero-copy `std.json.Pull` + reusable pure-`Copy` `ColorPool` / `HexColor` palettes in `sesh_themes`.
- Zero-copy OS `mmap` (`std.sys.Fs.mmap_ro_os` / `std.ReadMap`), `.rodata` UTF-16LE `b"..."` needles, and zero-alloc byte validators in `sesh_verify`.
- Zero-alloc C-ABI exports (`sesh_ffi`) with `--opt 3 --lto thin` builds and `blood bench` microbenchmarks.

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows x86_64 support and unaudited crypto/TLS; production AWS SSO, credential storage, and release signing stay in Rust).

## Packages

### `sesh_verify` (~261 KB `--opt 3 --lto thin`)
Drop-in native replacement for `packages/scripts/verify-linux-elf.py`, `packages/desktop/script/scoop.ts`, and the binary/archive checks in `packages/desktop/script/verify-windows.ts`:
- `abi <x64|arm64> <files...>`: Zero-copy `mmap` ELF64 header, `PT_INTERP`, `SHT_DYNAMIC` (`DT_NEEDED` allowlist), and zero-alloc `SHT_GNU_VERNEED` (`GLIBC <= 2.17`) — zero `readelf` subprocesses, zero Python.
- `cpu-notes <x64|arm64> <files...>`: Raw `SHT_NOTE` (`NT_GNU_PROPERTY_TYPE_0` / `GNU_PROPERTY_X86_ISA_1_NEEDED`) check for x86-64-v2/v3/v4 baseline leaks (0 heap allocs).
- `linux-helper <file>`: Validates bundled x86_64 Linux WSL helper ELF64 structure and executable `PT_LOAD` segment (0 heap allocs).
- `pe-version <exe> [expected]`: Zero-copy `mmap` PE32+ x86_64 GUI validation + SIMD `std.bytes.find` against a baked `.rodata` UTF-16LE `AWSESHReleaseVersion` needle (880 B total CLI heap allocation on a 31 MB `.exe`).
- `zip-names <zip>`: Direct ZIP EOCD/CD parser with zero-alloc byte-level path-traversal validation and exact-member checks.
- `scoop <version> <sha256>`: Zero-alloc semver/SHA-256 validation + byte-for-byte identical Scoop manifest JSON generator.
- Supports `--json` for structured CI reports and typed `Problem` errors (`exit 0/1/2`).

### `sesh_themes` (~503 KB `--opt 3 --lto thin`)
Zero-dependency Blood remake of `crates/sesh-appearance`'s 52-token theme JSON resolver:
- Streaming zero-copy `std.json.Pull` into a reusable `ThemeScratch` (`ColorPool` with O(def_count) sparse reset, length-dispatched O(1) token slot matching, fused copy+FNV-1a hashing, `@overflow(wrap)` branchless hex validation, and compact 10-byte `HexColor` palettes).
- Exact bit-for-bit FNV-1a parity (`9a1755cfdf792bf5`) with Rust `crates/sesh-appearance` across all 35 bundled themes × 200 iterations (728,000 token resolutions, 0 steady-state heap allocations).
- `check <themes-dir>`, `resolve <theme.json>`, `bench <themes-dir> [iters]`, `--json`, `MemFs` effect tests, `@budget(max_heap_allocs: 0)` tests, property-based tests, and `blood bench`.

### `sesh_ffi` (`libsesh_blood.a` / `libsesh_blood.dylib` + `sesh_blood.h`)
Thin C-ABI facade exporting `sesh_blood_validate_theme` (streaming zero-copy `Pull`), `sesh_blood_verify_linux_helper` (0 heap allocs), and `sesh_blood_verify_pe_version` (writes directly into caller buffer, 0 heap allocs) for Rust (`staticlib`) or Bun (`bun:ffi` `cdylib`) embedding.

## Commands

```sh
cd blood
blood check
blood lint
blood test
blood bench
blood build --release --opt 3 --lto thin sesh_verify.main -o /tmp/sesh-verify
blood build --release --opt 3 --lto thin sesh_themes.main -o /tmp/sesh-themes
blood build --release --opt 3 --lto thin --emit staticlib --emit-header /tmp/sesh_blood.h sesh_ffi -o /tmp/libsesh_blood.a
blood build --release --opt 3 --lto thin --emit cdylib sesh_ffi -o /tmp/libsesh_blood.dylib
```
