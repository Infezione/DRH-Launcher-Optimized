use crate::config::PerformancePreset;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HardwareInfo {
    pub cpu_threads: usize,
    pub ram_gb: u32,
    pub gpu_name: String,
    pub vram_mb: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HardwareRecommendation {
    pub preset: PerformancePreset,
    pub threads_hint: &'static str,
    pub texture_hint: &'static str,
    pub recommended_texture_index: i32,
    pub recommended_threads_value: i32,
    pub recommended_render_scale_index: i32,
    pub detected_summary: String,
    pub recommendation_summary: String,
}

pub fn detect_hardware() -> HardwareInfo {
    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let ram_gb = detect_ram_gb();
    let (gpu_name, vram_mb) = detect_primary_gpu();
    HardwareInfo {
        cpu_threads,
        ram_gb,
        gpu_name,
        vram_mb,
    }
}

pub fn recommend(info: &HardwareInfo) -> HardwareRecommendation {
    let is_low_cpu = info.cpu_threads <= 4;
    let is_low_ram = info.ram_gb > 0 && info.ram_gb < 8;
    let is_low_vram = info.vram_mb > 0 && info.vram_mb <= 2048;

    let preset = if is_low_cpu || is_low_ram || is_low_vram {
        PerformancePreset::UltraLow
    } else if info.cpu_threads >= 8
        && (info.ram_gb == 0 || info.ram_gb >= 16)
        && (info.vram_mb == 0 || info.vram_mb >= 6144)
    {
        PerformancePreset::HighQuality
    } else {
        PerformancePreset::Balanced
    };

    let (threads_hint, recommended_threads_value) = if info.cpu_threads <= 4 {
        ("0 (Main)", 0)
    } else {
        ("Auto", -1)
    };

    let (texture_hint, recommended_texture_index) = if info.vram_mb > 0 && info.vram_mb < 2048 {
        ("Medium (2K)", 1)
    } else {
        ("High (4K Native)", 0)
    };

    let gpu_lower = info.gpu_name.to_ascii_lowercase();
    let is_integrated_name = gpu_lower.contains("intel")
        || gpu_lower.contains("uhd")
        || gpu_lower.contains("hd graphics")
        || gpu_lower.contains("iris")
        || gpu_lower.contains("vega 3")
        || gpu_lower.contains("vega 8");
    let recommended_render_scale_index =
        if (info.vram_mb > 0 && info.vram_mb <= 2048) || (is_integrated_name && info.vram_mb <= 4096) {
            1
        } else {
            0
        };

    let mut hw_parts = vec![format!("{} CPU threads", info.cpu_threads)];
    if info.ram_gb > 0 {
        hw_parts.push(format!("{} GB RAM", info.ram_gb));
    }
    if !info.gpu_name.is_empty() {
        if info.vram_mb > 0 {
            let vram_gb = (info.vram_mb as f64) / 1024.0;
            if vram_gb >= 1.0 {
                hw_parts.push(format!("{} ({:.0} GB VRAM)", info.gpu_name, vram_gb));
            } else {
                hw_parts.push(format!("{} ({} MB VRAM)", info.gpu_name, info.vram_mb));
            }
        } else {
            hw_parts.push(info.gpu_name.clone());
        }
    }

    HardwareRecommendation {
        preset,
        threads_hint,
        texture_hint,
        recommended_texture_index,
        recommended_threads_value,
        recommended_render_scale_index,
        detected_summary: format!("Detected PC: {}", hw_parts.join(" · ")),
        recommendation_summary: format!(
            "Recommended for this PC: {} · Render threads: {} · Textures: {}",
            preset.label(),
            threads_hint,
            texture_hint
        ),
    }
}

#[cfg(target_os = "windows")]
fn detect_ram_gb() -> u32 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) != 0 && status.ullTotalPhys > 0 {
            let gb = (status.ullTotalPhys as f64) / (1024.0 * 1024.0 * 1024.0);
            return gb.round().max(1.0) as u32;
        }
    }
    0
}

#[cfg(not(target_os = "windows"))]
fn detect_ram_gb() -> u32 {
    0
}

#[cfg(target_os = "windows")]
fn detect_primary_gpu() -> (String, u64) {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW,
    };

    let mut best_name = String::new();
    let mut best_bytes: u64 = 0;

    for idx in 0..8u32 {
        let subkey = format!(
            "SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{idx:04}\0"
        );
        let subkey_utf16: Vec<u16> = subkey.encode_utf16().collect();
        let mut key: HKEY = null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_utf16.as_ptr(),
                0,
                KEY_READ,
                &mut key,
            )
        };
        if rc != ERROR_SUCCESS || key.is_null() {
            continue;
        }

        let desc = read_reg_string(key, "DriverDesc").unwrap_or_default();
        if !desc.is_empty() && !desc.contains("Microsoft Basic Display") {
            let mem_bytes = read_reg_u64(key, "HardwareInformation.qwMemorySize")
                .or_else(|| read_reg_u64(key, "HardwareInformation.MemorySize"))
                .unwrap_or(0);
            if best_name.is_empty() || mem_bytes > best_bytes {
                best_name = desc;
                best_bytes = mem_bytes;
            }
        }

        unsafe {
            RegCloseKey(key);
        }
    }

    (best_name, best_bytes / (1024 * 1024))
}

#[cfg(target_os = "windows")]
fn read_reg_string(key: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{REG_SZ, RegQueryValueExW};

    let mut value_name: Vec<u16> = name.encode_utf16().collect();
    value_name.push(0);
    let mut reg_type: u32 = 0;
    let mut buf_len: u32 = 512;
    let mut buf = vec![0u8; buf_len as usize];
    let rc = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut buf_len,
        )
    };
    if rc != ERROR_SUCCESS || reg_type != REG_SZ || buf_len < 2 {
        return None;
    }
    let words_len = (buf_len as usize / 2).min(buf.len() / 2);
    let words: Vec<u16> = buf[..words_len * 2]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let s = String::from_utf16_lossy(&words).trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(target_os = "windows")]
fn read_reg_u64(key: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Option<u64> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{REG_BINARY, REG_DWORD, REG_QWORD, RegQueryValueExW};

    let mut value_name: Vec<u16> = name.encode_utf16().collect();
    value_name.push(0);
    let mut reg_type: u32 = 0;
    let mut buf = [0u8; 8];
    let mut buf_len: u32 = buf.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut buf_len,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    if (reg_type == REG_QWORD || reg_type == REG_BINARY) && buf_len == 8 {
        return Some(u64::from_le_bytes(buf));
    }
    if (reg_type == REG_DWORD || reg_type == REG_BINARY) && buf_len == 4 {
        return Some(u64::from(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])));
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn detect_primary_gpu() -> (String, u64) {
    (String::new(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommends_ultra_low_for_laptop_with_4_threads_or_2gb_vram() {
        let low_laptop = HardwareInfo {
            cpu_threads: 4,
            ram_gb: 8,
            gpu_name: "Intel UHD Graphics".to_string(),
            vram_mb: 2048,
        };
        let rec = recommend(&low_laptop);
        assert_eq!(rec.preset, PerformancePreset::UltraLow);
        assert_eq!(rec.threads_hint, "0 (Main)");
        assert_eq!(rec.texture_hint, "High (4K Native)");
        assert_eq!(rec.recommended_texture_index, 0);
        assert_eq!(rec.recommended_threads_value, 0);
        assert_eq!(rec.recommended_render_scale_index, 1);
    }

    #[test]
    fn recommends_2k_only_below_2gb_vram() {
        let legacy_gpu = HardwareInfo {
            cpu_threads: 4,
            ram_gb: 8,
            gpu_name: "Old 1GB GPU".to_string(),
            vram_mb: 1024,
        };
        let rec = recommend(&legacy_gpu);
        assert_eq!(rec.preset, PerformancePreset::UltraLow);
        assert_eq!(rec.texture_hint, "Medium (2K)");
        assert_eq!(rec.recommended_texture_index, 1);
        assert_eq!(rec.recommended_render_scale_index, 1);
    }

    #[test]
    fn recommends_balanced_for_midrange_pc() {
        let mid_pc = HardwareInfo {
            cpu_threads: 6,
            ram_gb: 16,
            gpu_name: "NVIDIA GeForce GTX 1650".to_string(),
            vram_mb: 4096,
        };
        let rec = recommend(&mid_pc);
        assert_eq!(rec.preset, PerformancePreset::Balanced);
        assert_eq!(rec.threads_hint, "Auto");
        assert_eq!(rec.texture_hint, "High (4K Native)");
        assert_eq!(rec.recommended_texture_index, 0);
        assert_eq!(rec.recommended_threads_value, -1);
        assert_eq!(rec.recommended_render_scale_index, 0);
    }

    #[test]
    fn recommends_high_quality_for_strong_desktop() {
        let strong_pc = HardwareInfo {
            cpu_threads: 12,
            ram_gb: 16,
            gpu_name: "NVIDIA GeForce RTX 3060 Ti".to_string(),
            vram_mb: 8192,
        };
        let rec = recommend(&strong_pc);
        assert_eq!(rec.preset, PerformancePreset::HighQuality);
        assert_eq!(rec.threads_hint, "Auto");
        assert_eq!(rec.texture_hint, "High (4K Native)");
        assert_eq!(rec.recommended_texture_index, 0);
        assert_eq!(rec.recommended_threads_value, -1);
        assert_eq!(rec.recommended_render_scale_index, 0);
    }
}
