use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::paths;

pub const TRAILER_MAGIC: &[u8; 8] = b"DRHOPT01";
pub const TRAILER_LEN: u64 = 48; // 32-byte SHA-256 + 8-byte u64 LE payload_len + 8-byte magic
pub const ENGINE_DIR_NAME: &str = "optimized-engine";
pub const STAMP_FILE_NAME: &str = ".bundle-sha256";
const TEMP_DIR_NAME: &str = "optimized-engine.tmp";
const ZSTD_PACK_LEVEL: i32 = 12;

pub const BUNDLED_FILES: &[&str] = &[
    "Dungeon Rampage Haxe.exe",
    "lime.ndll",
    "steamwrap.ndll",
    "steam_api64.dll",
    "steam_api.dll",
    "steam_appid.txt",
];

pub const ASSET_LINK_DIRS: &[&str] = &["DbConfiguration", "lib", "manifest", "Resources"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TrailerInfo {
    payload_offset: u64,
    payload_len: u64,
    sha256: [u8; 32],
}

pub fn engine_dir(install_dir: &Path) -> PathBuf {
    paths::data_dir(install_dir).join(ENGINE_DIR_NAME)
}

pub fn bundled_executable_path(install_dir: &Path) -> PathBuf {
    engine_dir(install_dir).join("Dungeon Rampage Haxe.exe")
}

pub fn run_pack_cli_if_requested(args: &[OsString]) -> Option<i32> {
    if args.first().and_then(|arg| arg.to_str()) != Some("--pack-optimized-engine") {
        return None;
    }

    if args.len() != 4 {
        eprintln!(
            "Usage: DRH-Launcher --pack-optimized-engine <base_exe> <engine_dir> <output_exe>"
        );
        return Some(2);
    }

    let base_exe = Path::new(&args[1]);
    let engine_src_dir = Path::new(&args[2]);
    let output_exe = Path::new(&args[3]);

    match pack_into_executable(base_exe, engine_src_dir, output_exe) {
        Ok((payload_len, total_len)) => {
            println!(
                "Packed optimized engine into {} (payload={} bytes, total={} bytes)",
                output_exe.display(),
                payload_len,
                total_len
            );
            Some(0)
        }
        Err(error) => {
            eprintln!("Failed to pack optimized engine: {error}");
            Some(1)
        }
    }
}

pub fn ensure_extracted(install_dir: &Path) -> Result<Option<PathBuf>, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not resolve current executable path: {error}"))?;
    ensure_extracted_from_executable(&exe, install_dir)
}

pub fn ensure_extracted_from_executable(
    exe_path: &Path,
    install_dir: &Path,
) -> Result<Option<PathBuf>, String> {
    let mut file = File::open(exe_path)
        .map_err(|error| format!("Could not open {}: {error}", exe_path.display()))?;
    let Some(trailer) = read_trailer(&mut file)? else {
        return Ok(None);
    };

    let target_dir = engine_dir(install_dir);
    let target_exe = target_dir.join("Dungeon Rampage Haxe.exe");
    let stamp_path = target_dir.join(STAMP_FILE_NAME);
    let expected_hex = hex_lower(&trailer.sha256);

    if stamp_matches(&stamp_path, &expected_hex) && all_bundled_files_exist(&target_dir) {
        return Ok(Some(target_exe));
    }

    verify_payload_sha256(&mut file, &trailer)?;

    let temp_dir = paths::data_dir(install_dir).join(TEMP_DIR_NAME);
    if temp_dir.exists() {
        let _ = fs::remove_dir_all(&temp_dir);
    }
    fs::create_dir_all(&temp_dir)
        .map_err(|error| format!("Could not create temp dir {}: {error}", temp_dir.display()))?;

    let extract_result = extract_payload_to_temp(&mut file, &trailer, &temp_dir);
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(error);
    }

    if !all_bundled_files_exist(&temp_dir) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err("Bundled engine archive is missing required runtime files.".to_string());
    }

    fs::create_dir_all(&target_dir)
        .map_err(|error| format!("Could not create engine dir {}: {error}", target_dir.display()))?;

    for name in BUNDLED_FILES {
        let src = temp_dir.join(name);
        let dst = target_dir.join(name);
        if dst.exists() {
            fs::remove_file(&dst)
                .map_err(|error| format!("Could not replace {}: {error}", dst.display()))?;
        }
        move_file_with_fallback(&src, &dst)?;
    }
    let _ = fs::remove_dir_all(&temp_dir);

    fs::write(&stamp_path, format!("{expected_hex}\n"))
        .map_err(|error| format!("Could not write bundle stamp {}: {error}", stamp_path.display()))?;

    Ok(Some(target_exe))
}

pub fn sync_asset_links_if_needed(executable: &Path, game_dir: &Path) -> Result<(), String> {
    let Some(exec_dir) = executable.parent() else {
        return Ok(());
    };
    if paths_match(exec_dir, game_dir) {
        return Ok(());
    }

    let is_bundled_or_needs_assets =
        exec_dir.join(STAMP_FILE_NAME).is_file() || !exec_dir.join("Resources").exists();
    if !is_bundled_or_needs_assets || !game_dir.join("Resources").is_dir() {
        return Ok(());
    }

    for dir_name in ASSET_LINK_DIRS {
        let target = game_dir.join(dir_name);
        if !target.is_dir() {
            continue;
        }
        let link = exec_dir.join(dir_name);

        if let Ok(meta) = fs::symlink_metadata(&link) {
            if canonical_paths_match(&link, &target) {
                continue;
            }
            if is_reparse_or_symlink(&meta) {
                remove_directory_link(&link, &meta)?;
            } else {
                // Preserve real non-link directories placed manually by the user.
                continue;
            }
        }

        create_directory_link(&link, &target)?;
    }

    Ok(())
}

pub fn pack_into_executable(
    base_exe: &Path,
    engine_dir: &Path,
    output_exe: &Path,
) -> Result<(u64, u64), String> {
    if !all_bundled_files_exist(engine_dir) {
        return Err(format!(
            "Engine directory {} is missing one or more required files: {:?}",
            engine_dir.display(),
            BUNDLED_FILES
        ));
    }

    if let Some(parent) = output_exe.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }

    let temp_name = format!(
        "{}.tmp",
        output_exe
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("DRH-Launcher.exe")
    );
    let temp_output = output_exe.with_file_name(temp_name);
    if temp_output.exists() {
        let _ = fs::remove_file(&temp_output);
    }

    let (payload_len, total_len) = {
        let mut base_file = File::open(base_exe)
            .map_err(|error| format!("Could not open base exe {}: {error}", base_exe.display()))?;
        let base_file_len = base_file
            .metadata()
            .map_err(|error| format!("Could not stat {}: {error}", base_exe.display()))?
            .len();
        let base_len = match read_trailer(&mut base_file)? {
            Some(existing) => existing.payload_offset,
            None => base_file_len,
        };
        base_file
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("Could not rewind base exe: {error}"))?;

        let mut out_file = BufWriter::new(
            File::create(&temp_output)
                .map_err(|error| format!("Could not create {}: {error}", temp_output.display()))?,
        );
        let copied = io::copy(&mut base_file.take(base_len), &mut out_file)
            .map_err(|error| format!("Could not copy base exe bytes: {error}"))?;
        if copied != base_len {
            return Err(format!(
                "Truncated base exe copy: expected {base_len} bytes, wrote {copied}"
            ));
        }

        let hashing = HashingWriter::new(&mut out_file);
        let encoder = zstd::stream::write::Encoder::new(hashing, ZSTD_PACK_LEVEL)
            .map_err(|error| format!("Could not create zstd encoder: {error}"))?;
        let mut builder = tar::Builder::new(encoder);

        for name in BUNDLED_FILES {
            let file_path = engine_dir.join(name);
            builder
                .append_path_with_name(&file_path, name)
                .map_err(|error| {
                    format!("Could not append {} to bundle archive: {error}", file_path.display())
                })?;
        }

        let encoder = builder
            .into_inner()
            .map_err(|error| format!("Could not finish tar archive: {error}"))?;
        let hashing = encoder
            .finish()
            .map_err(|error| format!("Could not finish zstd compression: {error}"))?;
        let (sha256, payload_len) = hashing.finalize();

        out_file
            .write_all(&sha256)
            .and_then(|()| out_file.write_all(&payload_len.to_le_bytes()))
            .and_then(|()| out_file.write_all(TRAILER_MAGIC))
            .and_then(|()| out_file.flush())
            .map_err(|error| format!("Could not write bundle trailer: {error}"))?;

        let total_len = base_len
            .checked_add(payload_len)
            .and_then(|value| value.checked_add(TRAILER_LEN))
            .ok_or_else(|| "Packed executable size overflowed u64".to_string())?;
        (payload_len, total_len)
    };

    if output_exe.exists() {
        fs::remove_file(output_exe).map_err(|error| {
            let _ = fs::remove_file(&temp_output);
            format!("Could not overwrite {}: {error}", output_exe.display())
        })?;
    }
    if let Err(error) = move_file_with_fallback(&temp_output, output_exe) {
        let _ = fs::remove_file(&temp_output);
        return Err(error);
    }

    Ok((payload_len, total_len))
}

fn read_trailer(file: &mut File) -> Result<Option<TrailerInfo>, String> {
    let file_len = file
        .metadata()
        .map_err(|error| format!("Could not read executable metadata: {error}"))?
        .len();
    if file_len < TRAILER_LEN {
        return Ok(None);
    }

    file.seek(SeekFrom::Start(file_len - TRAILER_LEN))
        .map_err(|error| format!("Could not seek to bundle trailer: {error}"))?;
    let mut footer = [0u8; TRAILER_LEN as usize];
    file.read_exact(&mut footer)
        .map_err(|error| format!("Could not read bundle trailer: {error}"))?;

    if &footer[40..48] != TRAILER_MAGIC {
        return Ok(None);
    }

    let mut sha256 = [0u8; 32];
    sha256.copy_from_slice(&footer[0..32]);
    let mut len_bytes = [0u8; 8];
    len_bytes.copy_from_slice(&footer[32..40]);
    let payload_len = u64::from_le_bytes(len_bytes);

    if payload_len == 0 || file_len < TRAILER_LEN + payload_len {
        return Err(format!(
            "Invalid bundled engine trailer payload length: {payload_len}"
        ));
    }

    Ok(Some(TrailerInfo {
        payload_offset: file_len - TRAILER_LEN - payload_len,
        payload_len,
        sha256,
    }))
}

fn verify_payload_sha256(file: &mut File, trailer: &TrailerInfo) -> Result<(), String> {
    file.seek(SeekFrom::Start(trailer.payload_offset))
        .map_err(|error| format!("Could not seek to bundled payload: {error}"))?;
    let mut reader = file.take(trailer.payload_len);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut remaining = trailer.payload_len;

    while remaining > 0 {
        let read_count = reader
            .read(&mut buf)
            .map_err(|error| format!("Could not read bundled payload: {error}"))?;
        if read_count == 0 {
            return Err("Unexpected EOF while verifying bundled engine payload.".to_string());
        }
        hasher.update(&buf[..read_count]);
        remaining = remaining.saturating_sub(read_count as u64);
    }

    let actual: [u8; 32] = hasher.finalize().into();
    if actual != trailer.sha256 {
        return Err(format!(
            "Bundled optimized engine SHA-256 mismatch (expected {}, got {}).",
            hex_lower(&trailer.sha256),
            hex_lower(&actual)
        ));
    }
    Ok(())
}

fn extract_payload_to_temp(
    file: &mut File,
    trailer: &TrailerInfo,
    temp_dir: &Path,
) -> Result<(), String> {
    file.seek(SeekFrom::Start(trailer.payload_offset))
        .map_err(|error| format!("Could not seek to bundled payload: {error}"))?;
    let limited = BufReader::new(file.take(trailer.payload_len));
    let decoder = zstd::stream::read::Decoder::new(limited)
        .map_err(|error| format!("Could not initialize zstd decoder: {error}"))?;
    let mut archive = tar::Archive::new(decoder);

    let entries = archive
        .entries()
        .map_err(|error| format!("Could not read bundled tar entries: {error}"))?;
    for entry_result in entries {
        let mut entry =
            entry_result.map_err(|error| format!("Could not read bundled tar entry: {error}"))?;
        let rel_path = entry
            .path()
            .map_err(|error| format!("Invalid bundled entry path: {error}"))?;

        let mut components = rel_path.components();
        let Some(Component::Normal(file_name)) = components.next() else {
            return Err(format!(
                "Unsafe path in bundled engine archive: {}",
                rel_path.display()
            ));
        };
        if components.next().is_some() {
            return Err(format!(
                "Unexpected nested path in bundled engine archive: {}",
                rel_path.display()
            ));
        }
        if !entry.header().entry_type().is_file() {
            return Err(format!(
                "Unexpected non-file entry in bundled engine archive: {}",
                rel_path.display()
            ));
        }

        let dst = temp_dir.join(file_name);
        let mut out = File::create(&dst)
            .map_err(|error| format!("Could not create {}: {error}", dst.display()))?;
        io::copy(&mut entry, &mut out)
            .map_err(|error| format!("Could not extract {}: {error}", dst.display()))?;
        out.flush()
            .map_err(|error| format!("Could not flush {}: {error}", dst.display()))?;
    }

    Ok(())
}

fn stamp_matches(stamp_path: &Path, expected_hex: &str) -> bool {
    fs::read_to_string(stamp_path)
        .map(|content| content.trim() == expected_hex)
        .unwrap_or(false)
}

fn all_bundled_files_exist(dir: &Path) -> bool {
    BUNDLED_FILES.iter().all(|name| dir.join(name).is_file())
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn move_file_with_fallback(src: &Path, dst: &Path) -> Result<(), String> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(src, dst).map_err(|error| {
                format!(
                    "Could not move {} to {}: {error}",
                    src.display(),
                    dst.display()
                )
            })?;
            let _ = fs::remove_file(src);
            Ok(())
        }
    }
}

fn paths_match(a: &Path, b: &Path) -> bool {
    a == b || canonical_paths_match(a, b)
}

fn canonical_paths_match(a: &Path, b: &Path) -> bool {
    matches!(
        (fs::canonicalize(a), fs::canonicalize(b)),
        (Ok(ca), Ok(cb)) if ca == cb
    )
}

#[cfg(windows)]
fn is_reparse_or_symlink(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_or_symlink(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(windows)]
fn remove_directory_link(link: &Path, _meta: &Metadata) -> Result<(), String> {
    fs::remove_dir(link)
        .map_err(|error| format!("Could not remove old directory link {}: {error}", link.display()))
}

#[cfg(not(windows))]
fn remove_directory_link(link: &Path, meta: &Metadata) -> Result<(), String> {
    if meta.file_type().is_symlink() {
        fs::remove_file(link)
    } else {
        fs::remove_dir(link)
    }
    .map_err(|error| format!("Could not remove old link {}: {error}", link.display()))
}

#[cfg(windows)]
fn create_directory_link(link: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| {
            format!(
                "Could not run mklink /J {} -> {}: {error}",
                link.display(),
                target.display()
            )
        })?;

    if !output.status.success() || !link.is_dir() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "Failed to create directory junction {} -> {}: {} {}",
            link.display(),
            target.display(),
            stdout.trim(),
            stderr.trim()
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn create_directory_link(link: &Path, target: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(|error| {
        format!(
            "Failed to create directory symlink {} -> {}: {error}",
            link.display(),
            target.display()
        )
    })
}

struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    written: u64,
}

impl<W: Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            written: 0,
        }
    }

    fn finalize(mut self) -> ([u8; 32], u64) {
        let _ = self.inner.flush();
        let digest: [u8; 32] = self.hasher.finalize().into();
        (digest, self.written)
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(buf)?;
        if count > 0 {
            self.hasher.update(&buf[..count]);
            self.written = self.written.saturating_add(count as u64);
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "drh_embedded_engine_{name}_{}_{}",
                std::process::id(),
                unique
            ));
            fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            for sub in ASSET_LINK_DIRS {
                let candidate = self.0.join("engine").join(sub);
                if let Ok(meta) = fs::symlink_metadata(&candidate)
                    && is_reparse_or_symlink(&meta)
                {
                    let _ = remove_directory_link(&candidate, &meta);
                }
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_mock_engine(dir: &Path) {
        fs::create_dir_all(dir).expect("create engine dir");
        for (idx, name) in BUNDLED_FILES.iter().enumerate() {
            let content = format!("mock-file-{idx}-{name}-payload-1234567890");
            fs::write(dir.join(name), content).expect("write mock file");
        }
    }

    #[test]
    fn unbundled_executable_returns_none() {
        let temp = TestDir::new("unbundled");
        let exe = temp.path().join("DRH-Launcher.exe");
        let install_dir = temp.path().join("install");
        fs::write(&exe, b"MZ-fake-executable-bytes").expect("write exe");

        let extracted = ensure_extracted_from_executable(&exe, &install_dir).expect("check");
        assert_eq!(extracted, None);
    }

    #[test]
    fn pack_and_extract_roundtrip_verifies_sha256_and_uses_fast_path_stamp() {
        let temp = TestDir::new("roundtrip");
        let base_exe = temp.path().join("base.exe");
        let src_engine = temp.path().join("src_engine");
        let packed_exe = temp.path().join("packed.exe");
        let install_dir = temp.path().join("install");

        fs::write(&base_exe, b"MZ-base-launcher-binary-contents").expect("write base");
        write_mock_engine(&src_engine);

        let (payload_len, total_len) =
            pack_into_executable(&base_exe, &src_engine, &packed_exe).expect("pack");
        assert!(payload_len > 0);
        assert_eq!(
            total_len,
            fs::metadata(&base_exe).expect("meta").len() + payload_len + TRAILER_LEN
        );

        let extracted_exe = ensure_extracted_from_executable(&packed_exe, &install_dir)
            .expect("extract")
            .expect("bundled exe");
        assert_eq!(extracted_exe, bundled_executable_path(&install_dir));
        for name in BUNDLED_FILES {
            let expected = fs::read(src_engine.join(name)).expect("read src");
            let actual = fs::read(engine_dir(&install_dir).join(name)).expect("read dst");
            assert_eq!(actual, expected, "mismatch for {name}");
        }

        let stamp_path = engine_dir(&install_dir).join(STAMP_FILE_NAME);
        assert!(stamp_path.is_file());
        let stamp_before = fs::read_to_string(&stamp_path).expect("read stamp");
        assert_eq!(stamp_before.trim().len(), 64);

        // Corrupt a byte in a file slightly? No — verify fast path skips re-extraction
        // when stamp matches and all files exist.
        fs::write(engine_dir(&install_dir).join("steam_appid.txt"), b"fast").expect("touch");
        let second_pass = ensure_extracted_from_executable(&packed_exe, &install_dir)
            .expect("fast path")
            .expect("bundled exe");
        assert_eq!(second_pass, extracted_exe);
        assert_eq!(
            fs::read(engine_dir(&install_dir).join("steam_appid.txt")).expect("read"),
            b"fast"
        );

        // Re-packing an already-packed executable is idempotent (replaces trailer instead of stacking).
        let repacked_exe = temp.path().join("repacked.exe");
        let (repack_payload, repack_total) =
            pack_into_executable(&packed_exe, &src_engine, &repacked_exe).expect("repack");
        assert_eq!(repack_payload, payload_len);
        assert_eq!(repack_total, total_len);
    }

    #[test]
    fn corrupted_payload_fails_sha256_verification() {
        let temp = TestDir::new("corrupt");
        let base_exe = temp.path().join("base.exe");
        let src_engine = temp.path().join("src_engine");
        let packed_exe = temp.path().join("packed.exe");
        let install_dir = temp.path().join("install");

        fs::write(&base_exe, b"MZ-base-launcher-binary-contents").expect("write base");
        write_mock_engine(&src_engine);
        pack_into_executable(&base_exe, &src_engine, &packed_exe).expect("pack");

        let mut bytes = fs::read(&packed_exe).expect("read packed");
        let flip_idx = bytes.len() - TRAILER_LEN as usize - 2;
        bytes[flip_idx] ^= 0xff;
        fs::write(&packed_exe, bytes).expect("write corrupt");

        let err = ensure_extracted_from_executable(&packed_exe, &install_dir).unwrap_err();
        assert!(err.contains("SHA-256 mismatch"), "unexpected error: {err}");
    }

    #[test]
    fn sync_asset_links_creates_junctions_to_game_dir() {
        let temp = TestDir::new("junctions");
        let game_dir_v1 = temp.path().join("game_v1");
        let game_dir_v2 = temp.path().join("game_v2");
        let eng_dir = temp.path().join("engine");
        fs::create_dir_all(&eng_dir).expect("create eng");
        fs::write(eng_dir.join(STAMP_FILE_NAME), "abc\n").expect("stamp");
        let eng_exe = eng_dir.join("Dungeon Rampage Haxe.exe");
        fs::write(&eng_exe, b"exe").expect("exe");

        for (ver, gd) in [("v1", &game_dir_v1), ("v2", &game_dir_v2)] {
            for sub in ASSET_LINK_DIRS {
                fs::create_dir_all(gd.join(sub)).expect("sub");
            }
            fs::write(gd.join("Resources").join("marker.txt"), ver).expect("marker");
        }

        sync_asset_links_if_needed(&eng_exe, &game_dir_v1).expect("sync v1");
        assert_eq!(
            fs::read_to_string(eng_dir.join("Resources").join("marker.txt")).expect("read v1"),
            "v1"
        );

        // Moving target to v2 updates junction without deleting v1 files.
        sync_asset_links_if_needed(&eng_exe, &game_dir_v2).expect("sync v2");
        assert_eq!(
            fs::read_to_string(eng_dir.join("Resources").join("marker.txt")).expect("read v2"),
            "v2"
        );
        assert_eq!(
            fs::read_to_string(game_dir_v1.join("Resources").join("marker.txt")).expect("v1 intact"),
            "v1"
        );
    }
}
