# Blood utilities spike (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) workspace remaking pure, non-cryptographic `awsesh` utilities using idioms from [`anomalyco/blood-benchmarks`](https://github.com/anomalyco/blood-benchmarks) (reused `std.json.Doc` tape arenas, zero-`unsafe`, `@inline(always)` / `@cold`, exact FNV-1a parity hashing) and [`anomalyco/thorn`](https://github.com/anomalyco/thorn) (typed `Fault`/`Problem` structs, `--json` CLI output, structured exit codes, library + FFI separation).

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows x86_64 support and unaudited crypto/TLS; production AWS SSO, credential storage, and release signing stay in Rust).

## Packages

### `sesh_verify` (277 KB standalone binary)
Drop-in native replacement for `packages/scripts/verify-linux-elf.py`, `packages/desktop/script/scoop.ts`, and the binary/archive checks in `packages/desktop/script/verify-windows.ts`:
- `abi <x64|arm64> <files...>`: Raw ELF64 header, `PT_INTERP`, `SHT_DYNAMIC` (`DT_NEEDED` allowlist), and `SHT_GNU_VERNEED` (`GLIBC <= 2.17`) — zero `readelf` subprocesses, zero Python.
- `cpu-notes <x64|arm64> <files...>`: Raw `SHT_NOTE` (`NT_GNU_PROPERTY_TYPE_0` / `GNU_PROPERTY_X86_ISA_1_NEEDED`) check for x86-64-v2/v3/v4 baseline leaks.
- `linux-helper <file>`: Validates bundled x86_64 Linux WSL helper ELF64 structure and executable `PT_LOAD` segment.
- `pe-version <exe> [expected]`: Validates PE32+ x86_64 GUI subsystem and extracts UTF-16LE `AWSESHReleaseVersion` using Blood's SIMD `std.bytes.find`.
- `zip-names <zip>`: Parses ZIP EOCD and central directory directly (no `fflate`) with path-traversal and exact-member checks.
- `scoop <version> <sha256>`: Byte-for-byte identical Scoop manifest JSON generator.
- Supports `--json` for structured CI reports and typed `Problem` errors (`exit 0/1/2`).

### `sesh_themes` (439 KB standalone binary)
Zero-dependency Blood remake of `crates/sesh-appearance`'s 52-token theme JSON resolver (no `serde_json` or `icu_collator`), using a reused `std.json.Doc` tape arena, flat 52-slot palettes with inline 24-byte strings, and direct `Bytes` JSON serialization:
- `check <themes-dir>`: Validates every `*.json` theme in `packages/themes/themes/` (all 35 bundled themes).
- `resolve <theme.json>`: Outputs resolved `{ "light": ..., "dark": ... }` JSON matching `sesh-appearance`.
- `bench <themes-dir> [iters]`: Reproducible in-process benchmark with 64-bit FNV-1a checksum over all resolved colors.
- Supports `--json`, `MemFs` effect tests, and property-based tests.

### `sesh_ffi` (`libsesh_blood.a` / `libsesh_blood.dylib` + `sesh_blood.h`)
Thin C-ABI facade exporting `sesh_blood_validate_theme`, `sesh_blood_verify_linux_helper`, and `sesh_blood_verify_pe_version` for direct Rust (`staticlib`) or Bun (`bun:ffi` `cdylib`) embedding.

## Commands

```sh
cd blood
blood load .
blood check
blood lint
blood test
blood build sesh_verify.main -o /tmp/sesh-verify
blood build sesh_themes.main -o /tmp/sesh-themes
blood build sesh_ffi --emit staticlib --emit-header /tmp/sesh_blood.h -o /tmp/libsesh_blood.a
blood build sesh_ffi --emit cdylib -o /tmp/libsesh_blood.dylib
```
