//! Safe Rust FFI wrappers around the full Blood core static library (`libsesh_blood.a`).

use std::cmp::Ordering;
use std::path::Path;

unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();

    fn sesh_blood_validate_theme(json_ptr: *const u8, json_len: usize) -> i32;
    fn sesh_blood_resolve_theme_json(
        json_ptr: *const u8,
        json_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_verify_linux_helper(elf_ptr: *const u8, elf_len: usize) -> i32;
    fn sesh_blood_verify_pe_version(
        pe_ptr: *const u8,
        pe_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_ini_validate_profile(
        name_ptr: *const u8,
        name_len: usize,
        akid_ptr: *const u8,
        akid_len: usize,
        secret_ptr: *const u8,
        secret_len: usize,
        token_ptr: *const u8,
        token_len: usize,
        aws_region_ptr: *const u8,
        aws_region_len: usize,
    ) -> i32;
    fn sesh_blood_ini_check_collision(
        creds_ptr: *const u8,
        creds_len: usize,
        config_ptr: *const u8,
        config_len: usize,
        target_ptr: *const u8,
        target_len: usize,
        tracked: i32,
    ) -> i32;
    fn sesh_blood_ini_replace_profile(
        original_ptr: *const u8,
        original_len: usize,
        name_ptr: *const u8,
        name_len: usize,
        akid_ptr: *const u8,
        akid_len: usize,
        secret_ptr: *const u8,
        secret_len: usize,
        token_ptr: *const u8,
        token_len: usize,
        aws_region_ptr: *const u8,
        aws_region_len: usize,
        remove_only: i32,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_sso_resolve_endpoint(
        raw_region_ptr: *const u8,
        raw_region_len: usize,
        is_portal: i32,
        fips: i32,
        dual_stack: i32,
        custom_endpoint_ptr: *const u8,
        custom_endpoint_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_updater_validate_version(ver_ptr: *const u8, ver_len: usize) -> i32;
    fn sesh_blood_updater_compare_versions(
        a_ptr: *const u8,
        a_len: usize,
        b_ptr: *const u8,
        b_len: usize,
    ) -> i32;
    fn sesh_blood_updater_check_stable(
        json_ptr: *const u8,
        json_len: usize,
        current_ptr: *const u8,
        current_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_updater_check_beta(
        json_ptr: *const u8,
        json_len: usize,
        current_ptr: *const u8,
        current_len: usize,
        asset_ptr: *const u8,
        asset_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_updater_find_sha256sum(
        sums_ptr: *const u8,
        sums_len: usize,
        asset_ptr: *const u8,
        asset_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_updater_verify_sha256(
        data_ptr: *const u8,
        data_len: usize,
        expected_hex_ptr: *const u8,
        expected_hex_len: usize,
    ) -> i32;
    fn sesh_blood_updater_scoop_managed(exe_ptr: *const u8, exe_len: usize) -> i32;
    fn sesh_blood_updater_check_live(
        ver_ptr: *const u8,
        ver_len: usize,
        os_ptr: *const u8,
        os_len: usize,
        arch_ptr: *const u8,
        arch_len: usize,
        exe_ptr: *const u8,
        exe_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_updater_download_live(
        ver_ptr: *const u8,
        ver_len: usize,
        asset_ptr: *const u8,
        asset_len: usize,
        dest_dir_ptr: *const u8,
        dest_dir_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_dispatch(
        cfg_ptr: *const u8,
        cfg_len: usize,
        data_ptr: *const u8,
        data_len: usize,
        aws_ptr: *const u8,
        aws_len: usize,
        op_ptr: *const u8,
        op_len: usize,
        args_ptr: *const u8,
        args_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_theme_catalog_names(
        cfg_ptr: *const u8,
        cfg_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_theme_catalog_palettes(
        cfg_ptr: *const u8,
        cfg_len: usize,
        name_ptr: *const u8,
        name_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_rfc3339_parse_ms(raw_ptr: *const u8, raw_len: usize) -> i64;
    fn sesh_blood_format_rfc3339_ms(epoch_ms: i64, out_ptr: *mut u8, out_len: usize) -> i32;
    fn sesh_blood_format_local_datetime(
        epoch_secs: i64,
        hm_only: i32,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_sha256_hex(
        data_ptr: *const u8,
        data_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_preload_binary(
        cfg_ptr: *const u8,
        cfg_len: usize,
        data_ptr: *const u8,
        data_len: usize,
        aws_ptr: *const u8,
        aws_len: usize,
        include_snapshot: i32,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
    fn sesh_blood_index_open(packed_ptr: *const u8, packed_len: usize) -> u64;
    fn sesh_blood_index_free(handle: u64);
    fn sesh_blood_index_search(
        handle: u64,
        query_ptr: *const u8,
        query_len: usize,
        out_ptr: *mut u8,
        out_len: usize,
    ) -> i32;
}

struct ThreadGuard;

impl ThreadGuard {
    fn new() -> Self {
        unsafe {
            let _ = blood_thread_enter();
        }
        Self
    }
}

impl Drop for ThreadGuard {
    fn drop(&mut self) {
        unsafe {
            blood_thread_leave();
        }
    }
}

thread_local! {
    static BLOOD_THREAD: ThreadGuard = ThreadGuard::new();
}

#[inline(always)]
fn ensure_thread() {
    BLOOD_THREAD.with(|_| {});
}

#[inline(always)]
fn slice_ptr(s: &[u8]) -> (*const u8, usize) {
    (s.as_ptr(), s.len())
}

pub fn validate_theme(json: &[u8]) -> bool {
    ensure_thread();
    let (p, n) = slice_ptr(json);
    unsafe { sesh_blood_validate_theme(p, n) == 0 }
}

pub fn resolve_theme_json(json: &[u8]) -> Option<String> {
    ensure_thread();
    let (jp, jn) = slice_ptr(json);
    let mut stack = [0u8; 4096];
    let rc = unsafe { sesh_blood_resolve_theme_json(jp, jn, stack.as_mut_ptr(), stack.len()) };
    if rc >= 0 {
        return String::from_utf8(stack[..rc as usize].to_vec()).ok();
    }
    if rc == -2 {
        let mut heap = vec![0u8; 32768];
        let rc2 = unsafe { sesh_blood_resolve_theme_json(jp, jn, heap.as_mut_ptr(), heap.len()) };
        if rc2 >= 0 {
            heap.truncate(rc2 as usize);
            return String::from_utf8(heap).ok();
        }
    }
    None
}

pub fn verify_linux_helper(elf: &[u8]) -> bool {
    ensure_thread();
    let (p, n) = slice_ptr(elf);
    unsafe { sesh_blood_verify_linux_helper(p, n) == 0 }
}

pub fn verify_pe_version(pe: &[u8]) -> Option<String> {
    ensure_thread();
    let (p, n) = slice_ptr(pe);
    let mut out = [0u8; 128];
    let rc = unsafe { sesh_blood_verify_pe_version(p, n, out.as_mut_ptr(), out.len()) };
    if rc >= 0 {
        String::from_utf8(out[..rc as usize].to_vec()).ok()
    } else {
        None
    }
}

pub fn ini_validate_profile(
    name: &[u8],
    akid: &[u8],
    secret: &[u8],
    token: &[u8],
    region: &[u8],
) -> bool {
    ensure_thread();
    unsafe {
        sesh_blood_ini_validate_profile(
            name.as_ptr(),
            name.len(),
            akid.as_ptr(),
            akid.len(),
            secret.as_ptr(),
            secret.len(),
            token.as_ptr(),
            token.len(),
            region.as_ptr(),
            region.len(),
        ) == 0
    }
}

pub fn ini_check_collision(creds: &[u8], config: &[u8], target: &[u8], tracked: bool) -> bool {
    ensure_thread();
    unsafe {
        sesh_blood_ini_check_collision(
            creds.as_ptr(),
            creds.len(),
            config.as_ptr(),
            config.len(),
            target.as_ptr(),
            target.len(),
            i32::from(tracked),
        ) == 0
    }
}

pub fn ini_replace_profile(
    original: &[u8],
    name: &[u8],
    akid: &[u8],
    secret: &[u8],
    token: &[u8],
    region: &[u8],
    remove_only: bool,
) -> Vec<u8> {
    ensure_thread();
    let mut cap =
        original.len() + name.len() + akid.len() + secret.len() + token.len() + region.len() + 256;
    loop {
        let mut out = vec![0u8; cap];
        let rc = unsafe {
            sesh_blood_ini_replace_profile(
                original.as_ptr(),
                original.len(),
                name.as_ptr(),
                name.len(),
                akid.as_ptr(),
                akid.len(),
                secret.as_ptr(),
                secret.len(),
                token.as_ptr(),
                token.len(),
                region.as_ptr(),
                region.len(),
                i32::from(remove_only),
                out.as_mut_ptr(),
                out.len(),
            )
        };
        if rc >= 0 {
            out.truncate(rc as usize);
            return out;
        }
        assert_eq!(rc, -2, "unexpected Blood INI replace failure");
        cap *= 2;
    }
}

pub fn sso_resolve_endpoint(
    raw_region: &[u8],
    is_portal: bool,
    fips: bool,
    dual_stack: bool,
    custom_endpoint: &[u8],
) -> Option<String> {
    ensure_thread();
    let mut out = [0u8; 512];
    let rc = unsafe {
        sesh_blood_sso_resolve_endpoint(
            raw_region.as_ptr(),
            raw_region.len(),
            i32::from(is_portal),
            i32::from(fips),
            i32::from(dual_stack),
            custom_endpoint.as_ptr(),
            custom_endpoint.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc >= 0 {
        String::from_utf8(out[..rc as usize].to_vec()).ok()
    } else {
        None
    }
}

pub fn updater_validate_version(ver: &[u8]) -> bool {
    ensure_thread();
    unsafe { sesh_blood_updater_validate_version(ver.as_ptr(), ver.len()) == 0 }
}

pub fn updater_compare_versions(a: &[u8], b: &[u8]) -> Option<Ordering> {
    ensure_thread();
    match unsafe { sesh_blood_updater_compare_versions(a.as_ptr(), a.len(), b.as_ptr(), b.len()) }
    {
        -1 => Some(Ordering::Less),
        0 => Some(Ordering::Equal),
        1 => Some(Ordering::Greater),
        _ => None,
    }
}

pub fn updater_check_stable(json: &[u8], current: &[u8]) -> Option<(bool, String)> {
    ensure_thread();
    let mut out = [0u8; 128];
    let rc = unsafe {
        sesh_blood_updater_check_stable(
            json.as_ptr(),
            json.len(),
            current.as_ptr(),
            current.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc > 0 {
        let avail = out[0] != 0;
        let ver = String::from_utf8(out[1..rc as usize].to_vec()).ok()?;
        Some((avail, ver))
    } else {
        None
    }
}

pub fn updater_check_beta(
    json: &[u8],
    current: &[u8],
    asset: &[u8],
) -> Result<Option<(bool, String)>, ()> {
    ensure_thread();
    let mut out = [0u8; 128];
    let rc = unsafe {
        sesh_blood_updater_check_beta(
            json.as_ptr(),
            json.len(),
            current.as_ptr(),
            current.len(),
            asset.as_ptr(),
            asset.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc == 0 {
        Ok(None)
    } else if rc > 0 {
        let avail = out[0] != 0;
        let ver = String::from_utf8(out[1..rc as usize].to_vec()).map_err(|_| ())?;
        Ok(Some((avail, ver)))
    } else {
        Err(())
    }
}

pub fn updater_find_sha256sum(sums: &[u8], asset: &[u8]) -> Option<[u8; 64]> {
    ensure_thread();
    let mut out = [0u8; 64];
    let rc = unsafe {
        sesh_blood_updater_find_sha256sum(
            sums.as_ptr(),
            sums.len(),
            asset.as_ptr(),
            asset.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc == 64 { Some(out) } else { None }
}

pub fn updater_verify_sha256(data: &[u8], expected_hex: &[u8]) -> bool {
    ensure_thread();
    unsafe {
        sesh_blood_updater_verify_sha256(
            data.as_ptr(),
            data.len(),
            expected_hex.as_ptr(),
            expected_hex.len(),
        ) == 0
    }
}

pub fn updater_scoop_managed(executable: &Path) -> bool {
    ensure_thread();
    let s = executable.to_string_lossy();
    let b = s.as_bytes();
    unsafe { sesh_blood_updater_scoop_managed(b.as_ptr(), b.len()) == 1 }
}

/// Executes a live HTTPS update check in Blood, returning the raw JSON envelope `{"ok":true,"result":...}` or `{"ok":false,"error":...}`.
pub fn updater_check_live_envelope(
    version: &str,
    os: &str,
    arch: &str,
    executable: &str,
) -> Result<String, String> {
    ensure_thread();
    let mut out = vec![0u8; 8192];
    let rc = unsafe {
        sesh_blood_updater_check_live(
            version.as_ptr(),
            version.len(),
            os.as_ptr(),
            os.len(),
            arch.as_ptr(),
            arch.len(),
            executable.as_ptr(),
            executable.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc >= 0 {
        out.truncate(rc as usize);
        String::from_utf8(out).map_err(|e| e.to_string())
    } else {
        Err("Blood updater check buffer overflow".to_owned())
    }
}

/// Executes a live HTTPS update download + SHA-256 verification in Blood.
pub fn updater_download_live_envelope(
    version: &str,
    asset: &str,
    dest_dir: &Path,
) -> Result<String, String> {
    ensure_thread();
    let dir_s = dest_dir.to_string_lossy();
    let dir_b = dir_s.as_bytes();
    let mut out = vec![0u8; 4096];
    let rc = unsafe {
        sesh_blood_updater_download_live(
            version.as_ptr(),
            version.len(),
            asset.as_ptr(),
            asset.len(),
            dir_b.as_ptr(),
            dir_b.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc >= 0 {
        out.truncate(rc as usize);
        String::from_utf8(out).map_err(|e| e.to_string())
    } else {
        Err("Blood updater download buffer overflow".to_owned())
    }
}

/// Executes any of the 28 Sesh core SDK operations in Blood, returning the raw JSON envelope `{"ok":true,"result":...}` or `{"ok":false,"error":...}`.
pub fn dispatch_envelope(
    config_dir: &Path,
    data_dir: &Path,
    aws_dir: &Path,
    operation: &str,
    args_json: &str,
) -> Result<String, String> {
    ensure_thread();
    let cfg_s = config_dir.to_string_lossy();
    let data_s = data_dir.to_string_lossy();
    let aws_s = aws_dir.to_string_lossy();
    let is_read = matches!(
        operation,
        "desktopStartup" | "snapshot" | "selectSession" | "getAppearance" | "setAppearance"
    );
    let mut cap = match operation {
        "getAppearance" | "setAppearance" => 16 * 1024,
        "desktopStartup" | "snapshot" => 256 * 1024,
        _ => 128 * 1024,
    };
    loop {
        let mut out = Vec::<u8>::with_capacity(cap);
        let rc = unsafe {
            sesh_blood_dispatch(
                cfg_s.as_ptr(),
                cfg_s.len(),
                data_s.as_ptr(),
                data_s.len(),
                aws_s.as_ptr(),
                aws_s.len(),
                operation.as_ptr(),
                operation.len(),
                args_json.as_ptr(),
                args_json.len(),
                out.as_mut_ptr(),
                cap,
            )
        };
        if rc >= 0 {
            unsafe {
                out.set_len(rc as usize);
            }
            return String::from_utf8(out).map_err(|e| e.to_string());
        }
        if rc == -2 && is_read && cap < 16 * 1024 * 1024 {
            cap *= 4;
            continue;
        }
        return Err("Blood dispatch response exceeded buffer size".to_owned());
    }
}

pub fn theme_catalog_names_json(config_dir: &Path) -> Option<String> {
    ensure_thread();
    let cfg_s = config_dir.to_string_lossy();
    let mut out = vec![0u8; 8192];
    let rc = unsafe {
        sesh_blood_theme_catalog_names(cfg_s.as_ptr(), cfg_s.len(), out.as_mut_ptr(), out.len())
    };
    if rc >= 0 {
        out.truncate(rc as usize);
        String::from_utf8(out).ok()
    } else {
        None
    }
}

pub fn theme_catalog_palettes_json(config_dir: &Path, name: &str) -> Option<String> {
    ensure_thread();
    let cfg_s = config_dir.to_string_lossy();
    let mut out = vec![0u8; 8192];
    let rc = unsafe {
        sesh_blood_theme_catalog_palettes(
            cfg_s.as_ptr(),
            cfg_s.len(),
            name.as_ptr(),
            name.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc > 0 {
        out.truncate(rc as usize);
        String::from_utf8(out).ok()
    } else {
        None
    }
}

pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    ensure_thread();
    let v = unsafe { sesh_blood_rfc3339_parse_ms(raw.as_ptr(), raw.len()) };
    if v == -9223372036854775807 { None } else { Some(v) }
}

pub fn format_rfc3339_ms(epoch_ms: i64) -> String {
    ensure_thread();
    let mut out = [0u8; 32];
    let rc = unsafe { sesh_blood_format_rfc3339_ms(epoch_ms, out.as_mut_ptr(), out.len()) };
    if rc > 0 {
        String::from_utf8_lossy(&out[..rc as usize]).into_owned()
    } else {
        "1970-01-01T00:00:00.000Z".to_owned()
    }
}

pub fn format_local_datetime(epoch_secs: i64, hm_only: bool) -> String {
    ensure_thread();
    let mut out = [0u8; 32];
    let rc = unsafe {
        sesh_blood_format_local_datetime(epoch_secs, i32::from(hm_only), out.as_mut_ptr(), out.len())
    };
    if rc > 0 {
        String::from_utf8_lossy(&out[..rc as usize]).into_owned()
    } else if hm_only {
        "00:00".to_owned()
    } else {
        "1970-01-01T00:00:00".to_owned()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    ensure_thread();
    let mut out = [0u8; 64];
    let rc = unsafe { sesh_blood_sha256_hex(data.as_ptr(), data.len(), out.as_mut_ptr(), out.len()) };
    if rc == 64 {
        String::from_utf8_lossy(&out).into_owned()
    } else {
        String::new()
    }
}

/// Single-call, zero-JSON binary preload returning packed `Appearance` + `Snapshot` bytes.
pub fn preload_binary_bytes(
    config_dir: &Path,
    data_dir: &Path,
    aws_dir: &Path,
    include_snapshot: bool,
) -> Result<Vec<u8>, String> {
    ensure_thread();
    let cfg_s = config_dir.to_string_lossy();
    let data_s = data_dir.to_string_lossy();
    let aws_s = aws_dir.to_string_lossy();
    let mut cap = if include_snapshot { 256 * 1024 } else { 16 * 1024 };
    loop {
        let mut out = Vec::<u8>::with_capacity(cap);
        let rc = unsafe {
            sesh_blood_preload_binary(
                cfg_s.as_ptr(),
                cfg_s.len(),
                data_s.as_ptr(),
                data_s.len(),
                aws_s.as_ptr(),
                aws_s.len(),
                i32::from(include_snapshot),
                out.as_mut_ptr(),
                cap,
            )
        };
        if rc >= 0 {
            unsafe {
                out.set_len(rc as usize);
            }
            return Ok(out);
        }
        if rc == -2 && cap < 16 * 1024 * 1024 {
            cap *= 4;
            continue;
        }
        return Err("Blood binary preload failed".to_owned());
    }
}

/// Resident flat-arena Blood search index (`std.hot.box_new_shared<AccountSearchIndex>`).
pub struct BloodSearchIndex {
    handle: u64,
    len: usize,
}

impl BloodSearchIndex {
    pub fn from_packed(packed: &[u8], len: usize) -> Option<Self> {
        ensure_thread();
        let handle = unsafe { sesh_blood_index_open(packed.as_ptr(), packed.len()) };
        if handle == 0 {
            None
        } else {
            Some(Self { handle, len })
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn search(&self, query: &str) -> Vec<usize> {
        if self.len == 0 {
            return Vec::new();
        }
        if query.trim().is_empty() {
            return (0..self.len).collect();
        }
        ensure_thread();
        let cap = self.len * 4;
        let mut out = Vec::<u8>::with_capacity(cap);
        let rc = unsafe {
            sesh_blood_index_search(
                self.handle,
                query.as_ptr(),
                query.len(),
                out.as_mut_ptr(),
                cap,
            )
        };
        if rc <= 0 {
            return Vec::new();
        }
        unsafe {
            out.set_len(rc as usize);
        }
        let count = (rc as usize) / 4;
        let mut res = Vec::with_capacity(count);
        for chunk in out.chunks_exact(4) {
            res.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize);
        }
        res
    }
}

impl Drop for BloodSearchIndex {
    fn drop(&mut self) {
        if self.handle != 0 {
            ensure_thread();
            unsafe {
                sesh_blood_index_free(self.handle);
            }
            self.handle = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_roundtrips_all_blood_modules() {
        assert!(updater_validate_version(b"1.7.0-beta.4"));
        assert!(!updater_validate_version(b"v1.7.0"));
        assert_eq!(
            updater_compare_versions(b"18446744073709551616.0.0", b"18446744073709551617.0.0"),
            Some(Ordering::Less)
        );
        assert_eq!(
            parse_rfc3339_ms("2023-11-14T22:13:20.123Z"),
            Some(1700000000123)
        );
        assert_eq!(format_rfc3339_ms(1700000000123), "2023-11-14T22:13:20.123Z");
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let items = [
            "Production Core 111122223333 AdministratorAccess us-east-1 prod-admin Platform",
            "Staging Web 444455556666 ReadOnlyAccess eu-north-1 stage-ro Frontend",
            "Sandbox ML 777788889999 PowerUserAccess us-west-2 ml-dev Data",
        ];
        let mut packed = Vec::new();
        packed.extend_from_slice(&(items.len() as u32).to_le_bytes());
        for s in items {
            packed.extend_from_slice(&(s.len() as u32).to_le_bytes());
            packed.extend_from_slice(s.as_bytes());
        }
        let idx = BloodSearchIndex::from_packed(&packed, items.len()).unwrap();
        assert_eq!(idx.search("prod admin"), vec![0]);
        assert_eq!(idx.search("EU-NORTH-1"), vec![1]);
        assert_eq!(idx.search("access"), vec![0, 1, 2]);
        assert_eq!(idx.search("nonexistent"), Vec::<usize>::new());
    }
}
