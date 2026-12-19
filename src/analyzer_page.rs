use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::slint::{ComponentHandle, ModelRc, SharedString, Timer, VecModel};

use crate::config::LauncherConfig;
use crate::session_analyzer::{self, SessionCatalogEntry};
use crate::{AnalyzerChartPoint, AnalyzerSessionRow, AppWindow};

struct AnalyzerState {
    install_dir: PathBuf,
    catalog: Vec<SessionCatalogEntry>,
    old_id: usize,
    new_id: usize,
    only_telemetry: bool,
    dungeon_only: bool,
    dungeon_filter: Option<String>,
    filter_options: Vec<String>,
    search_query: String,
    last_markdown_report: String,
}

impl AnalyzerState {
    fn new(install_dir: PathBuf) -> Self {
        let catalog = session_analyzer::load_catalog(&install_dir);
        let (old_id, new_id) = session_analyzer::default_pair_ids(&catalog);
        Self {
            install_dir,
            catalog,
            old_id,
            new_id,
            only_telemetry: true,
            dungeon_only: false,
            dungeon_filter: None,
            filter_options: vec!["All Dungeons".to_string()],
            search_query: String::new(),
            last_markdown_report: String::new(),
        }
    }

    fn reload(&mut self, install_dir: PathBuf) {
        self.install_dir = install_dir;
        self.catalog = session_analyzer::load_catalog(&self.install_dir);
        let (old_id, new_id) = session_analyzer::default_pair_ids(&self.catalog);
        self.old_id = old_id;
        self.new_id = new_id;
        self.dungeon_filter = None;
    }

    fn sync_filter_options(&mut self) -> usize {
        self.filter_options =
            session_analyzer::available_dungeon_filters(&self.catalog, self.old_id, self.new_id);
        if let Some(ref active) = self.dungeon_filter {
            if let Some(idx) = self.filter_options.iter().position(|opt| opt == active) {
                return idx;
            }
            self.dungeon_filter = None;
        }
        0
    }
}

pub fn register(ui: &AppWindow, config: &Rc<RefCell<LauncherConfig>>) {
    let state = Rc::new(RefCell::new(AnalyzerState::new(
        config.borrow().effective_install_dir(),
    )));
    apply_state(ui, &mut state.borrow_mut());

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let st = Rc::clone(&state);
    ui.on_analyzer_refresh(move || {
        let install_dir = cfg.borrow().effective_install_dir();
        let mut s = st.borrow_mut();
        s.reload(install_dir);
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_select_old(move |id| {
        if id < 0 {
            return;
        }
        let mut s = st.borrow_mut();
        s.old_id = id as usize;
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_select_new(move |id| {
        if id < 0 {
            return;
        }
        let mut s = st.borrow_mut();
        s.new_id = id as usize;
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_swap(move || {
        let mut s = st.borrow_mut();
        let s_ref = &mut *s;
        std::mem::swap(&mut s_ref.old_id, &mut s_ref.new_id);
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, s_ref);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_latest_pair(move || {
        let mut s = st.borrow_mut();
        let (old_id, new_id) = session_analyzer::default_pair_ids(&s.catalog);
        s.old_id = old_id;
        s.new_id = new_id;
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_toggle_only_telemetry(move |enabled| {
        let mut s = st.borrow_mut();
        s.only_telemetry = enabled;
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_toggle_dungeon_only(move |enabled| {
        let mut s = st.borrow_mut();
        s.dungeon_only = enabled;
        if enabled {
            s.dungeon_filter = None;
        }
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_select_dungeon_filter(move |index| {
        let mut s = st.borrow_mut();
        let idx = index.max(0) as usize;
        s.dungeon_filter = if idx == 0 {
            None
        } else {
            s.filter_options.get(idx).cloned()
        };
        if s.dungeon_filter.is_some() {
            s.dungeon_only = false;
        }
        if let Some(ui) = ui_weak.upgrade() {
            apply_state(&ui, &mut s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_search_changed(move |query: SharedString| {
        let mut s = st.borrow_mut();
        s.search_query = query.to_string();
        if let Some(ui) = ui_weak.upgrade() {
            apply_rows(&ui, &s);
        }
    });

    let ui_weak = ui.as_weak();
    let st = Rc::clone(&state);
    ui.on_analyzer_copy_report(move || {
        let report = st.borrow().last_markdown_report.clone();
        if report.is_empty() {
            return;
        }
        let ok = copy_text_to_clipboard(&report);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_analyzer_copy_label(if ok { "Copied ✓" } else { "Copy failed" }.into());
            let ui_reset = ui.as_weak();
            Timer::single_shot(Duration::from_secs(2), move || {
                if let Some(ui) = ui_reset.upgrade() {
                    ui.set_analyzer_copy_label("Copy Report".into());
                }
            });
        }
    });
}

fn apply_state(ui: &AppWindow, state: &mut AnalyzerState) {
    let filter_idx = state.sync_filter_options();
    let filter_models: Vec<SharedString> =
        state.filter_options.iter().cloned().map(Into::into).collect();
    ui.set_analyzer_dungeon_filter_options(ModelRc::new(VecModel::from(filter_models)));
    ui.set_analyzer_dungeon_filter_index(filter_idx as i32);

    let cmp = session_analyzer::build_comparison(
        &state.catalog,
        state.old_id,
        state.new_id,
        state.dungeon_only,
        state.dungeon_filter.as_deref(),
    );
    state.old_id = cmp.old_id;
    state.new_id = cmp.new_id;
    state.last_markdown_report = cmp.markdown_report.clone();

    ui.set_analyzer_only_telemetry(state.only_telemetry);
    ui.set_analyzer_dungeon_only(state.dungeon_only);
    ui.set_analyzer_has_sessions(!state.catalog.is_empty());

    ui.set_analyzer_verdict_text(cmp.verdict_text.into());
    ui.set_analyzer_verdict_state(cmp.verdict_state);
    ui.set_analyzer_different_maps(cmp.different_maps);

    ui.set_analyzer_old_title(cmp.old.title.into());
    ui.set_analyzer_old_duration(cmp.old.duration.into());
    ui.set_analyzer_old_dungeons(cmp.old.dungeons.into());
    ui.set_analyzer_old_settings(cmp.old.settings.into());
    ui.set_analyzer_old_avg_fps(cmp.old.avg_fps.into());
    ui.set_analyzer_old_low1_fps(cmp.old.low1_fps.into());
    ui.set_analyzer_old_worst_ms(cmp.old.worst_ms.into());
    ui.set_analyzer_old_hitches_50(cmp.old.hitches_50.into());
    ui.set_analyzer_old_hitches_small(cmp.old.hitches_small.into());
    ui.set_analyzer_old_heap_peak(cmp.old.heap_peak.into());
    ui.set_analyzer_old_mod_total(cmp.old.mod_total.into());
    ui.set_analyzer_old_mod_breakdown(cmp.old.mod_breakdown.into());
    ui.set_analyzer_old_health(cmp.old.health.into());
    ui.set_analyzer_old_health_level(cmp.old.health_level);

    ui.set_analyzer_new_title(cmp.new.title.into());
    ui.set_analyzer_new_duration(cmp.new.duration.into());
    ui.set_analyzer_new_dungeons(cmp.new.dungeons.into());
    ui.set_analyzer_new_settings(cmp.new.settings.into());
    ui.set_analyzer_new_avg_fps(cmp.new.avg_fps.into());
    ui.set_analyzer_new_low1_fps(cmp.new.low1_fps.into());
    ui.set_analyzer_new_worst_ms(cmp.new.worst_ms.into());
    ui.set_analyzer_new_hitches_50(cmp.new.hitches_50.into());
    ui.set_analyzer_new_hitches_small(cmp.new.hitches_small.into());
    ui.set_analyzer_new_heap_peak(cmp.new.heap_peak.into());
    ui.set_analyzer_new_mod_total(cmp.new.mod_total.into());
    ui.set_analyzer_new_mod_breakdown(cmp.new.mod_breakdown.into());
    ui.set_analyzer_new_health(cmp.new.health.into());
    ui.set_analyzer_new_health_level(cmp.new.health_level);

    ui.set_analyzer_delta_avg_fps(cmp.delta.avg_fps.into());
    ui.set_analyzer_delta_avg_fps_state(cmp.delta.avg_fps_state);
    ui.set_analyzer_delta_low1_fps(cmp.delta.low1_fps.into());
    ui.set_analyzer_delta_low1_fps_state(cmp.delta.low1_fps_state);
    ui.set_analyzer_delta_worst_ms(cmp.delta.worst_ms.into());
    ui.set_analyzer_delta_worst_ms_state(cmp.delta.worst_ms_state);
    ui.set_analyzer_delta_hitches_50(cmp.delta.hitches_50.into());
    ui.set_analyzer_delta_hitches_50_state(cmp.delta.hitches_50_state);
    ui.set_analyzer_delta_hitches_small(cmp.delta.hitches_small.into());
    ui.set_analyzer_delta_hitches_small_state(cmp.delta.hitches_small_state);
    ui.set_analyzer_delta_heap_peak(cmp.delta.heap_peak.into());
    ui.set_analyzer_delta_heap_peak_state(cmp.delta.heap_peak_state);
    ui.set_analyzer_delta_mod_impact(cmp.delta.mod_impact.into());
    ui.set_analyzer_delta_mod_impact_state(cmp.delta.mod_impact_state);
    ui.set_analyzer_delta_settings(cmp.delta.settings_diff.into());
    ui.set_analyzer_old_upload_gc(cmp.old.upload_gc.into());
    ui.set_analyzer_new_upload_gc(cmp.new.upload_gc.into());
    ui.set_analyzer_old_spikes(cmp.old.spike_causes.into());
    ui.set_analyzer_new_spikes(cmp.new.spike_causes.into());

    let to_chart = |pts: Vec<session_analyzer::ChartPoint>| -> ModelRc<AnalyzerChartPoint> {
        let mapped: Vec<AnalyzerChartPoint> = pts
            .into_iter()
            .map(|p| AnalyzerChartPoint {
                minute: p.minute as f32,
                avg_fps: p.avg_fps as f32,
                low1_fps: p.low1_fps as f32,
                hitches: p.hitches as i32,
                worst_ms: p.worst_ms as i32,
                zone: p.zone.into(),
            })
            .collect();
        ModelRc::new(VecModel::from(mapped))
    };
    ui.set_analyzer_old_chart(to_chart(cmp.old_chart));
    ui.set_analyzer_new_chart(to_chart(cmp.new_chart));

    apply_rows(ui, state);
}

fn apply_rows(ui: &AppWindow, state: &AnalyzerState) {
    let query = state.search_query.trim().to_ascii_lowercase();
    let total = state.catalog.len();

    let rows: Vec<AnalyzerSessionRow> = state
        .catalog
        .iter()
        .filter(|entry| {
            if state.only_telemetry && !entry.has_telemetry {
                return false;
            }
            if state.dungeon_only && !entry.has_dungeon_samples {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            entry.dungeons_search.to_ascii_lowercase().contains(&query)
                || entry.dungeons_compact.to_ascii_lowercase().contains(&query)
                || entry.settings.to_ascii_lowercase().contains(&query)
                || entry.local_time.to_ascii_lowercase().contains(&query)
                || entry.title.to_ascii_lowercase().contains(&query)
        })
        .map(|entry| AnalyzerSessionRow {
            id: entry.id as i32,
            local_time: entry.local_time.clone().into(),
            dungeons: entry.dungeons_compact.clone().into(),
            duration: entry.duration_short.clone().into(),
            avg_fps: entry.avg_fps_short.clone().into(),
            settings: entry.settings.clone().into(),
            health_level: entry.health_level,
            has_telemetry: entry.has_telemetry,
            is_old: entry.id == state.old_id,
            is_new: entry.id == state.new_id,
        })
        .collect();

    let shown = rows.len();
    ui.set_analyzer_list_summary(format!("{shown} of {total} sessions").into());
    ui.set_analyzer_sessions(ModelRc::new(VecModel::from(rows)));
}

#[cfg(target_os = "windows")]
fn copy_text_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(mut child) = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    else {
        return false;
    };

    if let Some(mut stdin) = child.stdin.take() {
        let mut utf16_bytes = Vec::with_capacity(2 + text.len() * 2);
        utf16_bytes.extend_from_slice(&0xFEFFu16.to_le_bytes());
        for unit in text.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        if stdin.write_all(&utf16_bytes).is_err() {
            return false;
        }
    }

    child.wait().map(|s| s.success()).unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn copy_text_to_clipboard(_text: &str) -> bool {
    false
}
