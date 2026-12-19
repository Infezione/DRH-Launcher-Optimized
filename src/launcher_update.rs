use cargo_packager_updater::semver::Version;
use reqwest::header::{CACHE_CONTROL, PRAGMA};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const DEFAULT_UPDATE_ENDPOINT: &str =
    "https://github.com/Infezione/DRH-Launcher-Optimized/releases/latest/download/drh-opt-latest.json";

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

        let current_exe = env::current_exe()
            .map_err(|error| format!("Could not locate current DRH Launcher: {error}"))?;
        let staged_exe = staged_update_path(&current_exe);

        download_and_verify(&self.download_url, &staged_exe, self.expected_sha256.as_deref())?;
        spawn_windows_self_replace(&current_exe, &staged_exe)?;
        std::process::exit(0);
    }
}

pub fn automatic_updates_configured() -> bool {
    cfg!(target_os = "windows")
}

pub fn automatic_update_supported() -> bool {
    cfg!(target_os = "windows") && !cfg!(debug_assertions)
}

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

fn staged_update_path(current_exe: &std::path::Path) -> PathBuf {
    let mut name = current_exe.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    current_exe.with_file_name(name)
}

fn download_and_verify(
    url: &str,
    dest: &std::path::Path,
    expected_sha256: Option<&str>,
) -> Result<(), String> {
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

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total_bytes: u64 = 0;
    let mut header = [0u8; 2];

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
    drop(out);

    if total_bytes < 1_000_000 || header != *b"MZ" {
        let _ = fs::remove_file(dest);
        return Err("Downloaded launcher update is not a valid Windows executable.".to_string());
    }

    if let Some(expected) = expected_sha256 {
        let actual = hex_lower(&hasher.finalize());
        if actual != expected {
            let _ = fs::remove_file(dest);
            return Err(format!(
                "Launcher update checksum mismatch (expected {expected}, got {actual})."
            ));
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn spawn_windows_self_replace(
    current_exe: &std::path::Path,
    staged_exe: &std::path::Path,
) -> Result<(), String> {
    let pid = std::process::id();
    let cur = ps_single_quote(&current_exe.to_string_lossy());
    let new = ps_single_quote(&staged_exe.to_string_lossy());

    let script = format!(
        "$p = {pid}; \
         for ($i = 0; $i -lt 150; $i++) {{ if (-not (Get-Process -Id $p -ErrorAction SilentlyContinue)) {{ break }}; Start-Sleep -Milliseconds 100 }}; \
         $ok = $false; \
         for ($i = 0; $i -lt 50; $i++) {{ \
           try {{ Move-Item -LiteralPath {new} -Destination {cur} -Force; $ok = $true; break }} catch {{ Start-Sleep -Milliseconds 200 }} \
         }}; \
         if ($ok) {{ Start-Process -FilePath {cur} }}"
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

#[cfg(not(target_os = "windows"))]
fn spawn_windows_self_replace(
    _current_exe: &std::path::Path,
    _staged_exe: &std::path::Path,
) -> Result<(), String> {
    Err("Self-replace update is only supported on Windows.".to_string())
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
}
