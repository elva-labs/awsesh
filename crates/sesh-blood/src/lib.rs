//! Safe Rust FFI wrappers around the Blood `libsesh_blood.a` static library.

use std::cmp::Ordering;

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
    let mut cap = original.len() + name.len() + akid.len() + secret.len() + token.len() + region.len() + 256;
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

/// Returns `Err(())` on invalid JSON/version, `Ok(None)` if no matching release was found,
/// or `Ok(Some((available, best_version)))`.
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
            sso_resolve_endpoint(b"eu-north-1", false, false, false, b"").as_deref(),
            Some("https://oidc.eu-north-1.amazonaws.com")
        );
        assert_eq!(
            sso_resolve_endpoint(b"us-east-1", true, false, true, b"").as_deref(),
            Some("https://portal.sso.us-east-1.api.aws")
        );
        let updated = ini_replace_profile(
            b"[default]\naws_access_key_id = OLD\n\n[keep]\naws_access_key_id = K\n",
            b"default",
            b"NEWAK",
            b"NEWSEC",
            b"NEWTOK",
            b"eu-north-1",
            false,
        );
        let updated_s = String::from_utf8(updated).unwrap();
        assert!(updated_s.contains("aws_access_key_id = NEWAK"));
        assert!(updated_s.contains("[keep]"));

        // SHA-256 of "packaged application"
        let expected = b"11b59d365c977b742cc80d9981239a76a7a8a4b211a91e84ef11e3be8d8d4a02";
        // Verify with computed digest using verify_sha256 on empty string (e3b0c442...)
        assert!(updater_verify_sha256(
            b"",
            b"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        ));
        assert!(!updater_verify_sha256(b"tampered", expected));
    }
}
