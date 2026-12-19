use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::atomic_file;
use crate::paths;
use crate::release_manifest::{ManifestFrameRate, ManifestLaunchOptions};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LauncherConfig {
    pub install_dir: Option<PathBuf>,
    /// Unused. Still written for older launchers, which require it and fall
    /// back to the default settings on a file without it.
    pub channel: ReleaseChannel,
    /// Home offers DRH's previews too, when one is newer than the latest
    /// release. Its own field, not a value of `channel` that older launchers
    /// could not read.
    #[serde(default)]
    pub drh_previews: bool,
    #[serde(default = "default_download_cache_limit")]
    pub download_cache_limit: usize,
    pub pre_launch_command: String,
    #[serde(default)]
    pub launch_arguments_mode: LaunchArgumentsMode,
    #[serde(default)]
    pub frame_rate: FrameRatePreference,
    pub game_args: Vec<String>,
    #[serde(default)]
    pub hide_official_ownership_notice: bool,
    /// Steam is started as the launcher opens, when it is not running.
    #[serde(default)]
    pub start_steam_with_launcher: bool,
    /// The player answered Home's offer to turn `start_steam_with_launcher`
    /// on, or did it in Settings: Home does not ask again.
    #[serde(default)]
    pub start_steam_offer_answered: bool,
    /// Hides the launcher window and unloads WebView2 while DRH is running,
    /// then reopens automatically when the game exits.
    #[serde(default = "default_true")]
    pub hide_launcher_while_playing: bool,
    #[serde(default = "default_hide_haxe_iteratee_log_lines")]
    pub hide_haxe_iteratee_log_lines: bool,
    /// The user went past the notice shown before playing with mods.
    #[serde(default)]
    pub mods_disclosure_confirmed: bool,
    #[serde(default)]
    pub mods_sort: ModsSort,
    /// The Catalog leaves out the mods that are installed.
    #[serde(default)]
    pub mods_catalog_hide_installed: bool,
    /// The Installed list leaves out the disabled mods.
    #[serde(default)]
    pub mods_installed_hide_disabled: bool,
    /// Engine performance profile, low-end presets, and optional custom binary.
    #[serde(default)]
    pub performance: PerformanceProfile,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformancePreset {
    #[default]
    Custom,
    UltraLow,
    Balanced,
    HighQuality,
}

impl PerformancePreset {
    pub fn from_ui_index(index: i32) -> Self {
        match index {
            1 => Self::UltraLow,
            2 => Self::Balanced,
            3 => Self::HighQuality,
            _ => Self::Custom,
        }
    }

    pub fn ui_index(self) -> i32 {
        match self {
            Self::Custom => 0,
            Self::UltraLow => 1,
            Self::Balanced => 2,
            Self::HighQuality => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Custom => "Custom",
            Self::UltraLow => "Ultra Low",
            Self::Balanced => "Balanced",
            Self::HighQuality => "High Quality",
        }
    }

    pub fn cli_slug(self) -> &'static str {
        match self {
            Self::Custom => "Custom",
            Self::UltraLow => "UltraLow",
            Self::Balanced => "Balanced",
            Self::HighQuality => "HighQuality",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureQuality {
    #[default]
    High,
    Medium,
    Low,
}

impl TextureQuality {
    pub fn from_ui_index(index: i32) -> Self {
        match index {
            1 => Self::Medium,
            2 => Self::Low,
            _ => Self::High,
        }
    }

    pub fn ui_index(self) -> i32 {
        match self {
            Self::High => 0,
            Self::Medium => 1,
            Self::Low => 2,
        }
    }
}

fn default_render_threads() -> i32 {
    -1
}

fn default_render_scale() -> u8 {
    100
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PerformanceProfile {
    #[serde(default)]
    pub preset: PerformancePreset,
    #[serde(default)]
    pub texture_quality: TextureQuality,
    #[serde(default)]
    pub no_filters: bool,
    #[serde(default)]
    pub low_vfx: bool,
    #[serde(default)]
    pub freeze_bg_anims: bool,
    #[serde(default)]
    pub no_prop_shadows: bool,
    #[serde(default)]
    pub fast_revive_tint: bool,
    /// -1 = Auto (CPU-scaled), 0 = Main thread only, 1..=6 = Worker threads
    #[serde(default = "default_render_threads")]
    pub render_threads: i32,
    #[serde(default)]
    pub custom_binary_path: String,
    #[serde(default)]
    pub prefer_standard_binary: bool,
    /// Half-rate looping animations and coarser tints for ordinary monsters in a crowd.
    #[serde(default)]
    pub crowd_boost: bool,
    /// At most a few dozen damage numbers alive at once, without their glow, in a crowd.
    #[serde(default)]
    pub floater_cap: bool,
    /// The game skips its debug log lines (info, warnings and errors stay).
    #[serde(default = "default_true")]
    pub quiet_logs: bool,
    /// Mouse hover picking at 30 Hz and no duplicate SFX within 45 ms.
    #[serde(default = "default_true")]
    pub light_input: bool,
    /// More garbage collector headroom: rarer collections during fights.
    #[serde(default = "default_true")]
    pub gc_tune: bool,
    /// Hide floating damage numbers dealt by party members in co-op.
    #[serde(default)]
    pub hide_other_damage: bool,
    /// Internal Stage3D backbuffer scale percentage: 100 (Native), 85, or 75.
    #[serde(default = "default_render_scale")]
    pub render_scale: u8,
    /// Removes decorative full-screen effect steps from hero ultimates (TM_DBUSTER_*).
    #[serde(default)]
    pub lighter_ultimates: bool,
    /// Enables lightweight built-in engine frame-time telemetry for Session Analyzer.
    #[serde(default = "default_true")]
    pub perf_telemetry: bool,
    /// Launches DRH with Windows ABOVE_NORMAL_PRIORITY_CLASS to reduce background interference.
    #[serde(default)]
    pub high_priority: bool,
}

fn default_true() -> bool {
    true
}

impl Default for PerformanceProfile {
    fn default() -> Self {
        Self {
            preset: PerformancePreset::Custom,
            texture_quality: TextureQuality::High,
            no_filters: false,
            low_vfx: false,
            freeze_bg_anims: false,
            no_prop_shadows: false,
            fast_revive_tint: false,
            render_threads: default_render_threads(),
            custom_binary_path: String::new(),
            prefer_standard_binary: false,
            crowd_boost: false,
            floater_cap: false,
            quiet_logs: true,
            light_input: true,
            gc_tune: true,
            hide_other_damage: false,
            render_scale: default_render_scale(),
            lighter_ultimates: false,
            perf_telemetry: true,
            high_priority: false,
        }
    }
}

impl PerformanceProfile {
    pub fn render_scale_ui_index(&self) -> i32 {
        match self.render_scale {
            85 => 1,
            75 => 2,
            _ => 0,
        }
    }

    pub fn set_render_scale_from_ui_index(&mut self, index: i32) {
        self.render_scale = match index {
            1 => 85,
            2 => 75,
            _ => 100,
        };
    }

    pub fn activate_bundled_engine_if_applicable(&mut self, bundled_exe: &Path) -> bool {
        if self.prefer_standard_binary {
            return false;
        }
        let current = self.custom_binary_path.trim();
        if current.is_empty() || !crate::game_install::is_game_executable(Path::new(current)) {
            self.custom_binary_path = bundled_exe.display().to_string();
            return true;
        }
        false
    }
    pub fn apply_preset(&mut self, preset: PerformancePreset) {
        self.preset = preset;
        match preset {
            PerformancePreset::UltraLow => {
                self.texture_quality = TextureQuality::High;
                self.no_filters = true;
                self.low_vfx = true;
                self.freeze_bg_anims = true;
                self.no_prop_shadows = true;
                self.fast_revive_tint = true;
                self.render_threads = -1;
                self.crowd_boost = true;
                self.floater_cap = true;
                self.hide_other_damage = true;
                self.lighter_ultimates = true;
            }
            PerformancePreset::Balanced => {
                self.texture_quality = TextureQuality::High;
                self.no_filters = false;
                self.low_vfx = true;
                self.freeze_bg_anims = false;
                self.no_prop_shadows = false;
                self.fast_revive_tint = true;
                self.render_threads = -1;
                self.crowd_boost = false;
                self.floater_cap = true;
                self.hide_other_damage = false;
                self.lighter_ultimates = false;
            }
            PerformancePreset::HighQuality => {
                self.texture_quality = TextureQuality::High;
                self.no_filters = false;
                self.low_vfx = false;
                self.freeze_bg_anims = false;
                self.no_prop_shadows = false;
                self.fast_revive_tint = false;
                self.render_threads = -1;
                self.crowd_boost = false;
                self.floater_cap = false;
                self.hide_other_damage = false;
                self.lighter_ultimates = false;
            }
            PerformancePreset::Custom => {}
        }
    }

    pub fn sync_preset_from_flags(&mut self) {
        if self.render_threads == -1
            && self.texture_quality == TextureQuality::High
            && self.no_filters
            && self.low_vfx
            && self.freeze_bg_anims
            && self.no_prop_shadows
            && self.fast_revive_tint
        {
            self.preset = PerformancePreset::UltraLow;
        } else if self.render_threads == -1
            && self.texture_quality == TextureQuality::High
            && !self.no_filters
            && self.low_vfx
            && !self.freeze_bg_anims
            && !self.no_prop_shadows
            && self.fast_revive_tint
        {
            self.preset = PerformancePreset::Balanced;
        } else if self.render_threads == -1
            && self.texture_quality == TextureQuality::High
            && !self.no_filters
            && !self.low_vfx
            && !self.freeze_bg_anims
            && !self.no_prop_shadows
            && !self.fast_revive_tint
        {
            // Keep HighQuality if user chose it; leave Custom untouched if already Custom
            if self.preset != PerformancePreset::Custom {
                self.preset = PerformancePreset::HighQuality;
            }
        } else {
            self.preset = PerformancePreset::Custom;
        }
    }

    pub fn append_launch_args(&self, args: &mut Vec<String>) {
        match self.texture_quality {
            TextureQuality::High => {}
            TextureQuality::Medium => {
                remove_controlled_argument(args, "--texture-quality");
                args.push("--texture-quality=medium".to_string());
            }
            TextureQuality::Low => {
                remove_controlled_argument(args, "--texture-quality");
                args.push("--texture-quality=low".to_string());
            }
        }
        if self.no_filters {
            remove_controlled_argument(args, "--no-filters");
            args.push("--no-filters".to_string());
        }
        if self.low_vfx {
            remove_controlled_argument(args, "--low-vfx");
            args.push("--low-vfx".to_string());
        }
        if self.freeze_bg_anims {
            remove_controlled_argument(args, "--freeze-bg-anims");
            args.push("--freeze-bg-anims".to_string());
        }
        if self.no_prop_shadows {
            remove_controlled_argument(args, "--no-prop-shadows");
            args.push("--no-prop-shadows".to_string());
        }
        if self.fast_revive_tint {
            remove_controlled_argument(args, "--fast-revive-tint");
            args.push("--fast-revive-tint".to_string());
        }
        for (enabled, flag) in [
            (self.crowd_boost, "--crowd-boost"),
            (self.floater_cap, "--floater-cap"),
            (self.quiet_logs, "--quiet-logs"),
            (self.light_input, "--light-input"),
            (self.gc_tune, "--gc-tune"),
            (self.hide_other_damage, "--hide-other-damage"),
            (self.lighter_ultimates, "--lighter-ultimates"),
            (self.perf_telemetry, "--perf-log"),
            (self.high_priority, "--high-priority"),
        ] {
            if enabled {
                remove_controlled_argument(args, flag);
                args.push(flag.to_string());
            }
        }
        let has_any = self.preset != PerformancePreset::Custom
            || self.texture_quality != TextureQuality::High
            || self.no_filters
            || self.low_vfx
            || self.freeze_bg_anims
            || self.no_prop_shadows
            || self.fast_revive_tint
            || self.render_threads >= 0
            || self.crowd_boost
            || self.floater_cap
            || self.quiet_logs
            || self.light_input
            || self.gc_tune
            || self.hide_other_damage
            || self.render_scale != 100
            || self.lighter_ultimates
            || self.perf_telemetry
            || self.high_priority;
        if has_any {
            remove_controlled_argument(args, "--preset");
            args.push(format!("--preset={}", self.preset.cli_slug()));
        }
        if self.render_scale == 85 {
            remove_controlled_argument(args, "--render-scale");
            args.push("--render-scale=0.85".to_string());
        } else if self.render_scale == 75 {
            remove_controlled_argument(args, "--render-scale");
            args.push("--render-scale=0.75".to_string());
        }
        if self.render_threads >= 0 {
            remove_controlled_argument(args, "--render-threads");
            args.push("--render-threads".to_string());
            args.push(self.render_threads.clamp(0, 6).to_string());
        }
        if self.preset == PerformancePreset::UltraLow {
            for flag in [
                "--want-town-animations",
                "--want-buster-background-fade",
                "--want-zoom",
            ] {
                remove_controlled_argument(args, flag);
                args.push(flag.to_string());
                args.push("false".to_string());
            }
        }
    }
}

/// The sort last chosen for each list of the Mods page, as that page names
/// it here. A text, not an enum: a name another version wrote must not make
/// the file unreadable. Empty or unknown, the list is in its own first sort.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModsSort {
    #[serde(default)]
    pub installed: String,
    #[serde(default)]
    pub catalog: String,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            install_dir: None,
            channel: ReleaseChannel::Stable,
            drh_previews: false,
            download_cache_limit: default_download_cache_limit(),
            pre_launch_command: String::new(),
            launch_arguments_mode: LaunchArgumentsMode::Recommended,
            frame_rate: FrameRatePreference::default(),
            game_args: Vec::new(),
            hide_official_ownership_notice: false,
            start_steam_with_launcher: false,
            start_steam_offer_answered: false,
            hide_launcher_while_playing: true,
            hide_haxe_iteratee_log_lines: default_hide_haxe_iteratee_log_lines(),
            mods_disclosure_confirmed: false,
            mods_sort: ModsSort::default(),
            mods_catalog_hide_installed: false,
            mods_installed_hide_disabled: false,
            performance: PerformanceProfile::default(),
        }
    }
}

pub fn default_download_cache_limit() -> usize {
    3
}

fn default_hide_haxe_iteratee_log_lines() -> bool {
    true
}

impl LauncherConfig {
    pub fn effective_install_dir(&self) -> PathBuf {
        self.install_dir
            .clone()
            .unwrap_or_else(paths::default_install_dir)
    }

    pub fn ensure_install_dir(&mut self) -> PathBuf {
        let install_dir = self.effective_install_dir();
        self.install_dir = Some(install_dir.clone());
        install_dir
    }

    pub fn load_with_diagnostics() -> (Self, Option<String>) {
        let path = paths::config_file();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return (Self::default(), None);
            }
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("Could not read {}: {error}", path.display())),
                );
            }
        };

        match serde_json::from_str(&contents) {
            Ok(config) => (config, None),
            Err(error) => (
                Self::default(),
                Some(format!(
                    "Could not parse {}; using default settings: {error}",
                    path.display()
                )),
            ),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let path = paths::config_file();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let contents = serde_json::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        atomic_file::write(&path, contents.as_bytes())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseChannel {
    Stable,
    Beta,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchArgumentsMode {
    GameDefaults,
    #[default]
    Recommended,
    Custom,
}

impl LaunchArgumentsMode {
    pub fn from_ui_index(index: i32) -> Self {
        match index {
            0 => Self::GameDefaults,
            2 => Self::Custom,
            _ => Self::Recommended,
        }
    }

    pub fn ui_index(self) -> i32 {
        match self {
            Self::GameDefaults => 0,
            Self::Recommended => 1,
            Self::Custom => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameRateMode {
    #[default]
    Auto,
    Preset,
    Custom,
}

impl FrameRateMode {
    pub fn from_ui_index(index: i32) -> Self {
        match index {
            1 => Self::Preset,
            2 => Self::Custom,
            _ => Self::Auto,
        }
    }

    pub fn ui_index(self) -> i32 {
        match self {
            Self::Auto => 0,
            Self::Preset => 1,
            Self::Custom => 2,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct FrameRatePreference {
    #[serde(default)]
    pub mode: FrameRateMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<u32>,
}

impl FrameRatePreference {
    pub fn resolved_argument(&self, definition: &ManifestFrameRate) -> String {
        match self.mode {
            FrameRateMode::Auto => "auto".to_string(),
            FrameRateMode::Preset | FrameRateMode::Custom => self
                .value
                .filter(|value| (definition.custom_min..=definition.custom_max).contains(value))
                .map(|value| value.to_string())
                .unwrap_or_else(|| "auto".to_string()),
        }
    }
}

impl LauncherConfig {
    pub fn effective_game_args(
        &self,
        launch_options: Option<&ManifestLaunchOptions>,
    ) -> Vec<String> {
        let mut args = match self.launch_arguments_mode {
            LaunchArgumentsMode::GameDefaults => self.game_args.clone(),
            LaunchArgumentsMode::Recommended => {
                let mut args = launch_options
                    .map(recommended_launch_option_args)
                    .unwrap_or_default();
                args.extend(self.game_args.clone());
                args
            }
            LaunchArgumentsMode::Custom => self.game_args.clone(),
        };

        if let Some(frame_rate) = launch_options.and_then(|options| options.frame_rate.as_ref()) {
            remove_controlled_argument(&mut args, &frame_rate.flag);
            args.insert(
                0,
                format!(
                    "{}={}",
                    frame_rate.flag,
                    self.frame_rate.resolved_argument(frame_rate)
                ),
            );
        }

        self.performance.append_launch_args(&mut args);

        args
    }
}

fn recommended_launch_option_args(launch_options: &ManifestLaunchOptions) -> Vec<String> {
    launch_options
        .game_arguments
        .iter()
        .flat_map(|argument| match argument.recommended {
            Some(recommended) if recommended != argument.default => {
                vec![argument.flag.clone(), recommended.to_string()]
            }
            _ => Vec::new(),
        })
        .collect()
}

fn remove_controlled_argument(args: &mut Vec<String>, flag: &str) {
    let assignment_prefix = format!("{flag}=");
    let mut index = 0;
    while index < args.len() {
        if args[index].starts_with(&assignment_prefix) {
            args.remove(index);
        } else if args[index] == flag {
            args.remove(index);
            if index < args.len() && !args[index].starts_with("--") {
                args.remove(index);
            }
        } else {
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    /// A default config with the always-on runtime flags off, so tests can compare exact argument lists.
    fn plain_config() -> LauncherConfig {
        let mut config = LauncherConfig::default();
        config.performance.quiet_logs = false;
        config.performance.light_input = false;
        config.performance.gc_tune = false;
        config.performance.perf_telemetry = false;
        config
    }

    use super::*;
    use crate::release_manifest::{ManifestAutoFrameRate, ManifestFrameRate, ManifestGameArgument};

    fn launch_options() -> ManifestLaunchOptions {
        ManifestLaunchOptions {
            frame_rate: Some(ManifestFrameRate {
                flag: "--fps".to_string(),
                auto: ManifestAutoFrameRate {
                    fallback: 120,
                    step: 24,
                    maximum: 240,
                },
                custom_min: 1,
                custom_max: 10_000,
            }),
            frame_rate_in_game: false,
            game_arguments: vec![ManifestGameArgument {
                name: "want-zoom".to_string(),
                flag: "--want-zoom".to_string(),
                default: false,
                recommended: Some(true),
                config_key: None,
                in_game: false,
            }],
        }
    }

    #[test]
    fn keeps_the_mods_sorts_and_reads_a_config_without_them() {
        let mut config = plain_config();
        assert_eq!(config.mods_sort, ModsSort::default());
        config.mods_sort.catalog = "added".to_string();
        let saved = serde_json::to_string(&config).unwrap();
        let read: LauncherConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(read.mods_sort.catalog, "added");
        assert_eq!(read.mods_sort.installed, "");
        assert!(!read.mods_catalog_hide_installed);
        assert!(!read.mods_installed_hide_disabled);

        let mut older: serde_json::Value = serde_json::from_str(&saved).unwrap();
        older.as_object_mut().unwrap().remove("mods_sort");
        let read: LauncherConfig = serde_json::from_value(older).unwrap();
        assert_eq!(read.mods_sort, ModsSort::default());
    }

    #[test]
    fn effective_install_dir_uses_default_when_unset() {
        let config = plain_config();

        assert_eq!(config.effective_install_dir(), paths::default_install_dir());
    }

    #[test]
    fn ensure_install_dir_persists_default_path() {
        let mut config = plain_config();

        let install_dir = config.ensure_install_dir();

        assert_eq!(config.install_dir.as_deref(), Some(install_dir.as_path()));
        assert_eq!(install_dir, paths::default_install_dir());
    }

    #[test]
    fn defaults_to_recommended_launch_arguments_mode() {
        let config = plain_config();

        assert_eq!(
            config.launch_arguments_mode,
            LaunchArgumentsMode::Recommended
        );
        assert_eq!(config.frame_rate, FrameRatePreference::default());
        assert!(config.effective_game_args(None).is_empty());
    }

    #[test]
    fn custom_launch_arguments_use_saved_arguments() {
        let config = LauncherConfig {
            launch_arguments_mode: LaunchArgumentsMode::Custom,
            game_args: vec!["--want-zoom".to_string(), "true".to_string()],
            ..plain_config()
        };

        assert_eq!(
            config.effective_game_args(Some(&launch_options())),
            vec![
                "--fps=auto".to_string(),
                "--want-zoom".to_string(),
                "true".to_string()
            ]
        );
    }

    #[test]
    fn recommended_launch_arguments_can_come_from_release_metadata() {
        let config = plain_config();

        assert_eq!(
            config.effective_game_args(Some(&launch_options())),
            vec![
                "--fps=auto".to_string(),
                "--want-zoom".to_string(),
                "true".to_string()
            ]
        );
    }

    #[test]
    fn non_custom_modes_append_extra_arguments() {
        let config = LauncherConfig {
            game_args: vec!["--debug".to_string()],
            ..plain_config()
        };

        assert_eq!(
            config.effective_game_args(Some(&launch_options())),
            vec![
                "--fps=auto".to_string(),
                "--want-zoom".to_string(),
                "true".to_string(),
                "--debug".to_string()
            ]
        );
    }

    #[test]
    fn game_defaults_keep_extra_arguments_only() {
        let config = LauncherConfig {
            launch_arguments_mode: LaunchArgumentsMode::GameDefaults,
            game_args: vec!["--debug".to_string()],
            ..plain_config()
        };

        assert_eq!(
            config.effective_game_args(Some(&launch_options())),
            vec!["--fps=auto".to_string(), "--debug".to_string()]
        );
    }

    #[test]
    fn explicit_frame_rate_is_preserved_and_owned_by_the_control() {
        let config = LauncherConfig {
            frame_rate: FrameRatePreference {
                mode: FrameRateMode::Custom,
                value: Some(300),
            },
            game_args: vec![
                "--fps".to_string(),
                "60".to_string(),
                "--debug".to_string(),
                "--fps=144".to_string(),
            ],
            ..plain_config()
        };

        assert_eq!(
            config.effective_game_args(Some(&launch_options())),
            vec![
                "--fps=300".to_string(),
                "--want-zoom".to_string(),
                "true".to_string(),
                "--debug".to_string()
            ]
        );
    }

    #[test]
    fn invalid_saved_frame_rate_falls_back_to_auto() {
        let config = LauncherConfig {
            frame_rate: FrameRatePreference {
                mode: FrameRateMode::Custom,
                value: Some(20_000),
            },
            ..plain_config()
        };

        assert_eq!(
            config.effective_game_args(Some(&launch_options()))[0],
            "--fps=auto"
        );
    }

    #[test]
    fn auto_and_explicit_frame_rates_remain_distinct() {
        let options = launch_options();
        let automatic = plain_config();
        let explicit = LauncherConfig {
            frame_rate: FrameRatePreference {
                mode: FrameRateMode::Preset,
                value: Some(120),
            },
            ..plain_config()
        };

        assert_eq!(
            automatic.effective_game_args(Some(&options))[0],
            "--fps=auto"
        );
        assert_eq!(explicit.effective_game_args(Some(&options))[0], "--fps=120");
    }

    #[test]
    fn frame_rate_is_not_passed_to_versions_without_metadata() {
        let config = LauncherConfig {
            frame_rate: FrameRatePreference {
                mode: FrameRateMode::Custom,
                value: Some(300),
            },
            ..plain_config()
        };

        assert!(config.effective_game_args(None).is_empty());
    }

    #[test]
    fn existing_config_without_frame_rate_uses_default() {
        let config: LauncherConfig = serde_json::from_str(
            r#"{
                "install_dir": null,
                "channel": "stable",
                "download_cache_limit": 3,
                "pre_launch_command": "",
                "launch_arguments_mode": "recommended",
                "game_args": []
            }"#,
        )
        .unwrap();

        assert_eq!(config.frame_rate, FrameRatePreference::default());
        assert!(!config.hide_official_ownership_notice);
        assert!(config.hide_haxe_iteratee_log_lines);
    }

    #[test]
    fn explicit_false_keeps_haxe_iteratee_lines_visible() {
        let config: LauncherConfig = serde_json::from_str(
            r#"{
                "install_dir": null,
                "channel": "stable",
                "download_cache_limit": 3,
                "pre_launch_command": "",
                "game_args": [],
                "hide_haxe_iteratee_log_lines": false
            }"#,
        )
        .unwrap();

        assert!(!config.hide_haxe_iteratee_log_lines);
    }

    #[test]
    fn performance_presets_and_flags_apply_cleanly() {
        let mut config = plain_config();
        assert!(config.effective_game_args(None).is_empty());

        config.performance.apply_preset(PerformancePreset::UltraLow);
        let args = config.effective_game_args(None);
        assert!(!args.iter().any(|a| a.starts_with("--texture-quality")));
        assert!(args.contains(&"--no-filters".to_string()));
        assert!(args.contains(&"--low-vfx".to_string()));
        assert!(args.contains(&"--freeze-bg-anims".to_string()));
        assert!(args.contains(&"--no-prop-shadows".to_string()));
        assert!(args.contains(&"--fast-revive-tint".to_string()));
        assert!(args.contains(&"--crowd-boost".to_string()));
        assert!(args.contains(&"--floater-cap".to_string()));
        assert!(!args.contains(&"--quiet-logs".to_string()));
        assert!(!args.contains(&"--light-input".to_string()));
        assert!(!args.contains(&"--gc-tune".to_string()));
        assert!(args.contains(&"--hide-other-damage".to_string()));

        config.performance.apply_preset(PerformancePreset::HighQuality);
        let args = config.effective_game_args(None);
        assert!(!args.contains(&"--crowd-boost".to_string()));
        assert!(!args.contains(&"--floater-cap".to_string()));
        assert!(!args.contains(&"--hide-other-damage".to_string()));
        assert!(!args.contains(&"--quiet-logs".to_string()));
        config.performance.apply_preset(PerformancePreset::UltraLow);

        config.performance.render_threads = 1;
        config.performance.render_scale = 85;
        let args = config.effective_game_args(None);
        assert!(args.windows(2).any(|w| w == ["--render-threads", "1"]));
        assert!(args.contains(&"--render-scale=0.85".to_string()));
        config.performance.set_render_scale_from_ui_index(2);
        assert_eq!(config.performance.render_scale, 75);
        assert!(
            config
                .effective_game_args(None)
                .contains(&"--render-scale=0.75".to_string())
        );

        config.performance.perf_telemetry = true;
        config.performance.high_priority = true;
        config.performance.apply_preset(PerformancePreset::UltraLow);
        let args = config.effective_game_args(None);
        assert!(args.contains(&"--lighter-ultimates".to_string()));
        assert!(args.contains(&"--perf-log".to_string()));
        assert!(args.contains(&"--high-priority".to_string()));
        assert!(args.iter().any(|a| a == "--preset=UltraLow"));
    }

    #[test]
    fn hide_launcher_while_playing_defaults_true_and_round_trips() {
        let mut raw = serde_json::to_value(LauncherConfig::default()).expect("serialize config");
        raw.as_object_mut()
            .expect("config object")
            .remove("hide_launcher_while_playing");
        let parsed: LauncherConfig = serde_json::from_value(raw).expect("deserialize legacy config");
        assert!(parsed.hide_launcher_while_playing);

        let mut disabled = LauncherConfig::default();
        disabled.hide_launcher_while_playing = false;
        let json = serde_json::to_string(&disabled).expect("serialize disabled config");
        let reloaded: LauncherConfig =
            serde_json::from_str(&json).expect("deserialize disabled config");
        assert!(!reloaded.hide_launcher_while_playing);
    }
}
