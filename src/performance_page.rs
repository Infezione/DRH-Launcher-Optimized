use std::cell::RefCell;
use std::rc::Rc;

use crate::slint::{self, ComponentHandle};

use crate::AppWindow;
use crate::config::{LauncherConfig, PerformancePreset, PerformanceProfile, TextureQuality};
use crate::{game_launch, hardware};

pub fn register(ui: &AppWindow, config: &Rc<RefCell<LauncherConfig>>, on_changed: Rc<dyn Fn()>) {
    refresh(ui, &config.borrow());
    let hw = hardware::detect_hardware();
    let rec = hardware::recommend(&hw);
    ui.set_perf_recommended_preset(rec.preset.ui_index());
    ui.set_perf_recommended_texture(rec.recommended_texture_index);
    ui.set_perf_recommended_threads(rec.recommended_threads_value);
    ui.set_perf_recommended_render_scale(rec.recommended_render_scale_index);
    ui.set_perf_hardware_summary(rec.detected_summary.into());
    ui.set_perf_hardware_recommendation(rec.recommendation_summary.into());

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_select_preset(move |preset_index| {
        let preset = PerformancePreset::from_ui_index(preset_index);
        {
            let mut config = cfg.borrow_mut();
            config.performance.apply_preset(preset);
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_texture_quality(move |quality_index| {
        let quality = TextureQuality::from_ui_index(quality_index);
        {
            let mut config = cfg.borrow_mut();
            config.performance.texture_quality = quality;
            config.performance.sync_preset_from_flags();
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_render_scale(move |scale_index| {
        {
            let mut config = cfg.borrow_mut();
            config.performance.set_render_scale_from_ui_index(scale_index);
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_flags(
        move |no_filters, low_vfx, freeze_bg_anims, no_prop_shadows, fast_revive_tint| {
            {
                let mut config = cfg.borrow_mut();
                config.performance.no_filters = no_filters;
                config.performance.low_vfx = low_vfx;
                config.performance.freeze_bg_anims = freeze_bg_anims;
                config.performance.no_prop_shadows = no_prop_shadows;
                config.performance.fast_revive_tint = fast_revive_tint;
                config.performance.sync_preset_from_flags();
                let _ = config.save();
            }
            if let Some(ui) = ui_weak.upgrade() {
                refresh(&ui, &cfg.borrow());
            }
            notify();
        },
    );

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_crowd_flags(
        move |crowd_boost, floater_cap, quiet_logs, light_input, gc_tune, hide_other_damage| {
            {
                let mut config = cfg.borrow_mut();
                config.performance.crowd_boost = crowd_boost;
                config.performance.floater_cap = floater_cap;
                config.performance.quiet_logs = quiet_logs;
                config.performance.light_input = light_input;
                config.performance.gc_tune = gc_tune;
                config.performance.hide_other_damage = hide_other_damage;
                let _ = config.save();
            }
            if let Some(ui) = ui_weak.upgrade() {
                refresh(&ui, &cfg.borrow());
            }
            notify();
        },
    );

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_extra_flags(move |lighter_ultimates, perf_telemetry, high_priority| {
        {
            let mut config = cfg.borrow_mut();
            config.performance.lighter_ultimates = lighter_ultimates;
            config.performance.perf_telemetry = perf_telemetry;
            config.performance.high_priority = high_priority;
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_set_render_threads(move |threads| {
        {
            let mut config = cfg.borrow_mut();
            config.performance.render_threads = threads.clamp(-1, 6);
            config.performance.sync_preset_from_flags();
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_use_detected_binary(move || {
        let install_dir = cfg.borrow().effective_install_dir();
        if let Some(detected) = game_launch::detect_local_optimized_binary_for(Some(&install_dir)) {
            {
                let mut config = cfg.borrow_mut();
                config.performance.custom_binary_path = detected.display().to_string();
                config.performance.prefer_standard_binary = false;
                let _ = config.save();
            }
            if let Some(ui) = ui_weak.upgrade() {
                refresh(&ui, &cfg.borrow());
            }
            notify();
        }
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_clear_binary(move || {
        {
            let mut config = cfg.borrow_mut();
            config.performance.custom_binary_path.clear();
            config.performance.prefer_standard_binary = true;
            let _ = config.save();
        }
        if let Some(ui) = ui_weak.upgrade() {
            refresh(&ui, &cfg.borrow());
        }
        notify();
    });

    let ui_weak = ui.as_weak();
    let cfg = Rc::clone(config);
    let notify = Rc::clone(&on_changed);
    ui.on_perf_browse_binary(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Select optimized Dungeon Rampage Haxe executable")
            .add_filter("Executable", &["exe"])
            .set_parent(&ui.window().window_handle());
        let ui_weak_inner = ui.as_weak();
        let cfg_inner = Rc::clone(&cfg);
        let notify_inner = Rc::clone(&notify);
        let _ = slint::spawn_local(async move {
            if let Some(file) = dialog.pick_file().await {
                {
                    let mut config = cfg_inner.borrow_mut();
                    config.performance.custom_binary_path = file.path().display().to_string();
                    config.performance.prefer_standard_binary = false;
                    let _ = config.save();
                }
                if let Some(ui) = ui_weak_inner.upgrade() {
                    refresh(&ui, &cfg_inner.borrow());
                }
                notify_inner();
            }
        });
    });
}

pub fn refresh(ui: &AppWindow, config: &LauncherConfig) {
    let perf = &config.performance;
    ui.set_perf_preset_index(perf.preset.ui_index());
    ui.set_perf_preset_label(perf.preset.label().into());
    ui.set_perf_texture_quality(perf.texture_quality.ui_index());
    ui.set_perf_render_scale(perf.render_scale_ui_index());
    ui.set_perf_no_filters(perf.no_filters);
    ui.set_perf_low_vfx(perf.low_vfx);
    ui.set_perf_freeze_bg_anims(perf.freeze_bg_anims);
    ui.set_perf_no_prop_shadows(perf.no_prop_shadows);
    ui.set_perf_fast_revive_tint(perf.fast_revive_tint);
    ui.set_perf_crowd_boost(perf.crowd_boost);
    ui.set_perf_floater_cap(perf.floater_cap);
    ui.set_perf_quiet_logs(perf.quiet_logs);
    ui.set_perf_light_input(perf.light_input);
    ui.set_perf_gc_tune(perf.gc_tune);
    ui.set_perf_hide_other_damage(perf.hide_other_damage);
    ui.set_perf_lighter_ultimates(perf.lighter_ultimates);
    ui.set_perf_telemetry(perf.perf_telemetry);
    ui.set_perf_high_priority(perf.high_priority);
    ui.set_perf_render_threads(perf.render_threads);
    ui.set_perf_custom_binary(perf.custom_binary_path.clone().into());

    let install_dir = config.effective_install_dir();
    let detected = game_launch::detect_local_optimized_binary_for(Some(&install_dir))
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    ui.set_perf_detected_binary(detected.into());
    ui.set_perf_active_summary(format_summary(perf).into());
}

fn format_summary(perf: &PerformanceProfile) -> String {
    let mut parts = Vec::new();
    match perf.texture_quality {
        TextureQuality::High => parts.push("4K Textures".to_string()),
        TextureQuality::Medium => parts.push("2K Mip-Skip (-75% VRAM)".to_string()),
        TextureQuality::Low => parts.push("1K Mip-Skip (-94% VRAM)".to_string()),
    }
    if perf.render_scale == 85 {
        parts.push("85% GPU Scale".to_string());
    } else if perf.render_scale == 75 {
        parts.push("75% GPU Scale".to_string());
    }
    if perf.no_filters {
        parts.push("No GPU Filters".to_string());
    }
    if perf.low_vfx {
        parts.push("Low VFX".to_string());
    }
    if perf.freeze_bg_anims {
        parts.push("Static BG".to_string());
    }
    if perf.no_prop_shadows {
        parts.push("No Prop Shadows".to_string());
    }
    if perf.fast_revive_tint {
        parts.push("Fast Revive Overlay".to_string());
    }
    if perf.crowd_boost {
        parts.push("Crowd Boost".to_string());
    }
    if perf.floater_cap {
        parts.push("Damage Number Cap".to_string());
    }
    if perf.hide_other_damage {
        parts.push("Hide Other Damage".to_string());
    }
    if perf.lighter_ultimates {
        parts.push("Lighter Ultimates".to_string());
    }
    if perf.high_priority {
        parts.push("High Priority".to_string());
    }
    if perf.gc_tune {
        parts.push("GC Tuning".to_string());
    }
    if perf.render_threads == 0 {
        parts.push("Main-Thread Render".to_string());
    } else if perf.render_threads > 0 {
        parts.push(format!("{} Render Threads", perf.render_threads));
    }
    if !perf.custom_binary_path.trim().is_empty() {
        parts.push("Custom Engine Active".to_string());
    }
    parts.join("  ·  ")
}
