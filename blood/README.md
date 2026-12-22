# Blood utilities spike (`awsesh`)

Experimental [Blood](https://blood-lang.org/) (`v0.0.19`) implementations of two pure, non-cryptographic `awsesh` utilities that benefit from native compilation, zero-subprocess binary parsing, typed effects (`MemFs`), and built-in property testing.

> **Status:** Experimental spike (`Blood` is pre-alpha with experimental Windows x86_64 support and unaudited crypto/TLS; production AWS SSO, credential storage, and release signing stay in Rust).

## Packages

### `sesh_verify`
Native drop-in replacement for `packages/scripts/verify-linux-elf.py` and the binary/archive checks in `packages/desktop/script/verify-windows.ts`:
- **`abi <x64|arm64> <files...>`**: Parses raw ELF64 headers, `PT_INTERP`, `SHT_DYNAMIC` (`DT_NEEDED` allowlist), and `SHT_GNU_VERNEED` (`GLIBC <= 2.17`) directly in memory with zero `readelf` subprocesses and no Python runtime.
- **`cpu-notes <x64|arm64> <files...>`**: Parses `SHT_NOTE` (`NT_GNU_PROPERTY_TYPE_0`, `GNU_PROPERTY_X86_ISA_1_NEEDED`) to verify no x86-64-v2/v3/v4 baseline bump.
- **`linux-helper <file>`**: Validates bundled x86_64 Linux WSL helper ELF64 structure and executable `PT_LOAD` segment.
- **`pe-version <exe> [expected]`**: Validates PE32+ x86_64 GUI subsystem and extracts UTF-16LE `AWSESHReleaseVersion` using Blood's SIMD `std.bytes.find`.
- **`zip-names <zip>`**: Parses ZIP EOCD and central directory directly (no `fflate`) with path-traversal and exact-member checks.

### `sesh_themes`
Native Blood remake of `crates/sesh-appearance`'s theme catalog validator and color token resolver (zero external dependencies — no `serde_json` or `icu_collator`):
- **`check <themes-dir>`**: Validates every `*.json` theme in `packages/themes/themes/` (all 50 color tokens × light/dark modes, 3/4/6/8-digit hex normalization, ANSI 0..255 conversion, `defs` reference graphs with cycle detection and 128-hop cap, and `subtleOpacity`).
- **`resolve <theme.json>`**: Outputs the resolved `{ "light": ..., "dark": ... }` JSON matching `sesh-appearance`.

## Commands

```sh
cd blood
blood load .
blood check
blood lint
blood test
blood build sesh_verify.main -o /tmp/sesh-verify
blood build sesh_themes.main -o /tmp/sesh-themes
```
