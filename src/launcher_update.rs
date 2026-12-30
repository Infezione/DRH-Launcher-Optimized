use cargo_packager_updater::semver::Version;
use reqwest::header::{CACHE_CONTROL, PRAGMA};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::fs::OpenOptions;
#[cfg(target_os = "windows")]
use std::io;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;
#[cfg(target_os = "windows")]
use std::os::windows::fs::OpenOptionsExt;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
use std::thread;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const ERROR_NOT_SAME_DEVICE: i32 = 17;

const DEFAULT_UPDATE_ENDPOINT: &str =
    "https://github.com/Infezione/DRH-Launcher-Optimized/releases/latest/download/drh-opt-latest.json";

#[cfg(target_os = "windows")]
const CLEANUP_OLD_EXE_ENV: &str = "DRHL_CLEANUP_OLD_EXE";
#[cfg(target_os = "windows")]
const CLEANUP_WAIT_PID_ENV: &str = "DRHL_CLEANUP_WAIT_PID";
#[cfg(target_os = "windows")]
const STAGING_DIR_NAME: &str = "drh-launcher-update";
const HIDDEN_OLD_PREFIX: &str = ".drh-launcher-old-";
const HIDDEN_NEW_PREFIX: &str = ".drh-launcher-new-";

#[derive(Clone, Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    drh_version: Option<String>,
    download_url: String,
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Clone, Debug)]
struct VerifiedDownload {
    bytes: u64,
    sha256: String,
}

#[derive(Clone, Debug)]
pub struct LauncherUpdate {
    display_version: String,
    download_url: String,
    expected_sha256: Option<String>,
}

impl LauncherUpdate {
    pub fn version(&self) -> &str {
        &self.display_version
    }

    pub fn install_and_restart(&self) -> Result<(), String> {
        if !automatic_update_supported() {
            return Err(
                "Automatic launcher updates are only supported on Windows release builds."
                    .to_string(),
            );
        }

        #[cfg(target_os = "windows")]
        {
            let current_exe = env::current_exe()
                .map_err(|error| format!("Could not locate current DRH Launcher: {error}"))?;
            let (staged_exe, staged_hidden) = choose_staged_update_path(&current_exe);

            let verified = download_and_verify(
                &self.download_url,
                &staged_exe,
                self.expected_sha256.as_deref(),
                staged_hidden,
            )?;

            match replace_running_exe_in_place(&current_exe, &staged_exe, &verified) {
                Ok(backup_path) => {
                    Command::new(&current_exe)
                        .env(CLEANUP_OLD_EXE_ENV, &backup_path)
                        .env(CLEANUP_WAIT_PID_ENV, std::process::id().to_string())
                        .spawn()
                        .map_err(|error| {
                            format!(
                                "DRH Launcher was updated, but could not be restarted automatically: {error}"
                            )
                        })?;
                    std::process::exit(0);
                }
                Err(in_place_error) => {
                    if staged_exe.exists() {
                        spawn_windows_self_replace_fallback(
                            &current_exe,
                            &staged_exe,
                            verified.bytes,
                        )
                        .map_err(|fallback_error| {
                            let _ = fs::remove_file(&staged_exe);
                            format!(
                                "Could not replace DRH Launcher ({in_place_error}; fallback failed: {fallback_error})"
                            )
                        })?;
                        std::process::exit(0);
                    }
                    Err(in_place_error)
                }
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            Err("Automatic launcher updates are only supported on Windows release builds.".to_string())
        }
    }
}

pub fn automatic_updates_configured() -> bool {
    cfg!(target_os = "windows")
}

pub fn automatic_update_supported() -> bool {
    cfg!(target_os = "windows") && !cfg!(debug_assertions)
}

#[cfg(target_os = "windows")]
pub fn cleanup_stale_update_files() {
    let old_exe = env::var_os(CLEANUP_OLD_EXE_ENV).map(PathBuf::from);
    let wait_pid = env::var(CLEANUP_WAIT_PID_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|&pid| pid != 0 && pid != std::process::id());

    if let Some(pid) = wait_pid {
        wait_for_process_exit(pid, 2_000);
    }

    let pending_old = old_exe.and_then(|path| match fs::remove_file(&path) {
        Ok(()) => None,
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(path),
    });

    let _ = thread::spawn(move || {
        if let Some(old_path) = pending_old {
            let mut deleted = false;
            for _ in 0..40 {
                match fs::remove_file(&old_path) {
                    Ok(()) => {
                        deleted = true;
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        deleted = true;
                        break;
                    }
                    Err(_) => thread::sleep(Duration::from_millis(250)),
                }
            }
            if !deleted {
                schedule_delete_on_reboot(&old_path);
            }
        }

        if let Ok(current_exe) = env::current_exe() {
            sweep_sibling_stale_files(&current_exe);
        }

        sweep_temp_staging_dir();
    });
}

#[cfg(not(target_os = "windows"))]
pub fn cleanup_stale_update_files() {}

pub fn check() -> Result<Option<LauncherUpdate>, String> {
    if !automatic_update_supported() {
        return Err("Automatic launcher updates are unavailable for this build.".to_string());
    }

    let current_version = Version::parse(env!("CARGO_PKG_VERSION"))
        .map_err(|error| format!("Invalid launcher version: {error}"))?;
    let runtime_update_endpoint = env::var("DRHL_UPDATE_ENDPOINT").ok();
    let endpoint = configured_update_endpoint(
        runtime_update_endpoint.as_deref(),
        option_env!("DRHL_UPDATE_ENDPOINT"),
    );

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let request_url = cache_busted_url(endpoint, nonce);

    let client = build_http_client(Duration::from_secs(15))?;
    let response = client
        .get(&request_url)
        .header(CACHE_CONTROL, "no-cache")
        .header(PRAGMA, "no-cache")
        .send()
        .map_err(|error| format!("Could not check launcher updates: {error}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Could not check launcher updates: HTTP {}",
            response.status()
        ));
    }

    let manifest: UpdateManifest = response
        .json()
        .map_err(|error| format!("Invalid launcher update manifest: {error}"))?;

    let remote_version = Version::parse(manifest.version.trim().trim_start_matches('v'))
        .map_err(|error| {
            format!(
                "Invalid remote launcher version '{}': {error}",
                manifest.version
            )
        })?;

    if remote_version <= current_version {
        return Ok(None);
    }

    let display_version = match manifest.drh_version.as_deref().map(str::trim) {
        Some(drh) if !drh.is_empty() => format!("{remote_version} ({drh})"),
        _ => remote_version.to_string(),
    };

    Ok(Some(LauncherUpdate {
        display_version,
        download_url: manifest.download_url.trim().to_string(),
        expected_sha256: manifest
            .sha256
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
    }))
}

fn build_http_client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .user_agent(format!("DRH-Launcher-Optimized/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("Could not initialize HTTP client: {error}"))
}

#[cfg(target_os = "windows")]
fn update_staging_dir() -> PathBuf {
    env::temp_dir().join(STAGING_DIR_NAME)
}

#[cfg(target_os = "windows")]
fn unique_nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[cfg(target_os = "windows")]
fn choose_staged_update_path(current_exe: &Path) -> (PathBuf, bool) {
    let pid = std::process::id();
    let nonce = unique_nonce();
    let staging_dir = update_staging_dir();
    if fs::create_dir_all(&staging_dir).is_ok() {
        (
            staging_dir.join(format!("DRH-Launcher-new-{pid}-{nonce}.exe")),
            false,
        )
    } else {
        (
            current_exe.with_file_name(format!("{HIDDEN_NEW_PREFIX}{pid}-{nonce}.tmp")),
            true,
        )
    }
}

#[cfg(target_os = "windows")]
fn download_and_verify(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    hide_on_windows: bool,
) -> Result<VerifiedDownload, String> {
    let client = build_http_client(Duration::from_secs(600))?;
    let mut response = client
        .get(url)
        .send()
        .map_err(|error| format!("Could not download launcher update: {error}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Launcher update download failed: HTTP {}",
            response.status()
        ));
    }

    let _ = fs::remove_file(dest);
    let mut out = File::create(dest)
        .map_err(|error| format!("Could not create {}: {error}", dest.display()))?;
    if hide_on_windows {
        set_file_hidden(dest);
    }

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total_bytes: u64 = 0;
    let mut header = [0u8; 2];

    let read_result: Result<(), String> = (|| {
        loop {
            let n = response
                .read(&mut buf)
                .map_err(|error| format!("Error reading launcher update stream: {error}"))?;
            if n == 0 {
                break;
            }
            if total_bytes == 0 && n >= 2 {
                header[0] = buf[0];
                header[1] = buf[1];
            } else if total_bytes == 0 && n == 1 {
                header[0] = buf[0];
            } else if total_bytes == 1 && n >= 1 {
                header[1] = buf[0];
            }
            out.write_all(&buf[..n])
                .map_err(|error| format!("Error writing {}: {error}", dest.display()))?;
            hasher.update(&buf[..n]);
            total_bytes += n as u64;
        }
        out.flush()
            .map_err(|error| format!("Could not flush {}: {error}", dest.display()))?;
        let _ = out.sync_all();
        Ok(())
    })();

    drop(out);

    if let Err(error) = read_result {
        let _ = fs::remove_file(dest);
        return Err(error);
    }

    if total_bytes < 1_000_000 || header != *b"MZ" {
        let _ = fs::remove_file(dest);
        return Err("Downloaded launcher update is not a valid Windows executable.".to_string());
    }

    let actual = hex_lower(&hasher.finalize());
    if let Some(expected) = expected_sha256 {
        if actual != expected {
            let _ = fs::remove_file(dest);
            return Err(format!(
                "Launcher update checksum mismatch (expected {expected}, got {actual})."
            ));
        }
    }

    Ok(VerifiedDownload {
        bytes: total_bytes,
        sha256: actual,
    })
}

#[cfg(target_os = "windows")]
fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("Could not open {} for verification: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|error| format!("Could not read {} for verification: {error}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

#[cfg(target_os = "windows")]
fn wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(target_os = "windows")]
fn move_file_ex(source: &Path, destination: &Path, flags: u32) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let src = wide_null(source);
    let dst = wide_null(destination);
    let ok = unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), flags) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn set_file_hidden(path: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};

    let wide = wide_null(path);
    unsafe {
        let _ = SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN);
    }
}

#[cfg(target_os = "windows")]
fn schedule_delete_on_reboot(path: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};

    let wide = wide_null(path);
    unsafe {
        let _ = MoveFileExW(wide.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

#[cfg(target_os = "windows")]
fn wait_for_process_exit(pid: u32, timeout_ms: u32) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
            let _ = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(target_os = "windows")]
fn is_file_unlocked(path: &Path) -> bool {
    OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(path)
        .is_ok()
}

#[cfg(target_os = "windows")]
fn sweep_sibling_stale_files(current_exe: &Path) {
    let Some(parent) = current_exe.parent() else {
        return;
    };
    let Some(exe_name) = current_exe.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_stale_sibling_update_file(name, exe_name) && is_file_unlocked(&path) {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(target_os = "windows")]
fn sweep_temp_staging_dir() {
    let staging_dir = update_staging_dir();
    let Ok(entries) = fs::read_dir(&staging_dir) else {
        return;
    };
    let min_age = Duration::from_secs(60);
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_old_enough = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|elapsed| elapsed >= min_age);
        if is_old_enough && is_file_unlocked(&path) {
            let _ = fs::remove_file(&path);
        }
    }
    let _ = fs::remove_dir(&staging_dir);
}

#[cfg(target_os = "windows")]
fn replace_running_exe_in_place(
    current_exe: &Path,
    staged_exe: &Path,
    verified: &VerifiedDownload,
) -> Result<PathBuf, String> {
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_COPY_ALLOWED, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let pid = std::process::id();
    let nonce = unique_nonce();
    let rename_flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;

    // Phase 1: move the currently running executable out of the way.
    // On Windows an executing image can be renamed in place (or moved on the same volume)
    // even while another instance is open.
    let mut backup_path: Option<PathBuf> = None;
    let mut last_phase1_error: Option<io::Error> = None;
    let mut try_sibling_backup = false;

    let staging_dir = update_staging_dir();
    if fs::create_dir_all(&staging_dir).is_ok() {
        let temp_backup = staging_dir.join(format!("DRH-Launcher-old-{pid}-{nonce}.exe"));
        for attempt in 0..8 {
            match move_file_ex(current_exe, &temp_backup, rename_flags) {
                Ok(()) => {
                    backup_path = Some(temp_backup);
                    break;
                }
                Err(error) => {
                    let cross_device = error.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE);
                    last_phase1_error = Some(error);
                    if cross_device {
                        try_sibling_backup = true;
                        break;
                    }
                    if attempt < 7 {
                        thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        }
    } else {
        try_sibling_backup = true;
    }

    if backup_path.is_none() && try_sibling_backup {
        let sibling_backup =
            current_exe.with_file_name(format!("{HIDDEN_OLD_PREFIX}{pid}-{nonce}.tmp"));
        for attempt in 0..8 {
            match move_file_ex(current_exe, &sibling_backup, rename_flags) {
                Ok(()) => {
                    set_file_hidden(&sibling_backup);
                    backup_path = Some(sibling_backup);
                    break;
                }
                Err(error) => {
                    last_phase1_error = Some(error);
                    if attempt < 7 {
                        thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        }
    }

    let Some(backup_path) = backup_path else {
        let detail = last_phase1_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "unknown OS error".to_string());
        return Err(format!("Could not move current DRH Launcher aside: {detail}"));
    };

    // Phase 2: place the verified new executable at current_exe.
    let install_flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH;
    let mut placed = false;
    let mut last_phase2_error: Option<String> = None;

    for attempt in 0..20 {
        match move_file_ex(staged_exe, current_exe, install_flags) {
            Ok(()) => {
                placed = true;
                break;
            }
            Err(error) => {
                last_phase2_error = Some(error.to_string());
                if attempt >= 15 {
                    match fs::copy(staged_exe, current_exe) {
                        Ok(_) => {
                            let _ = fs::remove_file(staged_exe);
                            placed = true;
                            break;
                        }
                        Err(copy_error) => {
                            last_phase2_error = Some(copy_error.to_string());
                        }
                    }
                }
                if attempt < 19 {
                    thread::sleep(Duration::from_millis(150));
                }
            }
        }
    }

    let rollback = |backup: &Path, current: &Path| {
        let _ = fs::remove_file(current);
        for attempt in 0..10 {
            if move_file_ex(backup, current, rename_flags).is_ok() {
                break;
            }
            if attempt < 9 {
                thread::sleep(Duration::from_millis(100));
            }
        }
    };

    if !placed {
        rollback(&backup_path, current_exe);
        let detail = last_phase2_error.unwrap_or_else(|| "unknown error".to_string());
        return Err(format!(
            "Could not install updated DRH Launcher: {detail}"
        ));
    }

    let verify_result = (|| -> Result<(), String> {
        let meta = fs::metadata(current_exe)
            .map_err(|error| format!("Could not stat updated DRH Launcher: {error}"))?;
        if meta.len() != verified.bytes {
            return Err(format!(
                "Updated DRH Launcher size mismatch (expected {} bytes, got {} bytes).",
                verified.bytes,
                meta.len()
            ));
        }
        let actual_sha = file_sha256(current_exe)?;
        if actual_sha != verified.sha256 {
            return Err(format!(
                "Updated DRH Launcher checksum mismatch (expected {}, got {actual_sha}).",
                verified.sha256
            ));
        }
        Ok(())
    })();

    if let Err(error) = verify_result {
        rollback(&backup_path, current_exe);
        return Err(error);
    }

    Ok(backup_path)
}

#[cfg(target_os = "windows")]
fn spawn_windows_self_replace_fallback(
    current_exe: &Path,
    staged_exe: &Path,
    expected_len: u64,
) -> Result<(), String> {
    let script = build_windows_fallback_script(
        std::process::id(),
        current_exe,
        staged_exe,
        expected_len,
    );

    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Could not launch updater helper: {error}"))?;

    Ok(())
}

fn build_windows_fallback_script(
    pid: u32,
    current_exe: &Path,
    staged_exe: &Path,
    expected_len: u64,
) -> String {
    let cur = ps_single_quote(&strip_windows_verbatim_prefix(current_exe));
    let new = ps_single_quote(&strip_windows_verbatim_prefix(staged_exe));

    format!(
        "$ErrorActionPreference = 'Stop'; \
         $p = {pid}; $cur = {cur}; $new = {new}; $expectedLen = {expected_len}; \
         for ($i = 0; $i -lt 150; $i++) {{ if (-not (Get-Process -Id $p -ErrorAction SilentlyContinue)) {{ break }}; Start-Sleep -Milliseconds 100 }}; \
         Start-Sleep -Milliseconds 250; \
         $ok = $false; \
         for ($i = 0; $i -lt 100; $i++) {{ \
           try {{ \
             try {{ Move-Item -LiteralPath $new -Destination $cur -Force -ErrorAction Stop }} \
             catch {{ [System.IO.File]::Copy($new, $cur, $true); [System.IO.File]::Delete($new) }}; \
             if ((-not (Test-Path -LiteralPath $new)) -and ((Get-Item -LiteralPath $cur -ErrorAction Stop).Length -eq $expectedLen)) {{ $ok = $true; break }} \
           }} catch {{ Start-Sleep -Milliseconds 200 }} \
         }}; \
         if ($ok) {{ Start-Process -FilePath $cur }} else {{ Remove-Item -LiteralPath $new -Force -ErrorAction SilentlyContinue }}"
    )
}

fn strip_windows_verbatim_prefix(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text.into_owned()
    }
}

fn is_stale_sibling_update_file(file_name: &str, exe_name: &str) -> bool {
    if file_name.eq_ignore_ascii_case(exe_name) {
        return false;
    }
    let lower_name = file_name.to_ascii_lowercase();
    let lower_exe = exe_name.to_ascii_lowercase();
    if lower_name == format!("{lower_exe}.new")
        || lower_name == format!("{lower_exe}.old")
        || lower_name == format!("{lower_exe}.tmp")
    {
        return true;
    }
    (lower_name.starts_with(HIDDEN_OLD_PREFIX) || lower_name.starts_with(HIDDEN_NEW_PREFIX))
        && lower_name.ends_with(".tmp")
}

fn ps_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn configured_update_endpoint<'a>(
    runtime_value: Option<&'a str>,
    compile_time_value: Option<&'a str>,
) -> &'a str {
    non_empty_trimmed(runtime_value)
        .or_else(|| non_empty_trimmed(compile_time_value))
        .unwrap_or(DEFAULT_UPDATE_ENDPOINT)
}

fn cache_busted_url(url: &str, nonce: u64) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}t={nonce}")
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    let value = value?.trim();
    if value.is_empty() { None } else { Some(value) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_build_does_not_claim_installed_update_support() {
        if cfg!(debug_assertions) {
            assert!(!automatic_update_supported());
        }
    }

    #[test]
    fn update_endpoint_defaults_to_latest_github_release() {
        assert_eq!(
            configured_update_endpoint(None, None),
            DEFAULT_UPDATE_ENDPOINT
        );
        assert_eq!(
            configured_update_endpoint(Some(""), Some("")),
            DEFAULT_UPDATE_ENDPOINT
        );
        assert_eq!(
            configured_update_endpoint(Some("  \n\t  "), None),
            DEFAULT_UPDATE_ENDPOINT
        );
    }

    #[test]
    fn update_endpoint_can_be_overridden_at_compile_time() {
        assert_eq!(
            configured_update_endpoint(None, Some("  https://example.test/latest.json  ")),
            "https://example.test/latest.json"
        );
    }

    #[test]
    fn update_endpoint_can_be_overridden_at_runtime() {
        assert_eq!(
            configured_update_endpoint(
                Some("  https://runtime.example.test/latest.json  "),
                Some("https://compile.example.test/latest.json"),
            ),
            "https://runtime.example.test/latest.json"
        );
        assert_eq!(
            configured_update_endpoint(
                Some("  "),
                Some("https://compile.example.test/latest.json"),
            ),
            "https://compile.example.test/latest.json"
        );
    }

    #[test]
    fn cache_busted_url_appends_query_cleanly() {
        assert_eq!(
            cache_busted_url("https://example.test/drh-opt-latest.json", 42),
            "https://example.test/drh-opt-latest.json?t=42"
        );
        assert_eq!(
            cache_busted_url("https://example.test/drh-opt-latest.json?foo=bar", 99),
            "https://example.test/drh-opt-latest.json?foo=bar&t=99"
        );
    }

    #[test]
    fn strip_windows_verbatim_prefix_handles_standard_and_unc_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\C:\Users\Alice\DRH-Launcher.exe")),
            r"C:\Users\Alice\DRH-Launcher.exe"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\server\share\DRH-Launcher.exe")),
            r"\\server\share\DRH-Launcher.exe"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"C:\Users\Alice\DRH-Launcher.exe")),
            r"C:\Users\Alice\DRH-Launcher.exe"
        );
    }

    #[test]
    fn is_stale_sibling_update_file_matches_expected_names_only() {
        assert!(is_stale_sibling_update_file("DRH-Launcher.exe.new", "DRH-Launcher.exe"));
        assert!(is_stale_sibling_update_file("drh-launcher.exe.OLD", "DRH-Launcher.exe"));
        assert!(is_stale_sibling_update_file("DRH-Launcher.exe.tmp", "DRH-Launcher.exe"));
        assert!(is_stale_sibling_update_file(".drh-launcher-old-123-456.tmp", "DRH-Launcher.exe"));
        assert!(is_stale_sibling_update_file(".drh-launcher-new-123-456.tmp", "DRH-Launcher.exe"));

        assert!(!is_stale_sibling_update_file("DRH-Launcher.exe", "DRH-Launcher.exe"));
        assert!(!is_stale_sibling_update_file("notes.txt", "DRH-Launcher.exe"));
        assert!(!is_stale_sibling_update_file("DRH-Launcher.exe.bak", "DRH-Launcher.exe"));
        assert!(!is_stale_sibling_update_file(".drh-launcher-old-123-456.exe", "DRH-Launcher.exe"));
    }

    #[test]
    fn fallback_script_enforces_stop_and_length_check() {
        let script = build_windows_fallback_script(
            4242,
            Path::new(r"\\?\C:\Users\Alice\DRH-Launcher.exe"),
            Path::new(r"\\?\C:\Temp\drh-launcher-update\DRH-Launcher-new.exe"),
            68_979_094,
        );
        assert!(script.starts_with("$ErrorActionPreference = 'Stop';"));
        assert!(script.contains("-ErrorAction Stop"));
        assert!(script.contains("$expectedLen = 68979094"));
        assert!(script.contains("C:\\Users\\Alice\\DRH-Launcher.exe"));
        assert!(!script.contains(r"\\?\"));
    }
}
