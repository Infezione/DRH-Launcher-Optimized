use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::{game_logs, paths};

pub const HEALTH_CLEAN: i32 = 0;
pub const HEALTH_NOTICE: i32 = 1;
pub const HEALTH_CRASH: i32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct PerfSample {
    pub elapsed_s: f64,
    pub avg_fps: f64,
    pub low1_fps: f64,
    pub worst_ms: u32,
    pub hitches_50: u32,
    pub hitches_small: u32,
    pub heap_mb: u32,
    pub family: Option<String>,
    pub raw_zone: String,
    pub upload_ms: u32,
    pub gc_ms: u32,
    pub logic_hitches: u32,
    pub render_hitches: u32,
    pub gc_hitches: u32,
    pub is_native: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartPoint {
    pub minute: f64,
    pub avg_fps: f64,
    pub low1_fps: f64,
    pub hitches: u32,
    pub worst_ms: u32,
    pub zone: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionSummary {
    pub title: String,
    pub duration_label: String,
    pub dungeons: String,
    pub settings: String,
    pub upload_gc: String,
    pub spike_causes: String,
    pub dungeon_families: Vec<String>,
    pub samples: usize,
    pub total_sec: f64,
    pub dungeon_samples: usize,
    pub avg_fps: f64,
    pub low1_fps: f64,
    pub worst_avg_ms: f64,
    pub worst_peak_ms: u32,
    pub hitches_50_per_min: f64,
    pub hitches_small_per_min: f64,
    pub heap_peak_mb: u32,
    pub mod_total_ms: f64,
    pub mod_top_summary: String,
    pub health: String,
    pub health_level: i32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionColumn {
    pub title: String,
    pub duration: String,
    pub dungeons: String,
    pub settings: String,
    pub upload_gc: String,
    pub spike_causes: String,
    pub avg_fps: String,
    pub low1_fps: String,
    pub worst_ms: String,
    pub hitches_50: String,
    pub hitches_small: String,
    pub heap_peak: String,
    pub mod_total: String,
    pub mod_breakdown: String,
    pub health: String,
    pub health_level: i32,
    pub has_telemetry: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ComparisonDelta {
    pub settings_diff: String,
    pub avg_fps: String,
    pub avg_fps_state: i32,
    pub low1_fps: String,
    pub low1_fps_state: i32,
    pub worst_ms: String,
    pub worst_ms_state: i32,
    pub hitches_50: String,
    pub hitches_50_state: i32,
    pub hitches_small: String,
    pub hitches_small_state: i32,
    pub heap_peak: String,
    pub heap_peak_state: i32,
    pub mod_impact: String,
    pub mod_impact_state: i32,
}

#[derive(Clone, Debug)]
pub struct SessionCatalogEntry {
    pub id: usize,
    pub local_time: String,
    pub title: String,
    pub duration_short: String,
    pub dungeons_compact: String,
    pub dungeons_search: String,
    pub settings: String,
    pub dungeon_families: Vec<String>,
    pub avg_fps_short: String,
    pub has_telemetry: bool,
    pub has_dungeon_samples: bool,
    pub health: String,
    pub health_level: i32,
    pub samples: Vec<PerfSample>,
    pub mod_total_ms: f64,
    pub mod_top_summary: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionComparison {
    pub old_id: usize,
    pub new_id: usize,
    pub old: SessionColumn,
    pub new: SessionColumn,
    pub delta: ComparisonDelta,
    pub verdict_text: String,
    pub verdict_state: i32,
    pub different_maps: bool,
    pub markdown_report: String,
    pub old_chart: Vec<ChartPoint>,
    pub new_chart: Vec<ChartPoint>,
}

#[derive(Clone, Debug, Default)]
struct PerfStats {
    samples: usize,
    dungeon_samples: usize,
    total_sec: f64,
    dungeon_sec: f64,
    avg_fps_weighted_sum: f64,
    low1_fps_weighted_sum: f64,
    worst_ms_weighted_sum: f64,
    worst_ms_max: u32,
    hitches_50_sum: u64,
    hitches_small_sum: u64,
    heap_peak_mb: u32,
    upload_ms_sum: u64,
    gc_ms_sum: u64,
    logic_hitches_sum: u64,
    render_hitches_sum: u64,
    gc_hitches_sum: u64,
    has_native: bool,
    families: Vec<String>,
    saw_town: bool,
}

impl PerfStats {
    fn push(&mut self, sample: &PerfSample) {
        let w = sample.elapsed_s.max(1.0);
        self.samples += 1;
        self.total_sec += w;
        self.avg_fps_weighted_sum += sample.avg_fps * w;
        self.low1_fps_weighted_sum += sample.low1_fps * w;
        self.worst_ms_weighted_sum += f64::from(sample.worst_ms) * w;
        self.worst_ms_max = self.worst_ms_max.max(sample.worst_ms);
        self.hitches_50_sum += u64::from(sample.hitches_50);
        self.hitches_small_sum += u64::from(sample.hitches_small);
        self.heap_peak_mb = self.heap_peak_mb.max(sample.heap_mb);
        self.upload_ms_sum += u64::from(sample.upload_ms);
        self.gc_ms_sum += u64::from(sample.gc_ms);
        self.logic_hitches_sum += u64::from(sample.logic_hitches);
        self.render_hitches_sum += u64::from(sample.render_hitches);
        self.gc_hitches_sum += u64::from(sample.gc_hitches);
        if sample.is_native {
            self.has_native = true;
        }
        match &sample.family {
            Some(fam) => {
                self.dungeon_samples += 1;
                self.dungeon_sec += w;
                if !self.families.contains(fam) {
                    self.families.push(fam.clone());
                }
            }
            None => {
                self.saw_town = true;
            }
        }
    }

    fn avg_fps(&self) -> f64 {
        self.avg_fps_weighted_sum / self.total_sec.max(1.0)
    }

    fn low1_fps(&self) -> f64 {
        self.low1_fps_weighted_sum / self.total_sec.max(1.0)
    }

    fn mean_worst_ms(&self) -> f64 {
        self.worst_ms_weighted_sum / self.total_sec.max(1.0)
    }

    fn hitches_per_min(&self) -> f64 {
        let mins = (self.total_sec / 60.0).max(1.0 / 60.0);
        (self.hitches_50_sum as f64) / mins
    }

    fn small_hitches_per_min(&self) -> f64 {
        let mins = (self.total_sec / 60.0).max(1.0 / 60.0);
        (self.hitches_small_sum as f64) / mins
    }

    fn upload_ms_per_min(&self) -> f64 {
        let mins = (self.total_sec / 60.0).max(1.0 / 60.0);
        (self.upload_ms_sum as f64) / mins
    }

    fn gc_ms_per_min(&self) -> f64 {
        let mins = (self.total_sec / 60.0).max(1.0 / 60.0);
        (self.gc_ms_sum as f64) / mins
    }
}

pub fn format_duration_sec(sec: f64) -> String {
    let total = sec.round().max(0.0) as u64;
    if total < 60 {
        return format!("{total}s");
    }
    let mins = total / 60;
    let rem = total % 60;
    if mins >= 10 || rem == 0 {
        format!("{mins} min")
    } else {
        format!("{mins}m {rem:02}s")
    }
}

pub fn load_dungeon_names(install_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let game_dir = paths::game_dir(install_dir);
    let candidates = [
        game_dir.join("Resources/Locale/GameMasterLocale.default.json"),
        game_dir.join("Resources/Locale/GameMasterLocale.override.json"),
        install_dir.join("Resources/Locale/GameMasterLocale.default.json"),
        install_dir.join("Resources/Locale/GameMasterLocale.override.json"),
        install_dir.join("current/Resources/Locale/GameMasterLocale.default.json"),
        install_dir.join("current/Resources/Locale/GameMasterLocale.override.json"),
    ];

    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(entries) = json
            .get("strings")
            .and_then(|s| s.get("DUNGEON_NAME"))
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        for (key, value) in entries {
            if let Some(name) = value.as_str() {
                let cleaned = name.trim();
                if !cleaned.is_empty() {
                    map.insert(key.to_ascii_uppercase(), cleaned.to_string());
                }
            }
        }
    }

    map
}

pub fn load_catalog(install_dir: &Path) -> Vec<SessionCatalogEntry> {
    let Ok(entries) = game_logs::list(install_dir) else {
        return Vec::new();
    };
    let dungeon_names = load_dungeon_names(install_dir);

    entries
        .into_iter()
        .enumerate()
        .map(|(id, entry)| build_catalog_entry(id, &entry, &dungeon_names))
        .collect()
}

pub fn default_pair_ids(catalog: &[SessionCatalogEntry]) -> (usize, usize) {
    if catalog.is_empty() {
        return (0, 0);
    }
    let with_telemetry: Vec<usize> = catalog
        .iter()
        .filter(|e| e.has_telemetry)
        .map(|e| e.id)
        .collect();
    if with_telemetry.len() >= 2 {
        return (with_telemetry[1], with_telemetry[0]);
    }
    if with_telemetry.len() == 1 {
        let only = with_telemetry[0];
        let old = if catalog.len() > 1 && only == 0 { 1 } else { only };
        return (old, only);
    }
    if catalog.len() >= 2 {
        (1, 0)
    } else {
        (0, 0)
    }
}

pub fn available_dungeon_filters(
    catalog: &[SessionCatalogEntry],
    old_id: usize,
    new_id: usize,
) -> Vec<String> {
    let old_entry = catalog.iter().find(|e| e.id == old_id);
    let new_entry = catalog.iter().find(|e| e.id == new_id);

    let mut options = vec!["All Dungeons".to_string()];
    let mut seen = HashSet::new();

    if let (Some(old), Some(new)) = (old_entry, new_entry) {
        // Common dungeons first so apples-to-apples comparisons are top of list.
        for fam in &new.dungeon_families {
            if old.dungeon_families.contains(fam) && seen.insert(fam.clone()) {
                options.push(fam.clone());
            }
        }
        for fam in &new.dungeon_families {
            if seen.insert(fam.clone()) {
                options.push(fam.clone());
            }
        }
        for fam in &old.dungeon_families {
            if seen.insert(fam.clone()) {
                options.push(fam.clone());
            }
        }
    }

    options
}

pub fn build_comparison(
    catalog: &[SessionCatalogEntry],
    old_id: usize,
    new_id: usize,
    dungeon_only: bool,
    dungeon_filter: Option<&str>,
) -> SessionComparison {
    let Some(old_entry) = catalog.iter().find(|e| e.id == old_id).or_else(|| catalog.first())
    else {
        return SessionComparison {
            old: empty_column("Old Session", "No sessions recorded yet", HEALTH_CLEAN),
            new: empty_column("New Session", "Play a session to record FPS telemetry", HEALTH_CLEAN),
            verdict_text: "No game session logs found yet.".to_string(),
            verdict_state: 0,
            ..SessionComparison::default()
        };
    };

    let new_entry = catalog
        .iter()
        .find(|e| e.id == new_id)
        .unwrap_or(old_entry);

    let old_summary = aggregate_entry_summary(old_entry, dungeon_only, dungeon_filter);
    let new_summary = aggregate_entry_summary(new_entry, dungeon_only, dungeon_filter);

    let mut cmp = compare_summaries(
        old_entry.id,
        new_entry.id,
        &old_summary,
        &new_summary,
        dungeon_filter,
    );
    cmp.old_chart = build_chart_points(old_entry, dungeon_only, dungeon_filter);
    cmp.new_chart = build_chart_points(new_entry, dungeon_only, dungeon_filter);
    cmp
}

fn build_chart_points(
    entry: &SessionCatalogEntry,
    dungeon_only: bool,
    dungeon_filter: Option<&str>,
) -> Vec<ChartPoint> {
    let mut raw = Vec::new();
    let mut cum_sec = 0.0;
    for sample in &entry.samples {
        if let Some(target_fam) = dungeon_filter {
            if sample.family.as_deref() != Some(target_fam) {
                continue;
            }
        } else if dungeon_only && sample.family.is_none() {
            continue;
        }
        cum_sec += sample.elapsed_s.max(1.0);
        raw.push(ChartPoint {
            minute: cum_sec / 60.0,
            avg_fps: sample.avg_fps,
            low1_fps: sample.low1_fps,
            hitches: sample.hitches_50,
            worst_ms: sample.worst_ms,
            zone: sample.family.clone().unwrap_or_else(|| {
                if sample.raw_zone.is_empty() {
                    "Town".to_string()
                } else {
                    humanize_zone_key(&sample.raw_zone)
                }
            }),
        });
    }
    const MAX_POINTS: usize = 80;
    if raw.len() <= MAX_POINTS {
        return raw;
    }
    let step = raw.len() as f64 / MAX_POINTS as f64;
    let mut out = Vec::with_capacity(MAX_POINTS);
    for i in 0..MAX_POINTS {
        let idx = ((i as f64) * step).floor() as usize;
        let idx = idx.min(raw.len() - 1);
        out.push(raw[idx].clone());
    }
    out
}

fn aggregate_entry_summary(
    entry: &SessionCatalogEntry,
    dungeon_only: bool,
    dungeon_filter: Option<&str>,
) -> SessionSummary {
    let mut stats = PerfStats::default();
    for sample in &entry.samples {
        if let Some(target_fam) = dungeon_filter {
            if sample.family.as_deref() != Some(target_fam) {
                continue;
            }
        } else if dungeon_only && sample.family.is_none() {
            continue;
        }
        stats.push(sample);
    }

    let duration_label = if let Some(target_fam) = dungeon_filter {
        if stats.samples > 0 {
            format!("{} ({target_fam})", format_duration_sec(stats.total_sec))
        } else {
            format!("0s ({target_fam})")
        }
    } else if stats.samples > 0 {
        if dungeon_only {
            format!("{} combat", format_duration_sec(stats.total_sec))
        } else if stats.dungeon_samples > 0 {
            format!(
                "{} ({} dungeon)",
                format_duration_sec(stats.total_sec),
                format_duration_sec(stats.dungeon_sec)
            )
        } else {
            format!("{} telemetry", format_duration_sec(stats.total_sec))
        }
    } else if entry.has_telemetry && dungeon_only {
        "Town only (0 dungeon min)".to_string()
    } else {
        "Under 1 min".to_string()
    };

    let dungeons = if let Some(target_fam) = dungeon_filter {
        if stats.samples > 0 {
            target_fam.to_string()
        } else {
            format!("Not played ({target_fam})")
        }
    } else if !stats.families.is_empty() {
        format_dungeon_summary(&stats.families, 3)
    } else if stats.saw_town {
        "Town only".to_string()
    } else if entry.samples.is_empty() {
        "No telemetry".to_string()
    } else {
        "Town only".to_string()
    };

    let upload_gc = if stats.upload_ms_sum > 0 || stats.gc_ms_sum > 0 || stats.has_native {
        format!(
            "Upload {:.0} ms/m · GC {:.0} ms/m",
            stats.upload_ms_per_min(),
            stats.gc_ms_per_min()
        )
    } else {
        "—".to_string()
    };
    let spike_total = stats.logic_hitches_sum + stats.render_hitches_sum + stats.gc_hitches_sum;
    let spike_causes = if spike_total > 0 {
        format!(
            "Logic {} · Render/Present {} · Auto-GC {}",
            stats.logic_hitches_sum, stats.render_hitches_sum, stats.gc_hitches_sum
        )
    } else {
        "—".to_string()
    };

    SessionSummary {
        title: entry.local_time.clone(),
        duration_label,
        dungeons,
        settings: entry.settings.clone(),
        upload_gc,
        spike_causes,
        dungeon_families: stats.families.clone(),
        samples: stats.samples,
        total_sec: stats.total_sec,
        dungeon_samples: stats.dungeon_samples,
        avg_fps: stats.avg_fps(),
        low1_fps: stats.low1_fps(),
        worst_avg_ms: stats.mean_worst_ms(),
        worst_peak_ms: stats.worst_ms_max,
        hitches_50_per_min: stats.hitches_per_min(),
        hitches_small_per_min: stats.small_hitches_per_min(),
        heap_peak_mb: stats.heap_peak_mb,
        mod_total_ms: entry.mod_total_ms,
        mod_top_summary: entry.mod_top_summary.clone(),
        health: entry.health.clone(),
        health_level: entry.health_level,
    }
}

fn build_catalog_entry(
    id: usize,
    entry: &game_logs::GameSessionEntry,
    dungeon_names: &HashMap<String, String>,
) -> SessionCatalogEntry {
    let local_time = utc_title_to_local_label(&entry.title);
    match game_logs::read(&entry.path) {
        Ok(text) => {
            let samples = parse_perf_samples(&text, dungeon_names);
            let settings = parse_session_settings(&text);
            let (mod_total_ms, mod_top_summary) = parse_mod_perf_stats(&text);
            let (health, health_level) = analyze_health(&text);

            let mut dungeon_families = Vec::new();
            let mut saw_town = false;
            let mut fps_weighted = 0.0;
            let mut total_sec = 0.0;
            for sample in &samples {
                let w = sample.elapsed_s.max(1.0);
                fps_weighted += sample.avg_fps * w;
                total_sec += w;
                match &sample.family {
                    Some(fam) => {
                        if !dungeon_families.contains(fam) {
                            dungeon_families.push(fam.clone());
                        }
                    }
                    None => saw_town = true,
                }
            }

            let has_telemetry = !samples.is_empty();
            let has_dungeon_samples = !dungeon_families.is_empty();
            let dungeons_compact = if has_dungeon_samples {
                format_dungeon_summary(&dungeon_families, 3)
            } else if saw_town {
                "Town only".to_string()
            } else {
                "No dungeon data".to_string()
            };
            let dungeons_search = dungeon_families.join(", ");
            let duration_short = if has_telemetry {
                format_duration_sec(total_sec)
            } else {
                "<1 min".to_string()
            };
            let avg_fps_short = if has_telemetry {
                format!("{:.0} FPS", fps_weighted / total_sec.max(1.0))
            } else {
                "No FPS".to_string()
            };

            SessionCatalogEntry {
                id,
                local_time,
                title: entry.title.clone(),
                duration_short,
                dungeons_compact,
                dungeons_search,
                settings,
                dungeon_families,
                avg_fps_short,
                has_telemetry,
                has_dungeon_samples,
                health,
                health_level,
                samples,
                mod_total_ms,
                mod_top_summary,
            }
        }
        Err(error) => SessionCatalogEntry {
            id,
            local_time,
            title: entry.title.clone(),
            duration_short: "Err".to_string(),
            dungeons_compact: "Unreadable log".to_string(),
            dungeons_search: String::new(),
            settings: "Standard / Default".to_string(),
            dungeon_families: Vec::new(),
            avg_fps_short: "—".to_string(),
            has_telemetry: false,
            has_dungeon_samples: false,
            health: format!("Could not read log: {error}"),
            health_level: HEALTH_CRASH,
            samples: Vec::new(),
            mod_total_ms: 0.0,
            mod_top_summary: String::new(),
        },
    }
}

pub fn compare_summaries(
    old_id: usize,
    new_id: usize,
    old: &SessionSummary,
    new: &SessionSummary,
    dungeon_filter: Option<&str>,
) -> SessionComparison {
    let delta = compute_delta(old, new);
    let (verdict_text, verdict_state) = build_verdict(old, new);
    let different_maps = compute_different_maps(old, new, dungeon_filter);
    let markdown_report = build_markdown_report(old, new, &delta, different_maps);

    SessionComparison {
        old_id,
        new_id,
        old: summary_to_column(old),
        new: summary_to_column(new),
        delta,
        verdict_text,
        verdict_state,
        different_maps,
        markdown_report,
        old_chart: Vec::new(),
        new_chart: Vec::new(),
    }
}

fn empty_column(title: &str, health: &str, health_level: i32) -> SessionColumn {
    SessionColumn {
        title: title.to_string(),
        duration: "No telemetry".to_string(),
        dungeons: "—".to_string(),
        settings: "—".to_string(),
        upload_gc: "—".to_string(),
        spike_causes: "—".to_string(),
        avg_fps: "—".to_string(),
        low1_fps: "—".to_string(),
        worst_ms: "—".to_string(),
        hitches_50: "—".to_string(),
        hitches_small: "—".to_string(),
        heap_peak: "—".to_string(),
        mod_total: "—".to_string(),
        mod_breakdown: String::new(),
        health: health.to_string(),
        health_level,
        has_telemetry: false,
    }
}

fn summary_to_column(summary: &SessionSummary) -> SessionColumn {
    let mod_total = if summary.mod_total_ms > 0.0 {
        format!("{:.2} ms/f", summary.mod_total_ms)
    } else {
        "—".to_string()
    };

    if summary.samples == 0 {
        return SessionColumn {
            title: summary.title.clone(),
            duration: summary.duration_label.clone(),
            dungeons: summary.dungeons.clone(),
            settings: summary.settings.clone(),
            upload_gc: summary.upload_gc.clone(),
            spike_causes: summary.spike_causes.clone(),
            avg_fps: "—".to_string(),
            low1_fps: "—".to_string(),
            worst_ms: "—".to_string(),
            hitches_50: "—".to_string(),
            hitches_small: "—".to_string(),
            heap_peak: "—".to_string(),
            mod_total,
            mod_breakdown: summary.mod_top_summary.clone(),
            health: summary.health.clone(),
            health_level: summary.health_level,
            has_telemetry: false,
        };
    }

    SessionColumn {
        title: summary.title.clone(),
        duration: summary.duration_label.clone(),
        dungeons: summary.dungeons.clone(),
        settings: summary.settings.clone(),
        upload_gc: summary.upload_gc.clone(),
        spike_causes: summary.spike_causes.clone(),
        avg_fps: format!("{:.1} FPS", summary.avg_fps),
        low1_fps: format!("{:.1} FPS", summary.low1_fps),
        worst_ms: format!("{:.0} ms ({} peak)", summary.worst_avg_ms, summary.worst_peak_ms),
        hitches_50: format!("{:.1} / min", summary.hitches_50_per_min),
        hitches_small: format!("{:.1} / min", summary.hitches_small_per_min),
        heap_peak: if summary.heap_peak_mb > 0 {
            format!("{} MB", summary.heap_peak_mb)
        } else {
            "—".to_string()
        },
        mod_total,
        mod_breakdown: summary.mod_top_summary.clone(),
        health: summary.health.clone(),
        health_level: summary.health_level,
        has_telemetry: true,
    }
}

fn build_verdict(old: &SessionSummary, new: &SessionSummary) -> (String, i32) {
    if old.samples == 0 || new.samples == 0 {
        return (
            "Select two sessions (or clear the map filter) to compare FPS & hitch deltas."
                .to_string(),
            0,
        );
    }

    let fps_pct = if old.avg_fps > 0.1 {
        (new.avg_fps - old.avg_fps) / old.avg_fps * 100.0
    } else {
        0.0
    };
    let low_pct = if old.low1_fps > 0.1 {
        (new.low1_fps - old.low1_fps) / old.low1_fps * 100.0
    } else {
        0.0
    };
    let hitch_part = if old.hitches_50_per_min > 0.05 {
        let hitch_pct = (new.hitches_50_per_min - old.hitches_50_per_min)
            / old.hitches_50_per_min
            * 100.0;
        format!("{:+.0}% hitches", hitch_pct)
    } else {
        format!("{:.1} hitches/min", new.hitches_50_per_min)
    };

    let state = if fps_pct >= 2.0 || low_pct >= 5.0 {
        1
    } else if fps_pct <= -5.0 && low_pct <= -5.0 {
        -1
    } else {
        0
    };

    let prefix = match state {
        1 => "New faster",
        -1 => "New slower",
        _ => "Similar pace",
    };

    (
        format!(
            "{prefix}: {:+.1}% Avg FPS · {:+.1}% 1% Low · {hitch_part}",
            fps_pct, low_pct
        ),
        state,
    )
}

fn compute_different_maps(
    old: &SessionSummary,
    new: &SessionSummary,
    dungeon_filter: Option<&str>,
) -> bool {
    if dungeon_filter.is_some() || old.samples == 0 || new.samples == 0 {
        return false;
    }
    if old.dungeon_families.is_empty() || new.dungeon_families.is_empty() {
        return false;
    }
    let old_set: HashSet<&String> = old.dungeon_families.iter().collect();
    let new_set: HashSet<&String> = new.dungeon_families.iter().collect();
    old_set != new_set
}

fn build_markdown_report(
    old: &SessionSummary,
    new: &SessionSummary,
    delta: &ComparisonDelta,
    different_maps: bool,
) -> String {
    let mut lines = vec![
        format!("**DRH Session Comparison: {} vs {}**", old.title, new.title),
        format!("- Maps: **{}** -> **{}**", old.dungeons, new.dungeons),
        format!("- Settings: `{}` -> `{}`", old.settings, new.settings),
    ];
    if different_maps {
        lines.push("- _Note: different dungeons compared._".to_string());
    }
    if old.samples > 0 && new.samples > 0 {
        lines.push(format!(
            "- Avg FPS: `{:.1}` -> `{:.1}` ({})",
            old.avg_fps, new.avg_fps, delta.avg_fps
        ));
        lines.push(format!(
            "- 1% Low FPS: `{:.1}` -> `{:.1}` ({})",
            old.low1_fps, new.low1_fps, delta.low1_fps
        ));
        lines.push(format!(
            "- Worst Frame: `{:.0} ms ({} ms peak)` -> `{:.0} ms ({} ms peak)` ({})",
            old.worst_avg_ms, old.worst_peak_ms, new.worst_avg_ms, new.worst_peak_ms, delta.worst_ms
        ));
        lines.push(format!(
            "- Hitches >50 ms/min: `{:.1}` -> `{:.1}` ({})",
            old.hitches_50_per_min, new.hitches_50_per_min, delta.hitches_50
        ));
        lines.push(format!(
            "- Micro-Hitches 20-50 ms/min: `{:.1}` -> `{:.1}` ({})",
            old.hitches_small_per_min, new.hitches_small_per_min, delta.hitches_small
        ));
        if old.heap_peak_mb > 0 && new.heap_peak_mb > 0 {
            lines.push(format!(
                "- Peak Heap RAM: `{} MB` -> `{} MB` ({})",
                old.heap_peak_mb, new.heap_peak_mb, delta.heap_peak
            ));
        }
        if new.upload_gc != "—" && !new.upload_gc.is_empty() {
            lines.push(format!(
                "- Upload / GC: `{}` -> `{}`",
                old.upload_gc, new.upload_gc
            ));
        }
        if new.spike_causes != "—" && !new.spike_causes.is_empty() {
            lines.push(format!(
                "- Spike Causes (>50 ms): `{}` -> `{}`",
                old.spike_causes, new.spike_causes
            ));
        }
        if new.mod_total_ms > 0.0 {
            let breakdown = if new.mod_top_summary.is_empty() {
                String::new()
            } else {
                format!(" ({})", new.mod_top_summary)
            };
            lines.push(format!(
                "- Mod CPU Impact (New): `{:.2} ms/f`{breakdown}",
                new.mod_total_ms
            ));
        }
    }
    lines.push(format!("- Health (New): {}", new.health));
    lines.join("\n")
}

fn compute_delta(old: &SessionSummary, new: &SessionSummary) -> ComparisonDelta {
    if old.samples == 0 || new.samples == 0 {
        return ComparisonDelta::default();
    }

    let (avg_fps, avg_fps_state) = format_higher_better_delta(old.avg_fps, new.avg_fps, "FPS", 1);
    let (low1_fps, low1_fps_state) =
        format_higher_better_delta(old.low1_fps, new.low1_fps, "FPS", 1);
    let (worst_ms, worst_ms_state) =
        format_lower_better_delta(old.worst_avg_ms, new.worst_avg_ms, "ms", 0);
    let (hitches_50, hitches_50_state) =
        format_lower_better_delta(old.hitches_50_per_min, new.hitches_50_per_min, "/m", 1);
    let (hitches_small, hitches_small_state) =
        format_lower_better_delta(old.hitches_small_per_min, new.hitches_small_per_min, "/m", 1);
    let (heap_peak, heap_peak_state) = if old.heap_peak_mb > 0 && new.heap_peak_mb > 0 {
        format_lower_better_delta(
            f64::from(old.heap_peak_mb),
            f64::from(new.heap_peak_mb),
            "MB",
            0,
        )
    } else {
        ("—".to_string(), 0)
    };
    let (mod_impact, mod_impact_state) = if old.mod_total_ms > 0.0 && new.mod_total_ms > 0.0 {
        format_lower_better_delta(old.mod_total_ms, new.mod_total_ms, "ms/f", 2)
    } else {
        ("—".to_string(), 0)
    };

    ComparisonDelta {
        settings_diff: compute_settings_diff(&old.settings, &new.settings),
        avg_fps,
        avg_fps_state,
        low1_fps,
        low1_fps_state,
        worst_ms,
        worst_ms_state,
        hitches_50,
        hitches_50_state,
        hitches_small,
        hitches_small_state,
        heap_peak,
        heap_peak_state,
        mod_impact,
        mod_impact_state,
    }
}

pub fn compute_settings_diff(old: &str, new: &str) -> String {
    let old_trimmed = old.trim();
    let new_trimmed = new.trim();
    if old_trimmed == new_trimmed {
        return "Same".to_string();
    }
    let old_parts: Vec<&str> = old_trimmed
        .split(" · ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let new_parts: Vec<&str> = new_trimmed
        .split(" · ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut diffs: Vec<String> = Vec::new();
    for p in &new_parts {
        if !old_parts.contains(p) {
            diffs.push(format!("+{p}"));
        }
    }
    for p in &old_parts {
        if !new_parts.contains(p) {
            diffs.push(format!("-{p}"));
        }
    }
    if diffs.is_empty() {
        return "Changed".to_string();
    }
    if diffs.len() > 4 {
        let extra = diffs.len() - 4;
        format!("{} +{extra}", diffs[..4].join(" · "))
    } else {
        diffs.join(" · ")
    }
}

fn format_higher_better_delta(
    old_val: f64,
    new_val: f64,
    unit: &str,
    decimals: usize,
) -> (String, i32) {
    let diff = new_val - old_val;
    let pct_str = if old_val.abs() > 0.01 {
        format!(" ({:+.1}%)", diff / old_val * 100.0)
    } else {
        String::new()
    };
    let text = format!("{diff:+.prec$} {unit}{pct_str}", prec = decimals);
    let state = if diff > 0.05 {
        1
    } else if diff < -0.05 {
        -1
    } else {
        0
    };
    (text, state)
}

fn format_lower_better_delta(
    old_val: f64,
    new_val: f64,
    unit: &str,
    decimals: usize,
) -> (String, i32) {
    let diff = new_val - old_val;
    let pct_str = if old_val.abs() > 0.01 {
        format!(" ({:+.1}%)", diff / old_val * 100.0)
    } else {
        String::new()
    };
    let text = format!("{diff:+.prec$} {unit}{pct_str}", prec = decimals);
    let state = if diff < -0.05 {
        1
    } else if diff > 0.05 {
        -1
    } else {
        0
    };
    (text, state)
}

fn parse_perf_samples(text: &str, dungeon_names: &HashMap<String, String>) -> Vec<PerfSample> {
    let mut out = Vec::new();
    for line in text.lines() {
        let is_native = line.contains("engine_perf:");
        if !is_native && !line.contains("mod game_booster: perf:") {
            continue;
        }
        let elapsed_s = extract_number_before(line, " s,")
            .map(|v| v.clamp(1.0, 3600.0))
            .unwrap_or(60.0);
        let Some(avg_fps) = extract_number_before(line, " fps avg") else {
            continue;
        };
        let Some(low1_fps) = extract_number_between(line, "1% low ", " fps") else {
            continue;
        };
        let worst_ms = extract_number_between(line, "worst ", " ms")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let hitches_50 = extract_number_before(line, " hitches >50 ms")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let hitches_small = extract_number_before(line, " small hitches 20-50 ms")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let heap_mb = extract_number_before(line, " MB heap")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let upload_ms = extract_number_between(line, "upload ", " ms")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let gc_ms = extract_number_between(line, "gc ", " ms")
            .map(|value| value.round().max(0.0) as u32)
            .unwrap_or(0);
        let (logic_hitches, render_hitches, gc_hitches) = parse_spike_counts(line);
        let raw_zone = extract_zone_token(line).unwrap_or_default();
        let family = if raw_zone.is_empty()
            || raw_zone == "TOWN"
            || raw_zone == "TOWN_SCREEN"
            || raw_zone == "UNKNOWN"
        {
            None
        } else {
            Some(dungeon_family_name(&raw_zone, dungeon_names))
        };
        out.push(PerfSample {
            elapsed_s,
            avg_fps,
            low1_fps,
            worst_ms,
            hitches_50,
            hitches_small,
            heap_mb,
            family,
            raw_zone,
            upload_ms,
            gc_ms,
            logic_hitches,
            render_hitches,
            gc_hitches,
            is_native,
        });
    }
    out
}

fn parse_spike_counts(line: &str) -> (u32, u32, u32) {
    let Some(idx) = line.find("spikes ") else {
        return (0, 0, 0);
    };
    let rest = &line[idx + "spikes ".len()..];
    let segment = rest.split(',').next().unwrap_or(rest);
    let mut logic = 0u32;
    let mut render = 0u32;
    let mut gc = 0u32;
    for tok in segment.split_whitespace() {
        if let Some(v) = tok.strip_prefix("logic=").and_then(|s| s.parse::<u32>().ok()) {
            logic = v;
        } else if let Some(v) = tok.strip_prefix("render=").and_then(|s| s.parse::<u32>().ok()) {
            render = v;
        } else if let Some(v) = tok.strip_prefix("gc=").and_then(|s| s.parse::<u32>().ok()) {
            gc = v;
        }
    }
    (logic, render, gc)
}

/// Summarizes launcher/engine performance settings for a session from its log header or `PerfOptions active:` line.
/// Deliberately excludes mod lists.
pub fn parse_session_settings(text: &str) -> String {
    let perf_line = text
        .lines()
        .find_map(|line| line.split("PerfOptions active:").nth(1))
        .map(str::trim);
    let command_line = text
        .lines()
        .find_map(|line| line.strip_prefix("Command:"))
        .map(str::trim);

    let mut preset = String::new();
    let mut tex_quality = String::new();
    let mut render_scale = String::new();
    let mut threads = String::new();
    let mut flags: Vec<&'static str> = Vec::new();
    let mut push_flag = |flag: &'static str| {
        if !flags.contains(&flag) {
            flags.push(flag);
        }
    };

    if let Some(perf) = perf_line {
        for part in perf.split(',') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "preset" if !val.is_empty() => {
                    preset = normalize_preset_name(val);
                }
                "textureQuality" => match val.to_ascii_lowercase().as_str() {
                    "medium" => tex_quality = "Tex 2K".to_string(),
                    "low" => tex_quality = "Tex 1K".to_string(),
                    "high" => tex_quality = "Tex 4K".to_string(),
                    _ => {}
                },
                "renderScale" => {
                    if let Ok(scale) = val.parse::<f64>()
                        && scale < 0.99
                    {
                        render_scale = format!("Scale {}%", (scale * 100.0).round() as u32);
                    }
                }
                "renderThreads" => {
                    if let Ok(t) = val.parse::<i32>() {
                        threads = if t < 0 {
                            "Threads Auto".to_string()
                        } else if t == 0 {
                            "0T (Main)".to_string()
                        } else {
                            format!("{t}T")
                        };
                    }
                }
                "noFilters" if val == "true" => push_flag("NoFilters"),
                "lowVfx" if val == "true" => push_flag("LowVFX"),
                "lighterUltimates" if val == "true" => push_flag("LighterUlt"),
                "freezeBgAnims" if val == "true" => push_flag("FreezeBG"),
                "noPropShadows" if val == "true" => push_flag("NoShadows"),
                "fastReviveTint" if val == "true" => push_flag("FastRevive"),
                "crowdBoost" if val == "true" => push_flag("CrowdBoost"),
                "floaterCap" if val == "true" => push_flag("FloaterCap"),
                "hideOtherDamage" if val == "true" => push_flag("HideOtherDmg"),
                "lightInput" if val == "true" => push_flag("LightInput"),
                "gcTune" if val == "true" => push_flag("GCTune"),
                "highPriority" if val == "true" => push_flag("HighPrio"),
                _ => {}
            }
        }
    }

    if let Some(cmd) = command_line {
        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        let mut i = 0;
        while i < tokens.len() {
            let tok = tokens[i];
            if preset.is_empty()
                && let Some(val) = tok.strip_prefix("--preset=")
            {
                preset = normalize_preset_name(val);
            } else if tex_quality.is_empty()
                && let Some(val) = tok.strip_prefix("--texture-quality=")
            {
                match val.to_ascii_lowercase().as_str() {
                    "medium" => tex_quality = "Tex 2K".to_string(),
                    "low" => tex_quality = "Tex 1K".to_string(),
                    "high" => tex_quality = "Tex 4K".to_string(),
                    _ => {}
                }
            } else if render_scale.is_empty()
                && let Some(val) = tok.strip_prefix("--render-scale=")
                && let Ok(scale) = val.parse::<f64>()
                && scale < 0.99
            {
                render_scale = format!("Scale {}%", (scale * 100.0).round() as u32);
            } else if threads.is_empty()
                && tok == "--render-threads"
                && i + 1 < tokens.len()
                && let Ok(t) = tokens[i + 1].parse::<i32>()
            {
                threads = if t == 0 {
                    "0T (Main)".to_string()
                } else {
                    format!("{t}T")
                };
                i += 1;
            } else if threads.is_empty()
                && let Some(val) = tok.strip_prefix("--render-threads=")
                && let Ok(t) = val.parse::<i32>()
            {
                threads = if t == 0 {
                    "0T (Main)".to_string()
                } else {
                    format!("{t}T")
                };
            } else {
                match tok {
                    "--no-filters" => push_flag("NoFilters"),
                    "--low-vfx" => push_flag("LowVFX"),
                    "--lighter-ultimates" => push_flag("LighterUlt"),
                    "--freeze-bg-anims" => push_flag("FreezeBG"),
                    "--no-prop-shadows" => push_flag("NoShadows"),
                    "--fast-revive-tint" => push_flag("FastRevive"),
                    "--crowd-boost" => push_flag("CrowdBoost"),
                    "--floater-cap" => push_flag("FloaterCap"),
                    "--hide-other-damage" => push_flag("HideOtherDmg"),
                    "--light-input" => push_flag("LightInput"),
                    "--gc-tune" => push_flag("GCTune"),
                    "--high-priority" => push_flag("HighPrio"),
                    _ => {}
                }
            }
            i += 1;
        }
    }

    let mut parts: Vec<String> = Vec::new();
    if !preset.is_empty() {
        parts.push(preset);
    }
    if !tex_quality.is_empty() {
        parts.push(tex_quality);
    }
    if !render_scale.is_empty() {
        parts.push(render_scale);
    }
    if !threads.is_empty() {
        parts.push(threads);
    }
    for flag in flags {
        parts.push(flag.to_string());
    }
    if parts.is_empty() {
        "Standard / Default".to_string()
    } else {
        parts.join(" · ")
    }
}

fn normalize_preset_name(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().replace(['_', ' '], "").as_str() {
        "ultralow" => "Ultra Low".to_string(),
        "balanced" => "Balanced".to_string(),
        "highquality" => "High Quality".to_string(),
        "custom" => "Custom".to_string(),
        _ => raw.trim().to_string(),
    }
}

fn parse_mod_perf_stats(text: &str) -> (f64, String) {
    let mut samples: usize = 0;
    let mut total_sum: f64 = 0.0;
    let mut per_mod_sum: HashMap<String, f64> = HashMap::new();

    for line in text.lines() {
        let Some(idx) = line.find("mod_perf:") else {
            continue;
        };
        let rest = &line[idx + "mod_perf:".len()..];
        let mut parsed_any = false;
        for part in rest.split(',') {
            let trimmed = part.trim();
            if let Some(val_str) = trimmed.strip_prefix("total ").and_then(|s| s.strip_suffix(" ms/f"))
                && let Ok(val) = val_str.trim().parse::<f64>()
            {
                total_sum += val;
                parsed_any = true;
                continue;
            }
            if let Some(body) = trimmed.strip_suffix(" ms/f")
                && let Some((name, val_str)) = body.rsplit_once(' ')
            {
                let mod_name = name.trim();
                if !mod_name.is_empty()
                    && mod_name != "total"
                    && let Ok(val) = val_str.trim().parse::<f64>()
                {
                    *per_mod_sum.entry(mod_name.to_string()).or_insert(0.0) += val;
                    parsed_any = true;
                }
            }
        }
        if parsed_any {
            samples += 1;
        }
    }

    if samples == 0 {
        return (0.0, String::new());
    }

    let denom = samples as f64;
    let avg_total = total_sum / denom;
    let mut ranked: Vec<(String, f64)> = per_mod_sum
        .into_iter()
        .map(|(k, v)| (k, v / denom))
        .filter(|(_, v)| *v >= 0.01)
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let top: Vec<String> = ranked
        .into_iter()
        .take(4)
        .map(|(k, v)| format!("{k} {v:.2} ms"))
        .collect();

    (avg_total, top.join(" · "))
}

fn extract_zone_token(line: &str) -> Option<String> {
    let tail = line.rsplit(", ").next()?.trim();
    if tail.is_empty()
        || tail.contains("fps booster")
        || tail.contains("MB heap")
        || tail.contains("loading")
        || tail.contains("hitches")
        || tail.contains("worst")
        || tail.contains("fps")
        || tail.starts_with("upload ")
        || tail.starts_with("gc ")
        || tail.starts_with("spikes ")
        || tail.contains(')')
    {
        return None;
    }

    let zone = if let Some((prefix, maybe_floor)) = tail.rsplit_once(' ') {
        if maybe_floor.chars().all(|ch| ch.is_ascii_digit()) {
            prefix.trim()
        } else {
            tail
        }
    } else {
        tail
    };

    if zone.is_empty()
        || !zone
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    Some(zone.to_ascii_uppercase())
}

pub fn dungeon_family_name(raw_zone: &str, dungeon_names: &HashMap<String, String>) -> String {
    let upper = raw_zone.to_ascii_uppercase();
    let is_ii = upper.ends_with("_II");

    let resolved = if let Some(found) = dungeon_names.get(&upper) {
        found.clone()
    } else if is_ii {
        let base = upper.trim_end_matches("_II");
        dungeon_names
            .get(base)
            .cloned()
            .unwrap_or_else(|| humanize_zone_key(base))
    } else {
        humanize_zone_key(&upper)
    };

    let base_family = strip_floor_suffix(&resolved);
    if is_ii && !base_family.ends_with(" II") {
        format!("{base_family} II")
    } else {
        base_family
    }
}

fn strip_floor_suffix(name: &str) -> String {
    let mut s = name.trim().to_string();
    let preserve_ii = s.ends_with(" II");
    if preserve_ii {
        s = s.trim_end_matches(" II").trim().to_string();
    }

    loop {
        let before = s.clone();
        if let Some((prefix, tail)) = s.rsplit_once(' ') {
            let tail_trim = tail.trim();
            let is_stage_digits = !tail_trim.is_empty()
                && tail_trim
                    .chars()
                    .all(|ch| ch.is_ascii_digit() || ch == '-');
            let is_boss = tail_trim.eq_ignore_ascii_case("boss");
            let is_wing_letter = tail_trim.len() == 1
                && matches!(tail_trim.as_bytes()[0], b'A' | b'B' | b'C' | b'D');
            if !prefix.trim().is_empty() && (is_stage_digits || is_boss || is_wing_letter) {
                s = prefix.trim().to_string();
            }
        }
        if s == before {
            break;
        }
    }

    if preserve_ii && !s.is_empty() && !s.ends_with(" II") {
        format!("{s} II")
    } else {
        s
    }
}

pub fn format_dungeon_summary(families: &[String], max_shown: usize) -> String {
    if families.is_empty() {
        return "Town only".to_string();
    }
    if families.len() <= max_shown {
        families.join(", ")
    } else {
        let head = families[..max_shown].join(", ");
        let extra = families.len() - max_shown;
        format!("{head} +{extra}")
    }
}

fn humanize_zone_key(key: &str) -> String {
    key.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    format!(
                        "{}{}",
                        first.to_ascii_uppercase(),
                        chars.as_str().to_ascii_lowercase()
                    )
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn utc_title_to_local_label(title: &str) -> String {
    let Some((year, month, day, hour, minute, second)) = parse_utc_timestamp_fields(title) else {
        return title.to_string();
    };

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

        let utc = SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDayOfWeek: 0,
            wDay: day,
            wHour: hour,
            wMinute: minute,
            wSecond: second,
            wMilliseconds: 0,
        };
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
        if ok != 0 {
            return format!(
                "{:02}/{:02} {:02}:{:02}",
                local.wDay, local.wMonth, local.wHour, local.wMinute
            );
        }
    }

    let _ = second;
    format!("{day:02}/{month:02} {hour:02}:{minute:02} UTC")
}

fn parse_utc_timestamp_fields(text: &str) -> Option<(u16, u16, u16, u16, u16, u16)> {
    let trimmed = text.trim().trim_end_matches("UTC").trim_end_matches('Z').trim();
    let mut parts = trimmed.split(['-', ' ', ':']);
    let year: u16 = parts.next()?.parse().ok()?;
    let month: u16 = parts.next()?.parse().ok()?;
    let day: u16 = parts.next()?.parse().ok()?;
    let hour: u16 = parts.next()?.parse().ok()?;
    let minute: u16 = parts.next()?.parse().ok()?;
    let second: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Some((year, month, day, hour, minute, second))
}

fn extract_number_before(line: &str, marker: &str) -> Option<f64> {
    let idx = line.find(marker)?;
    let prefix = line[..idx].trim_end();
    let token = prefix.rsplit([' ', '\t', ',']).next()?;
    token.parse::<f64>().ok()
}

fn extract_number_between(line: &str, start_marker: &str, end_marker: &str) -> Option<f64> {
    let start = line.find(start_marker)? + start_marker.len();
    let rest = &line[start..];
    let end = rest.find(end_marker)?;
    rest[..end].trim().parse::<f64>().ok()
}

fn analyze_health(text: &str) -> (String, i32) {
    let uncaught_lines: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("UncaughtError"))
        .collect();
    let uncaught = uncaught_lines.len();

    let exit_line = text
        .lines()
        .rev()
        .find(|line| line.starts_with("Result:"))
        .unwrap_or("");
    let code = exit_line
        .split("exit code:")
        .nth(1)
        .map(str::trim)
        .unwrap_or("");
    let code_lower = code.to_ascii_lowercase();

    let hard_crash = exit_line.contains("0xcfffffff")
        || matches!(
            code_lower.as_str(),
            "0xc0000005" | "0xc0000409" | "0xc0000374" | "0xc00000fd" | "0x80000003"
        );

    if hard_crash {
        let culprit = find_last_culprit_hint(text);
        let detail = match culprit {
            Some(hint) => format!("Crash / Hang ({code}) near: {hint}"),
            None => format!("Crash / Hang ({code})"),
        };
        return (detail, HEALTH_CRASH);
    }

    if uncaught > 0 {
        let mod_hint = find_mod_near_uncaught(text);
        let detail = match mod_hint {
            Some(mod_name) => {
                format!("No crash · Mod notice: {mod_name} ({uncaught}x)")
            }
            None => {
                format!("No crash · {uncaught} non-fatal script notice(s)")
            }
        };
        return (detail, HEALTH_NOTICE);
    }

    if !code.is_empty() && code != "0" {
        return (
            format!("No crash · Closed manually ({code})"),
            HEALTH_NOTICE,
        );
    }

    ("OK · No crash or errors".to_string(), HEALTH_CLEAN)
}

fn find_last_culprit_hint(text: &str) -> Option<String> {
    for line in text.lines().rev() {
        if let Some(idx) = line.find("SwfAssetLoader:") {
            let part = line[idx..].trim();
            return Some(part.to_string());
        }
        if let Some(mod_name) = extract_mod_name(line)
            && !mod_name.eq_ignore_ascii_case("online_tracker")
        {
            return Some(format!("mod {mod_name}"));
        }
    }
    None
}

fn find_mod_near_uncaught(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if line.contains("UncaughtError") {
            let start = idx.saturating_sub(5);
            for prev in lines[start..idx].iter().rev() {
                if let Some(mod_name) = extract_mod_name(prev) {
                    return Some(mod_name);
                }
            }
        }
    }
    None
}

fn extract_mod_name(line: &str) -> Option<String> {
    let marker = " mod ";
    let idx = line.find(marker)?;
    let rest = &line[idx + marker.len()..];
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_catalog_entry(
        id: usize,
        title: &str,
        log: &str,
        names: &HashMap<String, String>,
    ) -> SessionCatalogEntry {
        let samples = parse_perf_samples(log, names);
        let settings = parse_session_settings(log);
        let (mod_total_ms, mod_top_summary) = parse_mod_perf_stats(log);
        let (health, health_level) = analyze_health(log);
        let mut dungeon_families = Vec::new();
        for s in &samples {
            if let Some(fam) = &s.family
                && !dungeon_families.contains(fam)
            {
                dungeon_families.push(fam.clone());
            }
        }
        SessionCatalogEntry {
            id,
            local_time: title.to_string(),
            title: title.to_string(),
            duration_short: format_duration_sec(
                samples.iter().map(|s| s.elapsed_s.max(1.0)).sum(),
            ),
            dungeons_compact: format_dungeon_summary(&dungeon_families, 3),
            dungeons_search: dungeon_families.join(", "),
            settings,
            dungeon_families,
            avg_fps_short: "300 FPS".to_string(),
            has_telemetry: !samples.is_empty(),
            has_dungeon_samples: true,
            health,
            health_level,
            samples,
            mod_total_ms,
            mod_top_summary,
        }
    }

    #[test]
    fn groups_dungeon_floors_and_limits_summary_length() {
        let mut names = HashMap::new();
        names.insert("CATACOMBS_1".to_string(), "Dark Barrows 1-1 ".to_string());
        names.insert("CATACOMBS_9".to_string(), "Dark Barrows 2-5 ".to_string());
        names.insert("CATACOMBS_BOSS_2".to_string(), "Dark Barrows Boss".to_string());
        names.insert("VILLAGE_GRINDER".to_string(), "Battleheim".to_string());
        names.insert("VILLAGE_GRINDER_II".to_string(), "Battleheim".to_string());
        names.insert("ICE_CAVES_5".to_string(), "Icewater Caverns 2-2".to_string());
        names.insert("ARENA_BOSS".to_string(), "Knight Fortress Boss".to_string());
        names.insert("DINO_3".to_string(), "Cretaceous Park 1-3".to_string());

        assert_eq!(dungeon_family_name("CATACOMBS_1", &names), "Dark Barrows");
        assert_eq!(dungeon_family_name("CATACOMBS_9", &names), "Dark Barrows");
        assert_eq!(dungeon_family_name("CATACOMBS_BOSS_2", &names), "Dark Barrows");
        assert_eq!(dungeon_family_name("VILLAGE_GRINDER_II", &names), "Battleheim II");
        assert_eq!(dungeon_family_name("ICE_CAVES_5", &names), "Icewater Caverns");
        assert_eq!(dungeon_family_name("ARENA_BOSS", &names), "Knight Fortress");

        let many = vec![
            "Icewater Caverns".to_string(),
            "Dark Barrows".to_string(),
            "Knight Fortress".to_string(),
            "Battleheim II".to_string(),
            "Cretaceous Park".to_string(),
        ];
        assert_eq!(
            format_dungeon_summary(&many, 3),
            "Icewater Caverns, Dark Barrows, Knight Fortress +2"
        );
    }

    #[test]
    fn non_fatal_mod_uncaught_errors_stay_notice_not_crash() {
        let mut log = String::new();
        for _ in 0..14 {
            log.push_str("[INFO] [t] mod online_tracker: polling\n");
            log.push_str("[ERROR] [t] UncaughtError: Null Function\n");
        }
        log.push_str("Result: Exited with status: exit code: 0\n");

        let (health, level) = analyze_health(&log);
        assert_eq!(level, HEALTH_NOTICE);
        assert!(health.contains("No crash"));
        assert!(health.contains("online_tracker (14x)"));
    }

    #[test]
    fn detects_real_hang_or_crash_as_health_crash() {
        let log = "\
[INFO] [t] SwfAssetLoader: using preprocessed library without raw SWF: ./Resources/Art2D/UI/db_UI_settings.swf
Result: Exited with status: exit code: 0xcfffffff
";
        let (health, level) = analyze_health(log);
        assert_eq!(level, HEALTH_CRASH);
        assert!(health.contains("Crash / Hang (0xcfffffff)"));
        assert!(health.contains("db_UI_settings.swf"));
    }

    #[test]
    fn filters_comparison_per_single_dungeon_family() {
        let mut names = HashMap::new();
        names.insert("VILLAGE_GRINDER_II".to_string(), "Battleheim".to_string());
        names.insert("ICE_CAVES_5".to_string(), "Icewater Caverns 2-2".to_string());

        let old_log = "\
[INFO] [t1] mod game_booster: perf: 60 s, cpu 150% of a core, main loop 48% busy, 150.0 fps avg, 1% low 30.0 fps, worst 320 ms, 12 hitches >50 ms, 40 small hitches 20-50 ms, 1800 MB heap, VILLAGE_GRINDER_II 2
[INFO] [t2] mod game_booster: perf: 60 s, cpu 120% of a core, main loop 35% busy, 450.0 fps avg, 1% low 200.0 fps, worst 20 ms, 0 hitches >50 ms, 2 small hitches 20-50 ms, 2100 MB heap, TOWN
";
        let new_log = "\
[INFO] [t1] mod game_booster: perf: 60 s, cpu 140% of a core, main loop 40% busy, 280.0 fps avg, 1% low 75.0 fps, worst 140 ms, 2 hitches >50 ms, 12 small hitches 20-50 ms, 650 MB heap, VILLAGE_GRINDER_II 1
[INFO] [t2] mod game_booster: perf: 60 s, cpu 140% of a core, main loop 40% busy, 400.0 fps avg, 1% low 120.0 fps, worst 60 ms, 0 hitches >50 ms, 4 small hitches 20-50 ms, 640 MB heap, ICE_CAVES_5 2
[INFO] [t3] mod_perf: 60 s, total 0.40 ms/f, weapon_rater 0.25 ms/f, gate_compass 0.10 ms/f
";

        let catalog = vec![
            sample_catalog_entry(0, "New", new_log, &names),
            sample_catalog_entry(1, "Old", old_log, &names),
        ];

        let filters = available_dungeon_filters(&catalog, 1, 0);
        assert_eq!(filters[0], "All Dungeons");
        assert_eq!(filters[1], "Battleheim II");
        assert_eq!(filters[2], "Icewater Caverns");

        let cmp = build_comparison(&catalog, 1, 0, false, Some("Battleheim II"));
        assert!(!cmp.different_maps);
        assert_eq!(cmp.old.avg_fps, "150.0 FPS");
        assert_eq!(cmp.new.avg_fps, "280.0 FPS");
        assert_eq!(cmp.verdict_state, 1);
        assert_eq!(cmp.new.mod_total, "0.40 ms/f");
        assert!(cmp.new.mod_breakdown.contains("weapon_rater 0.25 ms"));
    }

    #[test]
    fn parses_native_engine_perf_and_settings_without_listing_mods() {
        let mut names = HashMap::new();
        names.insert("CATACOMBS_1".to_string(), "Dark Barrows 1-1".to_string());

        let log = "\
Command: \"Dungeon Rampage Haxe.exe\" --mods-dir mods --preset=Ultra Low --no-filters --lighter-ultimates --high-priority
[INFO] [t0] PerfOptions active: textureQuality=medium, noFilters=true, lowVfx=true, freezeBgAnims=false, noPropShadows=false, fastReviveTint=true, renderThreads=-1, crowdBoost=true, floaterCap=true, quietLogs=true, lightInput=true, gcTune=true, hideOtherDamage=false, renderScale=0.85, preset=Ultra Low, lighterUltimates=true, perfLog=true, highPriority=true
[INFO] [t1] engine_perf: 60 s, cpu 135% of a core, main loop 39% busy, 295.4 fps avg, 1% low 142.2 fps, worst 38 ms, 0 hitches >50 ms, 3 small hitches 20-50 ms, 710 MB heap, loading 2 s (0 long frames), upload 4 ms, gc 0 ms, CATACOMBS_1 1
[INFO] [t2] mod gate_compass: active
[INFO] [t2] mod weapon_rater: active
";

        let samples = parse_perf_samples(log, &names);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].avg_fps, 295.4);
        assert_eq!(samples[0].low1_fps, 142.2);
        assert_eq!(samples[0].worst_ms, 38);
        assert_eq!(samples[0].heap_mb, 710);
        assert_eq!(samples[0].upload_ms, 4);
        assert_eq!(samples[0].family.as_deref(), Some("Dark Barrows"));

        let settings = parse_session_settings(log);
        assert!(settings.contains("Ultra Low"));
        assert!(settings.contains("Tex 2K"));
        assert!(settings.contains("Scale 85%"));
        assert!(settings.contains("LighterUlt"));
        assert!(settings.contains("HighPrio"));
        assert!(!settings.contains("gate_compass"));
        assert!(!settings.contains("weapon_rater"));
    }

    #[test]
    fn weights_short_flush_windows_parses_spikes_and_diffs_settings() {
        let mut names = HashMap::new();
        names.insert("ICE_CAVES_5".to_string(), "Icewater Caverns 2-2".to_string());

        let log = "\
[INFO] [t1] engine_perf: 60 s, cpu 100% of a core, main loop 40% busy, 150.0 fps avg, 1% low 30.0 fps, worst 200 ms, 6 hitches >50 ms, 12 small hitches 20-50 ms, 700 MB heap, loading 0 s (0 long frames), upload 80 ms, gc 0 ms, spikes logic=1 render=4 gc=1, ICE_CAVES_5 1
[INFO] [t2] engine_perf: 6 s, cpu 100% of a core, main loop 40% busy, 260.0 fps avg, 1% low 80.0 fps, worst 40 ms, 0 hitches >50 ms, 2 small hitches 20-50 ms, 710 MB heap, loading 0 s (0 long frames), upload 10 ms, gc 0 ms, spikes logic=0 render=0 gc=0, ICE_CAVES_5 1
";
        let entry = sample_catalog_entry(0, "Test", log, &names);
        assert_eq!(entry.duration_short, "1m 06s");
        let summary = aggregate_entry_summary(&entry, false, None);
        assert!((summary.avg_fps - 160.0).abs() < 0.1);
        assert!((summary.hitches_50_per_min - (6.0 / 1.1)).abs() < 0.1);
        assert_eq!(summary.spike_causes, "Logic 1 · Render/Present 4 · Auto-GC 1");

        assert_eq!(compute_settings_diff("Ultra Low · Tex 4K", "Ultra Low · Tex 4K"), "Same");
        let diff = compute_settings_diff("Ultra Low · Tex 4K", "Ultra Low · Tex 2K · Scale 85%");
        assert!(diff.contains("+Tex 2K"));
        assert!(diff.contains("+Scale 85%"));
        assert!(diff.contains("-Tex 4K"));
    }
}
