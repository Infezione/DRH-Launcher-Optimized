(() => {
  let state = {};

  function post(payload) {
    if (window.ipc) {
      window.ipc.postMessage(JSON.stringify(payload));
    }
  }

  function setVals(values) {
    post({ kind: "set", values });
  }

  function call(name, args = [], values = undefined) {
    const payload = { kind: "call", name, args };
    if (values) payload.values = values;
    post(payload);
  }

  function esc(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function toast(msg) {
    const el = document.getElementById("toast");
    el.textContent = msg;
    el.classList.add("show");
    clearTimeout(el._tid);
    el._tid = setTimeout(() => el.classList.remove("show"), 2200);
  }

  // Parallax & Card Spotlight
  const backdrop = document.getElementById("backdropLayer");
  document.addEventListener("mousemove", (e) => {
    const nx = (e.clientX / Math.max(window.innerWidth, 1) - 0.5) * -20;
    const ny = (e.clientY / Math.max(window.innerHeight, 1) - 0.5) * -20;
    backdrop.style.transform = `translate3d(${nx}px, ${ny}px, 0) scale(1.04)`;

    const card = e.target.closest(".spotlight");
    if (card) {
      const r = card.getBoundingClientRect();
      card.style.setProperty("--mx", `${e.clientX - r.left}px`);
      card.style.setProperty("--my", `${e.clientY - r.top}px`);
    }
  });

  // Floating Ember Particles
  const canvas = document.getElementById("emberCanvas");
  const ctx = canvas.getContext("2d");
  let W = 0, H = 0;
  function resizeCanvas() {
    W = canvas.width = window.innerWidth;
    H = canvas.height = window.innerHeight;
  }
  resizeCanvas();
  window.addEventListener("resize", resizeCanvas);

  const embers = Array.from({ length: 38 }, () => ({
    x: Math.random() * (window.innerWidth || 1200),
    y: Math.random() * (window.innerHeight || 760),
    r: 1 + Math.random() * 2.2,
    vy: 0.3 + Math.random() * 0.85,
    vx: (Math.random() - 0.5) * 0.35,
    alpha: 0.22 + Math.random() * 0.55,
    hue: Math.random() > 0.4 ? "#f07a37" : "#f2b64a",
  }));

  let emberRaf = 0;
  function tickEmbers() {
    if (document.hidden) {
      emberRaf = 0;
      return;
    }
    ctx.clearRect(0, 0, W, H);
    for (const p of embers) {
      p.y -= p.vy;
      p.x += p.vx + Math.sin(p.y * 0.014) * 0.22;
      if (p.y < -12) {
        p.y = H + 12;
        p.x = Math.random() * W;
      }
      ctx.globalAlpha = p.alpha;
      ctx.fillStyle = p.hue;
      ctx.shadowBlur = 9;
      ctx.shadowColor = p.hue;
      ctx.beginPath();
      ctx.arc(p.x, p.y, p.r, 0, Math.PI * 2);
      ctx.fill();
    }
    emberRaf = requestAnimationFrame(tickEmbers);
  }
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden && !emberRaf) {
      emberRaf = requestAnimationFrame(tickEmbers);
    }
  });
  emberRaf = requestAnimationFrame(tickEmbers);

  // Page navigation + history stack for top-left Back arrow
  const navHistory = [];
  const navBackBtn = document.getElementById("navBackBtn");

  function navigateTo(pageNum, extraValues = {}, pushHistory = true) {
    const prev = Number(state.active_page ?? 0);
    if (pushHistory && prev !== pageNum) {
      navHistory.push(prev);
      if (navHistory.length > 20) navHistory.shift();
    }
    state.active_page = pageNum;
    setVals({ active_page: pageNum, ...extraValues });
    updateDockAndPages(pageNum, prev !== pageNum);

    if (pageNum === 0) call("home_shown");
    else if (pageNum === 2) call("ensure_version_history");
    else if (pageNum === 3) call("ensure_mods");
    else if (pageNum === 4 && state.settings_page === 1) call("ensure_logs");
    else if (pageNum === 6) call("analyzer_refresh");
  }

  navBackBtn.addEventListener("click", () => {
    const target = navHistory.length ? navHistory.pop() : 0;
    navigateTo(target === state.active_page ? 0 : target, {}, false);
  });

  function updateDockAndPages(pageNum, retrigger) {
    navBackBtn.classList.toggle("hidden", pageNum === 0);
    document.querySelectorAll(".dock-item").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.page) === pageNum);
    });
    document.querySelectorAll(".page").forEach((p) => {
      const match = Number(p.dataset.page) === pageNum;
      if (match && retrigger) {
        p.classList.remove("active");
        void p.offsetWidth;
      }
      p.classList.toggle("active", match);
    });
  }

  document.querySelectorAll(".dock-item").forEach((btn) => {
    btn.addEventListener("click", () => navigateTo(Number(btn.dataset.page)));
  });

  // Custom frameless titlebar drag & window controls
  const titlebar = document.getElementById("titlebar");
  titlebar.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || e.target.closest("button, input, select, .hud-pill, .glass-popover")) return;
    post({ kind: "win_drag" });
  });
  titlebar.addEventListener("dblclick", (e) => {
    if (e.target.closest("button, input, select, .hud-pill, .glass-popover")) return;
    post({ kind: "win_maximize" });
  });
  document.getElementById("winMinBtn").addEventListener("click", () => post({ kind: "win_minimize" }));
  document.getElementById("winMaxBtn").addEventListener("click", () => post({ kind: "win_maximize" }));
  document.getElementById("winCloseBtn").addEventListener("click", () => post({ kind: "win_close" }));
  window.__DRH_WIN_MAX__ = (isMax) => {
    document.getElementById("winMaxBtn").textContent = isMax ? "❐" : "□";
  };

  // Top HUD Help popover & Mods More popover
  const helpBtn = document.getElementById("helpMenuBtn");
  const helpPop = document.getElementById("helpMenuPopover");
  const modsMoreBtn = document.getElementById("modsMoreBtn");
  const modsMorePop = document.getElementById("modsMorePopover");
  helpBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    modsMorePop.classList.add("hidden");
    helpPop.classList.toggle("hidden");
  });
  modsMoreBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    helpPop.classList.add("hidden");
    modsMorePop.classList.toggle("hidden");
  });
  modsMorePop.addEventListener("click", () => modsMorePop.classList.add("hidden"));
  document.addEventListener("click", (e) => {
    if (!e.target.closest(".hud-menu-wrap")) {
      helpPop.classList.add("hidden");
      modsMorePop.classList.add("hidden");
    }
  });
  document.querySelectorAll("[data-call]").forEach((el) => {
    el.addEventListener("click", () => {
      call(el.dataset.call);
      helpPop.classList.add("hidden");
    });
  });
  let launcherUpdateDismissed = false;
  document.getElementById("launcherUpdateBtn").addEventListener("click", () => {
    launcherUpdateDismissed = false;
    renderModals();
    call("launcher_update_action");
  });

  // Global error banner
  document.getElementById("globalErrorLogsBtn").addEventListener("click", () => {
    state.log_source = 0;
    state.settings_page = 1;
    navigateTo(4, { log_source: 0, settings_page: 1 });
  });
  document.getElementById("globalErrorDismissBtn").addEventListener("click", () => {
    setVals({ page_error: "", page_error_page: -1 });
    document.getElementById("globalErrorBanner").classList.add("hidden");
  });

  // Home interactions
  document.getElementById("homePlayBtn").addEventListener("click", () => call("install_or_play"));
  document.getElementById("homeCheckUpdatesBtn").addEventListener("click", () => {
    launcherUpdateDismissed = false;
    call("check_updates");
  });
  document.getElementById("homeNoticeActionBtn").addEventListener("click", () => call("run_home_notice_action"));
  document.getElementById("homeNoticeDismissBtn").addEventListener("click", () => call("dismiss_home_notice"));
  document.getElementById("homeNoticeLinkBtn").addEventListener("click", () => {
    if (state.home_notice_link_url) call("open_home_notice_link", [state.home_notice_link_url]);
  });
  document.getElementById("homeCardPerf").addEventListener("click", () => navigateTo(5));
  document.getElementById("homeCardMods").addEventListener("click", () => navigateTo(3));
  document.getElementById("homeReinstallBtn").addEventListener("click", (e) => {
    e.stopPropagation();
    call("reinstall_current_version");
  });
  document.getElementById("homeRestoreBtn").addEventListener("click", (e) => {
    e.stopPropagation();
    call("restore_previous_version");
  });

  // Performance interactions
  document.querySelectorAll("[data-preset]").forEach((b) => {
    b.addEventListener("click", () => call("perf_select_preset", [Number(b.dataset.preset)]));
  });
  document.querySelectorAll("[data-tex]").forEach((b) => {
    b.addEventListener("click", () => call("perf_set_texture_quality", [Number(b.dataset.tex)]));
  });
  document.querySelectorAll("[data-scale]").forEach((b) => {
    b.addEventListener("click", () => call("perf_set_render_scale", [Number(b.dataset.scale)]));
  });
  document.querySelectorAll("[data-threads]").forEach((b) => {
    b.addEventListener("click", () => call("perf_set_render_threads", [Number(b.dataset.threads)]));
  });
  document.querySelectorAll("[data-flag]").forEach((row) => {
    row.addEventListener("click", () => {
      const k = row.dataset.flag;
      const next = {
        no_filters: !!state.perf_no_filters,
        low_vfx: !!state.perf_low_vfx,
        freeze_bg_anims: !!state.perf_freeze_bg_anims,
        no_prop_shadows: !!state.perf_no_prop_shadows,
        fast_revive_tint: !!state.perf_fast_revive_tint,
      };
      next[k] = !next[k];
      call("perf_set_flags", [next.no_filters, next.low_vfx, next.freeze_bg_anims, next.no_prop_shadows, next.fast_revive_tint]);
    });
  });
  document.querySelectorAll("[data-cflag]").forEach((row) => {
    row.addEventListener("click", () => {
      const k = row.dataset.cflag;
      const next = {
        crowd_boost: !!state.perf_crowd_boost,
        floater_cap: !!state.perf_floater_cap,
        quiet_logs: !!state.perf_quiet_logs,
        light_input: !!state.perf_light_input,
        gc_tune: !!state.perf_gc_tune,
        hide_other_damage: !!state.perf_hide_other_damage,
      };
      next[k] = !next[k];
      call("perf_set_crowd_flags", [next.crowd_boost, next.floater_cap, next.quiet_logs, next.light_input, next.gc_tune, next.hide_other_damage]);
    });
  });
  document.querySelectorAll("[data-eflag]").forEach((row) => {
    row.addEventListener("click", () => {
      const k = row.dataset.eflag;
      const next = {
        lighter_ultimates: !!state.perf_lighter_ultimates,
        telemetry: state.perf_telemetry !== undefined ? !!state.perf_telemetry : true,
        high_priority: !!state.perf_high_priority,
      };
      next[k] = !next[k];
      call("perf_set_extra_flags", [next.lighter_ultimates, next.telemetry, next.high_priority]);
    });
  });
  document.getElementById("homeUninstallGameBoosterBtn").addEventListener("click", () => call("uninstall_game_booster"));
  document.getElementById("modsUninstallGameBoosterBtn").addEventListener("click", () => call("uninstall_game_booster"));
  document.getElementById("perfUseDetectedBtn").addEventListener("click", () => call("perf_use_detected_binary"));
  document.getElementById("perfBrowseBinaryBtn").addEventListener("click", () => call("perf_browse_binary"));
  document.getElementById("perfClearBinaryBtn").addEventListener("click", () => call("perf_clear_binary"));

  // Analyzer interactions
  document.getElementById("analyzerSwapBtn").addEventListener("click", () => call("analyzer_swap"));
  document.getElementById("analyzerLatestBtn").addEventListener("click", () => call("analyzer_latest_pair"));
  document.getElementById("analyzerRefreshBtn").addEventListener("click", () => call("analyzer_refresh"));
  document.getElementById("analyzerCopyBtn").addEventListener("click", () => call("analyzer_copy_report"));
  document.getElementById("analyzerSearchInput").addEventListener("input", (e) => {
    setVals({ analyzer_search: e.target.value });
    call("analyzer_search_changed", [e.target.value]);
  });
  document.getElementById("analyzerOnlyTelemetryChk").addEventListener("change", (e) => call("analyzer_toggle_only_telemetry", [e.target.checked]));
  document.getElementById("analyzerDungeonOnlyChk").addEventListener("change", (e) => call("analyzer_toggle_dungeon_only", [e.target.checked]));
  document.getElementById("analyzerDungeonFilter").addEventListener("change", (e) => call("analyzer_select_dungeon_filter", [Number(e.target.value)]));

  // Options interactions
  document.querySelectorAll("[data-fpsmode]").forEach((b) => {
    b.addEventListener("click", () => call("select_frame_rate_mode", [Number(b.dataset.fpsmode)]));
  });
  document.querySelectorAll("[data-argsmode]").forEach((b) => {
    b.addEventListener("click", () => call("select_launch_arguments_mode", [Number(b.dataset.argsmode)]));
  });
  document.getElementById("optCustomFpsInput").addEventListener("input", (e) => {
    state.game_frame_rate = e.target.value;
    setVals({ game_frame_rate: e.target.value });
    updateDirtyButtons();
  });
  document.getElementById("optCustomArgsInput").addEventListener("input", (e) => {
    state.custom_game_args = e.target.value;
    setVals({ custom_game_args: e.target.value });
    updateDirtyButtons();
  });
  document.getElementById("optPreLaunchInput").addEventListener("input", (e) => {
    state.pre_launch_command = e.target.value;
    setVals({ pre_launch_command: e.target.value });
    updateDirtyButtons();
  });
  document.getElementById("optCancelBtn").addEventListener("click", () => call("cancel_launch_options"));
  document.getElementById("optSaveBtn").addEventListener("click", () => {
    call("save_launch_options", [], {
      game_frame_rate: document.getElementById("optCustomFpsInput").value,
      custom_game_args: document.getElementById("optCustomArgsInput").value,
      pre_launch_command: document.getElementById("optPreLaunchInput").value,
    });
  });

  // Mods interactions
  document.getElementById("modsTabInstalled").addEventListener("click", () => call("select_mods_page", [0]));
  document.getElementById("modsTabCatalog").addEventListener("click", () => call("select_mods_page", [1]));
  document.getElementById("modsUpdateAllBtn").addEventListener("click", () => call("mods_update_all"));
  document.getElementById("modsInstallElsewhereBtn").addEventListener("click", () => {
    state.mod_elsewhere_visible = true;
    setVals({ mod_elsewhere_visible: true, mod_elsewhere_error: "" });
    renderModals();
  });
  document.getElementById("modsRefreshBtn").addEventListener("click", () => call("refresh_mods"));
  document.getElementById("modsOpenFolderBtn").addEventListener("click", () => call("open_mods_folder"));
  document.getElementById("modsGuideBtn").addEventListener("click", () => call("open_mod_guide"));
  document.getElementById("modsErrorDismissBtn").addEventListener("click", () => call("dismiss_mods_error"));
  document.getElementById("modsSearchInput").addEventListener("input", (e) => {
    setVals({ mod_search: e.target.value });
    call("mod_search_edited", [e.target.value]);
  });
  document.getElementById("modsSortSelect").addEventListener("change", (e) => call("mod_sort_selected", [Number(e.target.value)]));
  document.getElementById("modsHideInstalledChk").addEventListener("change", (e) => call("mods_hide_installed_toggled", [e.target.checked]));
  document.getElementById("modsHideDisabledChk").addEventListener("change", (e) => call("mods_hide_disabled_toggled", [e.target.checked]));
  document.getElementById("modsEnableAllBtn").addEventListener("click", () => call("mods_enable_all"));
  document.getElementById("modsDisableAllBtn").addEventListener("click", () => call("mods_disable_all"));

  // Mod Drawer
  document.getElementById("modDrawerCloseBtn").addEventListener("click", closeModDrawer);
  document.getElementById("modDrawerBackdrop").addEventListener("click", (e) => {
    if (e.target.id === "modDrawerBackdrop") closeModDrawer();
  });
  function closeModDrawer() {
    state.mod_detail_open = false;
    setVals({ mod_detail_open: false });
    document.getElementById("modDrawerBackdrop").classList.add("hidden");
  }
  document.getElementById("modDetailPrimaryBtn").addEventListener("click", () => call("mod_primary_action"));
  document.getElementById("modDetailUpdateBtn").addEventListener("click", () => call("mod_update"));
  document.getElementById("modDetailUninstallBtn").addEventListener("click", () => call("mod_uninstall"));
  document.getElementById("modDetailFolderBtn").addEventListener("click", () => call("open_mod_folder"));
  document.getElementById("modDetailRepoBtn").addEventListener("click", () => call("open_mod_repository"));

  // Versions
  document.getElementById("verTabDrh").addEventListener("click", () => call("select_version_history_source", [0]));
  document.getElementById("verTabLauncher").addEventListener("click", () => call("select_version_history_source", [1]));
  document.getElementById("verRefreshBtn").addEventListener("click", () => call("refresh_version_history"));
  document.getElementById("verOpenReleaseBtn").addEventListener("click", () => call("open_selected_version_release"));
  document.getElementById("verActionBtn").addEventListener("click", () => call("install_selected_drh_version"));

  // Settings
  document.querySelectorAll("[data-settab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.dataset.settab);
      state.settings_page = idx;
      setVals({ settings_page: idx });
      renderSettingsTabs();
      if (idx === 1) call("ensure_logs");
    });
  });
  document.getElementById("setHideWhilePlayingRow").addEventListener("click", () => {
    state.hide_launcher_while_playing = !(state.hide_launcher_while_playing !== false);
    setVals({ hide_launcher_while_playing: state.hide_launcher_while_playing });
    renderSettingsGeneral();
  });
  document.getElementById("setSteamAutoRow").addEventListener("click", () => {
    state.start_steam_with_launcher = !state.start_steam_with_launcher;
    setVals({ start_steam_with_launcher: state.start_steam_with_launcher });
    renderSettingsGeneral();
  });
  document.getElementById("setOwnershipNoticeRow").addEventListener("click", () => {
    state.hide_official_ownership_notice = !state.hide_official_ownership_notice;
    setVals({ hide_official_ownership_notice: state.hide_official_ownership_notice });
    renderSettingsGeneral();
  });
  document.getElementById("setPreviewsRow").addEventListener("click", () => {
    state.drh_previews = !state.drh_previews;
    setVals({ drh_previews: state.drh_previews });
    renderSettingsGeneral();
  });
  document.getElementById("setOpenInstallBtn").addEventListener("click", () => call("open_install_folder"));
  document.getElementById("setOpenConfigBtn").addEventListener("click", () => call("open_config_folder"));
  document.getElementById("setCacheDecBtn").addEventListener("click", () => call("decrement_download_cache_limit"));
  document.getElementById("setCacheIncBtn").addEventListener("click", () => call("increment_download_cache_limit"));
  document.getElementById("setCacheInput").addEventListener("input", (e) => {
    state.download_cache_limit = e.target.value;
    setVals({ download_cache_limit: e.target.value });
    updateDirtyButtons();
  });
  document.getElementById("setToggleAdvancedBtn").addEventListener("click", () => {
    state.advanced_settings_open = !state.advanced_settings_open;
    setVals({ advanced_settings_open: state.advanced_settings_open });
    renderSettingsGeneral();
  });
  document.getElementById("setCancelBtn").addEventListener("click", () => call("cancel_general_settings"));
  document.getElementById("setSaveBtn").addEventListener("click", () => {
    call("save_general_settings", [], {
      download_cache_limit: document.getElementById("setCacheInput").value,
    });
  });

  // Logs
  document.getElementById("logSrcLauncher").addEventListener("click", () => call("select_log_source", [0]));
  document.getElementById("logSrcGame").addEventListener("click", () => call("select_log_source", [1]));
  document.getElementById("logHideHaxeChk").addEventListener("change", (e) => call("set_hide_haxe_iteratee_log_lines", [e.target.checked]));
  document.getElementById("logOpenFolderBtn").addEventListener("click", () => call("open_logs_folder"));
  document.getElementById("logOpenSelectedBtn").addEventListener("click", () => call("open_selected_game_log"));
  document.getElementById("logRefreshBtn").addEventListener("click", () => call("refresh_logs"));
  document.getElementById("logCopyAllBtn").addEventListener("click", () => post({ kind: "copy_all_logs" }));
  window.__DRH_COPIED_LOGS__ = (text) => {
    navigator.clipboard?.writeText(text).then(() => toast("Logs copied to clipboard!"));
  };

  // Modals
  document.getElementById("closeCancelBtn").addEventListener("click", () => call("cancel_close"));
  document.getElementById("closeConfirmBtn").addEventListener("click", () => call("confirm_close"));
  document.getElementById("disclosureCancelBtn").addEventListener("click", () => call("mods_disclosure_close"));
  document.getElementById("disclosureContinueBtn").addEventListener("click", () => call("mods_disclosure_continue"));
  document.getElementById("modConfirmCancelBtn").addEventListener("click", () => call("mod_confirm_cancelled"));
  document.getElementById("modConfirmAcceptBtn").addEventListener("click", () => call("mod_confirm_accepted"));
  document.getElementById("modElsewhereCancelBtn").addEventListener("click", () => call("mod_elsewhere_cancelled"));
  document.getElementById("modElsewhereZipBtn").addEventListener("click", () => call("mod_install_from_zip"));
  document.getElementById("modElsewhereLinkBtn").addEventListener("click", () => {
    const val = document.getElementById("modElsewhereInput").value;
    call("mod_install_from_link", [val], { mod_elsewhere_link: val });
  });
  document.getElementById("replaceVersionCancelBtn").addEventListener("click", () => call("cancel_selected_drh_version_install"));
  document.getElementById("replaceVersionConfirmBtn").addEventListener("click", () => call("install_selected_drh_version"));
  document.getElementById("launcherUpdateLaterBtn").addEventListener("click", () => {
    if (!state.launcher_update_action_enabled) return;
    launcherUpdateDismissed = true;
    renderModals();
  });
  document.getElementById("launcherUpdateNowBtn").addEventListener("click", () => {
    if (!state.launcher_update_action_enabled) return;
    call("launcher_update_action");
  });

  // Markdown Renderer
  function renderInlineMarkdown(md) {
    let s = esc(md);
    s = s.replace(/`([^`]+)`/g, "<code>$1</code>");
    s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
    s = s.replace(/\*([^*]+)\*/g, "<em>$1</em>");
    s = s.replace(/~~([^~]+)~~/g, "<del>$1</del>");
    s = s.replace(/\[([^\]]+)\]\((https?:\/\/[^)]+)\)/g, (_, lbl, url) => {
      return `<button class="link-inline md-link" data-url="${url}">${lbl}</button>`;
    });
    return s;
  }

  function renderMarkdownBlocks(container, blocks) {
    if (!blocks || !blocks.length) {
      container.innerHTML = `<p class="muted-text">No details available.</p>`;
      return;
    }
    container.innerHTML = blocks
      .map((b) => {
        const md = b.text?.markdown ?? "";
        switch (b.kind) {
          case 1: return `<h1>${renderInlineMarkdown(md)}</h1>`;
          case 2: return `<h2>${renderInlineMarkdown(md)}</h2>`;
          case 3: return `<h3>${renderInlineMarkdown(md)}</h3>`;
          case 4: return `<div>• ${renderInlineMarkdown(md)}</div>`;
          case 5: return `<div>${renderInlineMarkdown(md)}</div>`;
          case 6: return `<pre>${esc(b.text?.plain || md)}</pre>`;
          case 7: return `<blockquote style="border-left:3px solid var(--ember);padding-left:10px;color:var(--muted);">${renderInlineMarkdown(md)}</blockquote>`;
          case 8: return `<hr class="divider"/>`;
          case 9: return b.target ? `<div class="muted-text">🖼 Image: <button class="link-inline md-link" data-url="${esc(b.target)}">${esc(b.target)}</button></div>` : "";
          default: return `<p>${renderInlineMarkdown(md)}</p>`;
        }
      })
      .join("");
    container.querySelectorAll(".md-link").forEach((btn) => {
      btn.addEventListener("click", () => call("open_markdown_link", [btn.dataset.url]));
    });
  }

  function updateDirtyButtons() {
    const optDirty =
      (state.pre_launch_command ?? "") !== (state.saved_pre_launch_command ?? "") ||
      Number(state.frame_rate_mode ?? 0) !== Number(state.saved_frame_rate_mode ?? 0) ||
      (state.game_frame_rate ?? "") !== (state.saved_game_frame_rate ?? "") ||
      Number(state.launch_arguments_mode ?? 1) !== Number(state.saved_launch_arguments_mode ?? 1) ||
      (state.launch_options_state ?? "") !== (state.saved_launch_options_state ?? "") ||
      (state.custom_game_args ?? "") !== (state.saved_custom_game_args ?? "");
    document.getElementById("optCancelBtn").disabled = !optDirty;
    document.getElementById("optSaveBtn").disabled = !optDirty;
    document.getElementById("optSaveBtn").textContent = optDirty ? "Save" : (state.launch_options_save_text || "Save");

    const genDirty =
      (state.download_cache_limit ?? "") !== (state.saved_download_cache_limit ?? "") ||
      Boolean(state.hide_official_ownership_notice) !== Boolean(state.saved_hide_official_ownership_notice) ||
      Boolean(state.start_steam_with_launcher) !== Boolean(state.saved_start_steam_with_launcher) ||
      Boolean(state.hide_launcher_while_playing ?? true) !== Boolean(state.saved_hide_launcher_while_playing ?? true) ||
      Boolean(state.drh_previews) !== Boolean(state.saved_drh_previews);
    document.getElementById("setCancelBtn").disabled = !genDirty;
    document.getElementById("setSaveBtn").disabled = !genDirty;
    document.getElementById("setSaveBtn").textContent = genDirty ? "Save" : (state.download_cache_save_text || "Save");
  }

  function renderSettingsTabs() {
    const sp = Number(state.settings_page ?? 0);
    document.querySelectorAll("[data-settab]").forEach((b) => b.classList.toggle("active", Number(b.dataset.settab) === sp));
    for (let i = 0; i < 3; i++) {
      document.getElementById(`settings-${i}`).classList.toggle("active", i === sp);
    }
  }

  function renderSettingsGeneral() {
    document.querySelector("#setHideWhilePlayingRow .switch").classList.toggle("on", state.hide_launcher_while_playing !== false);
    document.querySelector("#setSteamAutoRow .switch").classList.toggle("on", !!state.start_steam_with_launcher);
    document.querySelector("#setOwnershipNoticeRow .switch").classList.toggle("on", !state.hide_official_ownership_notice);
    document.querySelector("#setPreviewsRow .switch").classList.toggle("on", !!state.drh_previews);
    document.getElementById("setInstallPath").textContent = state.install_folder_path || "";
    document.getElementById("setOpenInstallBtn").disabled = !state.open_install_folder_enabled;
    const cacheInput = document.getElementById("setCacheInput");
    if (document.activeElement !== cacheInput) cacheInput.value = state.download_cache_limit ?? "";
    document.getElementById("setCacheError").textContent = state.download_cache_limit_error || "";
    document.getElementById("setConfigPath").textContent = state.config_path || "";
    const advOpen = !!state.advanced_settings_open;
    document.getElementById("setAdvancedBody").classList.toggle("hidden", !advOpen);
    document.getElementById("setToggleAdvancedBtn").textContent = advOpen ? "Hide details" : "Show details";
    updateDirtyButtons();
  }

  function renderModals() {
    const closeVis = !!state.close_confirmation_visible;
    const discVis = !!state.mods_disclosure_visible;
    const confVis = !!state.mod_confirm_visible;
    const elseVis = !!state.mod_elsewhere_visible;
    const replVis = !!state.selected_version_replace_confirmation_visible;
    if (!state.launcher_update_visible) launcherUpdateDismissed = false;
    const otherModal = closeVis || discVis || confVis || elseVis || replVis;
    const updModalVis = Boolean(state.launcher_update_visible) && !launcherUpdateDismissed && !otherModal;

    document.getElementById("modalCloseConfirm").classList.toggle("hidden", !closeVis);
    document.getElementById("modalModsDisclosure").classList.toggle("hidden", !discVis);
    document.getElementById("modalModConfirm").classList.toggle("hidden", !confVis);
    document.getElementById("modalModElsewhere").classList.toggle("hidden", !elseVis);
    document.getElementById("modalReplaceVersion").classList.toggle("hidden", !replVis);
    document.getElementById("modalLauncherUpdate").classList.toggle("hidden", !updModalVis);
    document.getElementById("modalBackdrop").classList.toggle("hidden", !(otherModal || updModalVis));

    const updStatusText = state.launcher_update_status || "A new version of DRH Launcher is ready to install.";
    const verMatch = updStatusText.match(/DRH Launcher ([^\s]+(?:\s*\([^)]+\))?)/);
    document.getElementById("launcherUpdateModalBadge").textContent = verMatch ? `v${verMatch[1].replace(/\.$/, "")}` : "New Version";
    document.getElementById("launcherUpdateModalStatus").textContent = updStatusText;
    const updBusy = !state.launcher_update_action_enabled;
    document.getElementById("launcherUpdateModalProgress").classList.toggle("hidden", !updBusy);
    document.getElementById("launcherUpdateLaterBtn").disabled = updBusy;
    const updNowBtn = document.getElementById("launcherUpdateNowBtn");
    updNowBtn.disabled = updBusy;
    updNowBtn.textContent = state.launcher_update_action_text || "Update and restart";

    document.getElementById("closeConfirmError").textContent = state.close_confirmation_error || "";
    document.getElementById("closeCancelBtn").disabled = !!state.close_confirmation_busy;
    document.getElementById("closeConfirmBtn").disabled = !!state.close_confirmation_busy;

    const asking = !!state.mods_disclosure_asking;
    document.getElementById("disclosureCancelBtn").textContent = asking ? "Cancel" : "Close";
    document.getElementById("disclosureContinueBtn").classList.toggle("hidden", !asking);

    document.getElementById("modConfirmTitle").textContent = state.mod_confirm_title || "Confirm";
    document.getElementById("modConfirmText").textContent = state.mod_confirm_text || "";
    document.getElementById("modConfirmAcceptBtn").textContent = state.mod_confirm_button || "Confirm";

    const elseIn = document.getElementById("modElsewhereInput");
    if (document.activeElement !== elseIn) elseIn.value = state.mod_elsewhere_link || "";
    const busyElse = Boolean(state.mod_elsewhere_working);
    elseIn.disabled = busyElse;
    document.getElementById("modElsewhereLinkBtn").disabled = busyElse;
    document.getElementById("modElsewhereZipBtn").disabled = busyElse;
    document.getElementById("modElsewhereWorking").textContent = state.mod_elsewhere_working || "";
    document.getElementById("modElsewhereError").textContent = state.mod_elsewhere_error || "";

    document.getElementById("replaceVersionText").textContent = state.selected_version_replace_confirmation_text || "";
  }

  window.__DRH_UPDATE__ = (next) => {
    const prevPage = state.active_page;
    state = next;

    // Backdrop art
    const artEl = document.getElementById("backdropArt");
    if (state.home_art?.data_url) {
      if (artEl.dataset.src !== state.home_art.data_url) {
        artEl.dataset.src = state.home_art.data_url;
        artEl.style.backgroundImage = `url("${state.home_art.data_url}")`;
      }
      artEl.classList.add("loaded");
    } else {
      artEl.classList.remove("loaded");
    }

    // HUD
    document.getElementById("hudVersion").textContent = `v${state.launcher_version || "0.6.7"} • Obsidian Forge`;
    document.getElementById("aboutVersion").textContent = state.launcher_version || "0.6.7";
    const steamPill = document.getElementById("steamPlayersPill");
    document.getElementById("steamPlayersText").textContent = state.steam_players_count || "Steam";
    steamPill.title = state.steam_players_detail || "";

    const updBtn = document.getElementById("launcherUpdateBtn");
    updBtn.classList.toggle("hidden", !state.launcher_update_visible);
    updBtn.title = state.launcher_update_status || "";
    updBtn.disabled = !state.launcher_update_action_enabled;
    document.getElementById("launcherUpdateBtnText").textContent = state.launcher_update_action_text || "Update Launcher";

    // Dock badge & page visibility
    updateDockAndPages(Number(state.active_page ?? 0), prevPage !== state.active_page);
    const badge = document.getElementById("dockModsBadge");
    const showBadge = state.mods_badge && state.mods_badge_kind !== "none";
    badge.classList.toggle("hidden", !showBadge);
    badge.textContent = state.mods_badge || "";

    // Page Error Banner
    const hasErr = state.page_error && Number(state.page_error_page) === Number(state.active_page);
    document.getElementById("globalErrorBanner").classList.toggle("hidden", !hasErr);
    document.getElementById("globalErrorText").textContent = state.page_error || "";

    // HOME
    document.getElementById("homeInstallStatus").textContent = state.install_status || "";
    const verEl = document.getElementById("homeVersionStatus");
    verEl.textContent = state.version_status || "";
    verEl.classList.toggle("hidden", !state.version_status);

    const sup = document.getElementById("homeSupportText");
    sup.textContent = state.home_support_text || "";
    sup.className = `hero-support ${state.home_support_kind || "neutral"}`;

    const gbDetected = !!state.game_booster_detected;
    document.getElementById("homeGameBoosterBanner").classList.toggle("hidden", !gbDetected);
    document.getElementById("modsGameBoosterBanner").classList.toggle("hidden", !gbDetected);

    const playBtn = document.getElementById("homePlayBtn");
    const isRunning = (state.install_action_text || "").toLowerCase().includes("stop");
    if (gbDetected && !isRunning) {
      document.getElementById("homePlayText").textContent = "Disinstalla game_booster";
      playBtn.disabled = true;
    } else {
      document.getElementById("homePlayText").textContent = state.install_action_text || "Play";
      playBtn.disabled = !state.install_action_enabled;
    }
    playBtn.classList.toggle("running", isRunning);

    const chkBtn = document.getElementById("homeCheckUpdatesBtn");
    chkBtn.textContent = state.update_check_text || "Check for updates";
    chkBtn.disabled = !state.update_check_enabled;

    const progTrack = document.getElementById("homeProgressTrack");
    const progFill = document.getElementById("homeProgressFill");
    progTrack.classList.toggle("hidden", !state.home_busy);
    if (state.home_busy) {
      const pct = Number(state.home_progress ?? -1);
      if (pct >= 0) {
        progFill.classList.remove("indeterminate");
        progFill.style.width = `${Math.min(100, Math.max(0, pct * 100)).toFixed(1)}%`;
      } else {
        progFill.classList.add("indeterminate");
      }
    }

    const partsWrap = document.getElementById("homeLaunchParts");
    partsWrap.innerHTML = (state.home_launch_parts || [])
      .map((p, idx) => `<button class="hero-chip" data-part-idx="${idx}">${esc(p.text)}</button>`)
      .join("");
    partsWrap.querySelectorAll(".hero-chip").forEach((el) => {
      el.addEventListener("click", () => {
        const p = state.home_launch_parts[Number(el.dataset.partIdx)];
        if (!p) return;
        const extra = {};
        if (p.page === 2 && p.version) {
          extra.wanted_drh_version = p.version;
          extra.reveal_drh_version = true;
        }
        navigateTo(p.page, extra);
      });
    });

    // Home Notice
    const hasNotice = Number(state.home_notice_count ?? 0) > 0;
    document.getElementById("homeNoticeCard").classList.toggle("hidden", !hasNotice);
    if (hasNotice) {
      document.getElementById("homeNoticeText").textContent = state.home_notice_text || "";
      document.getElementById("homeNoticeDetail").textContent = state.home_notice_detail || "";
      document.getElementById("homeNoticeLinkRow").classList.toggle("hidden", !state.home_notice_has_link);
      document.getElementById("homeNoticeLinkPrefix").textContent = state.home_notice_link_prefix || "";
      document.getElementById("homeNoticeLinkBtn").textContent = state.home_notice_link_label || "";
      document.getElementById("homeNoticeLinkSuffix").textContent = state.home_notice_link_suffix || "";

      const actBtn = document.getElementById("homeNoticeActionBtn");
      actBtn.classList.toggle("hidden", !state.home_notice_action_label);
      actBtn.textContent = state.home_notice_action_label || "";

      const disBtn = document.getElementById("homeNoticeDismissBtn");
      disBtn.classList.toggle("hidden", !state.home_notice_dismissible);
      disBtn.textContent = state.home_notice_dismiss_label || "Hide";

      const dots = document.getElementById("homeNoticeDots");
      const nCount = Number(state.home_notice_count ?? 0);
      dots.classList.toggle("hidden", nCount <= 1);
      dots.innerHTML = Array.from({ length: nCount }, (_, i) =>
        `<button class="notice-dot ${i === Number(state.home_notice_index) ? "active" : ""}" data-nidx="${i}"></button>`
      ).join("");
      dots.querySelectorAll(".notice-dot").forEach((d) => {
        d.addEventListener("click", () => call("select_home_notice", [Number(d.dataset.nidx)]));
      });
    }

    // Home Bento summary
    document.getElementById("homePerfPresetTag").textContent = state.perf_preset_label || "Custom";
    document.getElementById("homePerfSummary").textContent = state.perf_active_summary || "4K Textures";
    document.getElementById("homeModsBadgeTag").textContent = `${state.mods_enabled_count ?? 0} / ${state.mods_installed_count ?? 0} active`;
    document.getElementById("homeReinstallBtn").disabled = !state.reinstall_current_enabled;
    document.getElementById("homeReinstallBtn").textContent = state.reinstall_current_text || "Reinstall current";
    document.getElementById("homeRestoreBtn").disabled = !state.restore_previous_enabled;
    document.getElementById("homeRestoreBtn").textContent = state.restore_previous_text || "Restore previous";

    // PERFORMANCE
    document.getElementById("perfHardwareSummary").textContent = state.perf_hardware_summary || "";
    document.getElementById("perfHardwareRec").textContent = state.perf_hardware_recommendation || "";
    document.getElementById("perfActiveLabel").textContent = state.perf_preset_label || "Custom";
    document.getElementById("perfSummaryText").textContent = state.perf_active_summary || "";

    document.querySelectorAll("[data-preset]").forEach((b) => {
      const idx = Number(b.dataset.preset);
      b.classList.toggle("active", idx === Number(state.perf_preset_index));
      b.classList.toggle("recommended", idx > 0 && idx === Number(state.perf_recommended_preset));
    });
    document.querySelectorAll("[data-tex]").forEach((b) => {
      const idx = Number(b.dataset.tex);
      b.classList.toggle("active", idx === Number(state.perf_texture_quality));
      b.classList.toggle("recommended", idx === Number(state.perf_recommended_texture));
    });
    document.querySelectorAll("[data-scale]").forEach((b) => {
      const idx = Number(b.dataset.scale);
      b.classList.toggle("active", idx === Number(state.perf_render_scale));
      b.classList.toggle("recommended", idx === Number(state.perf_recommended_render_scale));
    });
    document.querySelectorAll("[data-threads]").forEach((b) => {
      const t = Number(b.dataset.threads);
      b.classList.toggle("active", t === Number(state.perf_render_threads));
      b.classList.toggle("recommended", t === Number(state.perf_recommended_threads));
    });
    document.querySelectorAll("[data-flag]").forEach((r) => {
      r.querySelector(".switch").classList.toggle("on", !!state[`perf_${r.dataset.flag}`]);
    });
    document.querySelectorAll("[data-cflag]").forEach((r) => {
      r.querySelector(".switch").classList.toggle("on", !!state[`perf_${r.dataset.cflag}`]);
    });
    document.querySelectorAll("[data-eflag]").forEach((r) => {
      r.querySelector(".switch").classList.toggle("on", !!state[`perf_${r.dataset.eflag}`]);
    });
    document.getElementById("perfBinaryPath").textContent = state.perf_custom_binary
      ? `Engine override: ${state.perf_custom_binary}`
      : state.perf_detected_binary
      ? `Optimized engine available: ${state.perf_detected_binary}`
      : "Using installed release executable";
    document.getElementById("perfUseDetectedBtn").classList.toggle(
      "hidden",
      !(state.perf_detected_binary && state.perf_custom_binary !== state.perf_detected_binary)
    );
    document.getElementById("perfClearBinaryBtn").classList.toggle("hidden", !state.perf_custom_binary);

    // ANALYZER
    document.getElementById("analyzerListSummary").textContent = state.analyzer_list_summary || "0 sessions";
    document.getElementById("analyzerCopyBtn").textContent = state.analyzer_copy_label || "Copy Report";
    document.getElementById("analyzerOnlyTelemetryChk").checked = !!state.analyzer_only_telemetry;
    document.getElementById("analyzerDungeonOnlyChk").checked = !!state.analyzer_dungeon_only;
    const anSearch = document.getElementById("analyzerSearchInput");
    if (document.activeElement !== anSearch) anSearch.value = state.analyzer_search || "";

    const df = document.getElementById("analyzerDungeonFilter");
    df.innerHTML = (state.analyzer_dungeon_filter_options || [])
      .map((o, i) => `<option value="${i}" ${i === Number(state.analyzer_dungeon_filter_index) ? "selected" : ""}>${esc(o)}</option>`)
      .join("");

    const vBox = document.getElementById("analyzerVerdictBox");
    vBox.className = "glass-panel verdict-banner " + (state.analyzer_verdict_state > 0 ? "good" : state.analyzer_verdict_state < 0 ? "warn" : "");
    document.getElementById("analyzerVerdictText").textContent = state.analyzer_verdict_text || "No comparison ready.";
    document.getElementById("analyzerDiffMapsPill").classList.toggle("hidden", !state.analyzer_different_maps);

    document.getElementById("anOldTitle").textContent = state.analyzer_old_title || "Old";
    document.getElementById("anNewTitle").textContent = state.analyzer_new_title || "New";
    const metrics = [
      ["Maps / Duration", `${state.analyzer_old_dungeons || "-"} (${state.analyzer_old_duration || "-"})`, `${state.analyzer_new_dungeons || "-"} (${state.analyzer_new_duration || "-"})`, state.analyzer_different_maps ? "Different maps" : "Same maps", 0],
      ["Settings", state.analyzer_old_settings || "Standard / Default", state.analyzer_new_settings || "Standard / Default", state.analyzer_delta_settings || ((state.analyzer_old_settings || "") === (state.analyzer_new_settings || "") ? "Same" : "Changed"), 0],
      ["Avg FPS", state.analyzer_old_avg_fps, state.analyzer_new_avg_fps, state.analyzer_delta_avg_fps, state.analyzer_delta_avg_fps_state],
      ["1% Low FPS", state.analyzer_old_low1_fps, state.analyzer_new_low1_fps, state.analyzer_delta_low1_fps, state.analyzer_delta_low1_fps_state],
      ["Worst Frame", state.analyzer_old_worst_ms, state.analyzer_new_worst_ms, state.analyzer_delta_worst_ms, state.analyzer_delta_worst_ms_state],
      ["Hitches >50ms/min", state.analyzer_old_hitches_50, state.analyzer_new_hitches_50, state.analyzer_delta_hitches_50, state.analyzer_delta_hitches_50_state],
      ["Micro-Hitches", state.analyzer_old_hitches_small, state.analyzer_new_hitches_small, state.analyzer_delta_hitches_small, state.analyzer_delta_hitches_small_state],
      ["Peak Heap RAM", state.analyzer_old_heap_peak, state.analyzer_new_heap_peak, state.analyzer_delta_heap_peak, state.analyzer_delta_heap_peak_state],
      ["Mod CPU Total", state.analyzer_old_mod_total, state.analyzer_new_mod_total, state.analyzer_delta_mod_impact, state.analyzer_delta_mod_impact_state],
    ];
    if ((state.analyzer_old_upload_gc && state.analyzer_old_upload_gc !== "—") || (state.analyzer_new_upload_gc && state.analyzer_new_upload_gc !== "—")) {
      metrics.push(["Upload / GC", state.analyzer_old_upload_gc || "—", state.analyzer_new_upload_gc || "—", "—", 0]);
    }
    if ((state.analyzer_old_spikes && state.analyzer_old_spikes !== "—") || (state.analyzer_new_spikes && state.analyzer_new_spikes !== "—")) {
      metrics.push(["Spike Causes (>50ms)", state.analyzer_old_spikes || "—", state.analyzer_new_spikes || "—", "—", 0]);
    }
    document.getElementById("analyzerMetricRows").innerHTML = metrics
      .map(([lbl, o, n, d, ds]) => {
        const cls = ds > 0 ? "delta-good" : ds < 0 ? "delta-bad" : "delta-flat";
        return `<div class="cmp-row"><div>${esc(lbl)}</div><div>${esc(o || "-")}</div><div>${esc(n || "-")}</div><div class="${cls}">${esc(d || "-")}</div></div>`;
      })
      .join("");
    document.getElementById("anOldHealth").textContent = `OLD Health: ${state.analyzer_old_health || "-"}`;
    document.getElementById("anNewHealth").textContent = `NEW Health: ${state.analyzer_new_health || "-"}`;
    const brk = document.getElementById("anModBreakdown");
    const hasBrk = !!(state.analyzer_old_mod_breakdown || state.analyzer_new_mod_breakdown);
    brk.classList.toggle("hidden", !hasBrk);
    if (hasBrk) {
      brk.innerHTML = `${state.analyzer_old_mod_breakdown ? `<div><strong>OLD:</strong> ${esc(state.analyzer_old_mod_breakdown)}</div>` : ""}${state.analyzer_new_mod_breakdown ? `<div><strong>NEW:</strong> ${esc(state.analyzer_new_mod_breakdown)}</div>` : ""}`;
    }
    renderAnalyzerChart(state.analyzer_old_chart || [], state.analyzer_new_chart || []);

    document.getElementById("analyzerSessionList").innerHTML = (state.analyzer_sessions || [])
      .map((row) => `
        <div class="session-row ${row.is_old ? "old" : ""} ${row.is_new ? "new" : ""}">
          <div>
            <div style="font-weight:700;font-size:13px;">${esc(row.local_time)} • ${esc(row.avg_fps)}</div>
            <div class="muted-text">${esc(row.dungeons)} (${esc(row.duration)})</div>
            <div class="session-settings">${esc(row.settings || "Standard / Default")}</div>
          </div>
          <div class="btn-row">
            <button class="btn btn-sm ${row.is_old ? "btn-warm" : "btn-glass"}" data-an-old="${row.id}">OLD</button>
            <button class="btn btn-sm ${row.is_new ? "btn-warm" : "btn-glass"}" data-an-new="${row.id}">NEW</button>
          </div>
        </div>
      `)
      .join("");
    document.querySelectorAll("[data-an-old]").forEach((b) => b.addEventListener("click", () => call("analyzer_select_old", [Number(b.dataset.anOld)])));
    document.querySelectorAll("[data-an-new]").forEach((b) => b.addEventListener("click", () => call("analyzer_select_new", [Number(b.dataset.anNew)])));

    // OPTIONS
    document.getElementById("optFrameRateNotice").textContent = state.frame_rate_notice || "";
    document.getElementById("optFrameRateControls").classList.toggle("hidden", !state.frame_rate_controls_visible || !!state.frame_rate_in_game);
    document.querySelectorAll("[data-fpsmode]").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.fpsmode) === Number(state.frame_rate_mode));
      b.disabled = !state.frame_rate_supported;
    });
    const fpsPresets = document.getElementById("optFpsPresets");
    fpsPresets.classList.toggle("hidden", Number(state.frame_rate_mode) !== 1);
    fpsPresets.innerHTML = (state.frame_rate_presets || [])
      .map((fps, idx) => `<button class="filter-chip ${Math.round(Number(state.frame_rate_preset_index)) === idx ? "active" : ""}" data-fps-idx="${idx}">${fps} FPS</button>`)
      .join("");
    fpsPresets.querySelectorAll("[data-fps-idx]").forEach((b) => b.addEventListener("click", () => call("select_frame_rate_preset", [Number(b.dataset.fpsIdx)])));

    document.getElementById("optCustomFpsWrap").classList.toggle("hidden", Number(state.frame_rate_mode) !== 2);
    const fpsIn = document.getElementById("optCustomFpsInput");
    if (document.activeElement !== fpsIn) fpsIn.value = state.game_frame_rate || "";
    document.getElementById("optFpsError").textContent = state.game_frame_rate_error || "";

    document.getElementById("optArgsEmptyText").textContent = state.launch_options_empty_text || "";
    document.getElementById("optArgsEmptyText").classList.toggle("hidden", !!state.launch_argument_controls_visible);
    document.getElementById("optArgsControls").classList.toggle("hidden", !state.launch_argument_controls_visible);
    document.querySelectorAll("[data-argsmode]").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.argsmode) === Number(state.launch_arguments_mode));
      b.disabled = !state.launch_argument_modes_enabled;
    });
    const optList = document.getElementById("optLaunchOptionsList");
    optList.classList.toggle("hidden", Number(state.launch_arguments_mode) !== 1);
    optList.innerHTML = (state.launch_options || [])
      .map((o, i) => `
        <div class="toggle-row" data-opt-idx="${i}" data-opt-checked="${o.checked}">
          <div><div class="toggle-title">${esc(o.name)} <code>${esc(o.flag)}</code></div></div>
          <div class="switch ${o.checked ? "on" : ""}"><div class="thumb"></div></div>
        </div>
      `)
      .join("");
    optList.querySelectorAll("[data-opt-idx]").forEach((r) => {
      r.addEventListener("click", () => call("toggle_launch_option", [Number(r.dataset.optIdx), r.dataset.optChecked !== "true"]));
    });
    document.getElementById("optCustomArgsWrap").classList.toggle("hidden", Number(state.launch_arguments_mode) !== 2);
    const customArgsIn = document.getElementById("optCustomArgsInput");
    if (document.activeElement !== customArgsIn) customArgsIn.value = state.custom_game_args || "";
    const preLaunchIn = document.getElementById("optPreLaunchInput");
    if (document.activeElement !== preLaunchIn) preLaunchIn.value = state.pre_launch_command || "";
    document.getElementById("optPreLaunchError").textContent = state.pre_launch_command_error || "";

    // MODS
    const mPage = Number(state.mods_page ?? 0);
    document.getElementById("modsTabInstalled").textContent = state.mods_installed_tab_text || "Installed";
    document.getElementById("modsTabCatalog").textContent = state.mods_catalog_tab_text || "Catalog";
    document.getElementById("modsTabInstalled").classList.toggle("active", mPage === 0);
    document.getElementById("modsTabCatalog").classList.toggle("active", mPage === 1);
    document.getElementById("modsUpdateAllBtn").classList.toggle("hidden", !(Number(state.mods_updates ?? 0) > 0));
    document.getElementById("modsErrorBanner").classList.toggle("hidden", !state.mods_error);
    document.getElementById("modsErrorText").textContent = state.mods_error || "";

    const mSearch = document.getElementById("modsSearchInput");
    if (document.activeElement !== mSearch) mSearch.value = state.mod_search || "";
    const mSort = document.getElementById("modsSortSelect");
    mSort.innerHTML = (state.mod_sort_names || [])
      .map((s, i) => `<option value="${i}" ${i === Number(state.mod_sort) ? "selected" : ""}>${esc(s)}</option>`)
      .join("");

    document.getElementById("modsHideInstalledWrap").classList.toggle("hidden", mPage !== 1);
    document.getElementById("modsHideDisabledWrap").classList.toggle("hidden", mPage !== 0);
    document.getElementById("modsHideInstalledChk").checked = !!state.mods_hide_installed;
    document.getElementById("modsHideDisabledChk").checked = !!state.mods_hide_disabled;
    document.getElementById("modsFilterChips").classList.toggle("hidden", mPage !== 0);
    document.getElementById("modsEnableAllBtn").classList.toggle("hidden", mPage !== 0);
    document.getElementById("modsDisableAllBtn").classList.toggle("hidden", mPage !== 0);

    const fLabels = [
      `All (${state.mods_installed_count ?? 0})`,
      `Enabled (${state.mods_enabled_count ?? 0})`,
      "Disabled",
      Number(state.mods_updates ?? 0) > 0 ? `Updates (${state.mods_updates})` : "Updates",
      "Local / Zip",
    ];
    document.getElementById("modsFilterChips").innerHTML = fLabels
      .map((lbl, idx) => `<button class="filter-chip ${idx === Number(state.mod_installed_filter) ? "active" : ""}" data-mf="${idx}">${esc(lbl)}</button>`)
      .join("");
    document.querySelectorAll("[data-mf]").forEach((b) => b.addEventListener("click", () => call("mod_filter_selected", [Number(b.dataset.mf)])));

    document.getElementById("modsRunText").textContent = state.mods_run_text || "";
    document.getElementById("modsIndexStatus").textContent = state.mods_index_status || "";

    const modsList = document.getElementById("modsList");
    const mods = state.mod_entries || [];
    if (!mods.length) {
      modsList.innerHTML = `<div class="glass-panel section-card span-12"><p class="muted-text">${esc(state.mod_list_empty_text || "No mods found.")}</p></div>`;
    } else {
      modsList.innerHTML = mods
        .map((m, idx) => `
          <div class="mod-card" data-mod-idx="${idx}">
            <div class="mod-card-head">
              <div>
                <div class="mod-card-title">${esc(m.name)} <span class="muted-text">${esc(m.version)}</span></div>
                <div class="mod-card-meta">${esc(m.author || m.owner)}${m.downloads ? ` • ${esc(m.downloads)}` : ""}</div>
              </div>
              ${mPage === 0
                ? `<div class="switch ${m.enabled ? "on" : ""}" data-mod-toggle="${idx}"><div class="thumb"></div></div>`
                : `<button class="btn ${m.status === "Installed" ? "btn-glass" : "btn-warm"} btn-xs" ${m.status === "Installed" ? "disabled" : ""} data-mod-install="${idx}">${m.status === "Installed" ? "Installed" : "Install"}</button>`}
            </div>
            <div class="mod-card-summary">${esc(m.summary)}</div>
            <div class="mod-card-foot">
              <div class="tag-row">
                ${m.status ? `<span class="tag-pill tag-${m.status_kind || "muted"}">${esc(m.status)}</span>` : ""}
                ${(m.tags || []).slice(0, 2).map((t) => `<span class="tag-pill tag-muted" title="${esc(t.tooltip)}">${esc(t.text)}</span>`).join("")}
              </div>
              <div class="btn-row">
                ${mPage === 0 && m.orderable ? `
                  <button class="btn btn-ghost btn-xs" ${!m.can_move_up ? "disabled" : ""} data-mod-move="${idx}" data-delta="-1">↑</button>
                  <button class="btn btn-ghost btn-xs" ${!m.can_move_down ? "disabled" : ""} data-mod-move="${idx}" data-delta="1">↓</button>` : ""}
                ${mPage === 0 ? `<button class="btn btn-danger-ghost btn-xs" data-mod-uninstall="${idx}">Uninstall</button>` : ""}
              </div>
            </div>
          </div>
        `)
        .join("");

      modsList.querySelectorAll("[data-mod-idx]").forEach((card) => {
        card.addEventListener("click", (e) => {
          if (e.target.closest("[data-mod-toggle], [data-mod-move], [data-mod-install], [data-mod-uninstall]")) return;
          call("select_mod", [Number(card.dataset.modIdx)]);
        });
      });
      modsList.querySelectorAll("[data-mod-toggle]").forEach((sw) => {
        sw.addEventListener("click", (e) => {
          e.stopPropagation();
          call("toggle_mod", [Number(sw.dataset.modToggle)]);
        });
      });
      modsList.querySelectorAll("[data-mod-install]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          call("toggle_mod", [Number(btn.dataset.modInstall)]);
        });
      });
      modsList.querySelectorAll("[data-mod-uninstall]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          const idx = Number(btn.dataset.modUninstall);
          call("select_mod", [idx]);
          setVals({ mod_detail_open: false });
          call("mod_uninstall");
        });
      });
      modsList.querySelectorAll("[data-mod-move]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          call("move_mod", [Number(btn.dataset.modMove), Number(btn.dataset.delta)]);
        });
      });
    }

    // Mod Detail Drawer
    document.getElementById("modDrawerBackdrop").classList.toggle("hidden", !state.mod_detail_open);
    if (state.mod_detail_open) {
      document.getElementById("modDetailTitle").textContent = state.selected_mod_title || "";
      document.getElementById("modDetailMeta").textContent = [state.selected_mod_author, state.selected_mod_owner, state.selected_mod_stats].filter(Boolean).join(" • ");
      document.getElementById("modDetailDesc").textContent = state.selected_mod_description || "";
      document.getElementById("modDetailTags").innerHTML = (state.selected_mod_tags || [])
        .map((t) => `<span class="tag-pill tag-${t.kind === "problem" ? "problem" : "muted"}" title="${esc(t.tooltip)}">${esc(t.text)}</span>`)
        .join("");
      const pBtn = document.getElementById("modDetailPrimaryBtn");
      pBtn.textContent = state.selected_mod_primary_text || "Action";
      pBtn.disabled = !state.selected_mod_primary_enabled;
      pBtn.classList.toggle("hidden", !state.selected_mod_primary_text);
      const uBtn = document.getElementById("modDetailUpdateBtn");
      uBtn.textContent = state.selected_mod_update_text || "Update";
      uBtn.classList.toggle("hidden", !state.selected_mod_update_text);
      document.getElementById("modDetailUninstallBtn").classList.toggle("hidden", !state.selected_mod_uninstall_visible);
      document.getElementById("modDetailFolderBtn").classList.toggle("hidden", !state.selected_mod_folder_visible);
      document.getElementById("modDetailRepoBtn").disabled = !state.selected_mod_repository_enabled;
      renderMarkdownBlocks(document.getElementById("modDetailBlocks"), state.selected_mod_blocks);
    }

    // VERSIONS
    const vSrc = Number(state.version_history_page ?? 0);
    document.getElementById("verTabDrh").textContent = state.drh_version_list_label || "DRH releases";
    document.getElementById("verTabLauncher").textContent = state.launcher_version_list_label || "DRH Launcher releases";
    document.getElementById("verTabDrh").classList.toggle("active", vSrc === 0);
    document.getElementById("verTabLauncher").classList.toggle("active", vSrc === 1);
    document.getElementById("verRefreshBtn").disabled = !state.refresh_version_history_enabled;

    const entries = vSrc === 0 ? (state.drh_version_entries || []) : (state.launcher_version_entries || []);
    const selVerIdx = vSrc === 0 ? Number(state.selected_drh_version_index) : Number(state.selected_launcher_version_index);
    const verList = document.getElementById("verList");
    verList.innerHTML = state.version_history_loading && !entries.length
      ? `<p class="muted-text">Loading release history...</p>`
      : entries
          .map((v, idx) => `
            <button class="ver-item ${idx === selVerIdx ? "active" : ""}" data-vidx="${idx}">
              <div class="ver-title"><span>${esc(v.title)}</span>${v.status ? `<span class="tag-pill tag-${v.status_kind === "owned" ? "gold" : v.status_kind === "attention" ? "fire" : "muted"}">${esc(v.status)}</span>` : ""}</div>
              <div class="ver-detail">${esc(v.detail)}</div>
            </button>
          `)
          .join("");
    verList.querySelectorAll("[data-vidx]").forEach((b) => {
      b.addEventListener("click", () => {
        call(vSrc === 0 ? "select_drh_version" : "select_launcher_version", [Number(b.dataset.vidx)]);
      });
    });

    document.getElementById("verSelectedTitle").textContent = state.selected_version_title || "No release selected";
    document.getElementById("verSelectedDetail").textContent = state.selected_version_detail || "";
    document.getElementById("verOpenReleaseBtn").disabled = !state.selected_version_release_enabled;
    const vAct = document.getElementById("verActionBtn");
    vAct.classList.toggle("hidden", vSrc !== 0);
    vAct.textContent = state.selected_version_action_text || "Install";
    vAct.disabled = !state.selected_version_action_enabled;
    renderMarkdownBlocks(document.getElementById("verChangelogBody"), state.selected_version_changelog_blocks);

    // SETTINGS & LOGS
    renderSettingsTabs();
    renderSettingsGeneral();

    const lSrc = Number(state.log_source ?? 0);
    document.getElementById("logSrcLauncher").classList.toggle("active", lSrc === 0);
    document.getElementById("logSrcGame").classList.toggle("active", lSrc === 1);
    document.getElementById("logMetaText").textContent = state.log_meta || "";
    document.getElementById("logHideHaxeWrap").classList.toggle("hidden", lSrc !== 1);
    document.getElementById("logHideHaxeChk").checked = !!state.hide_haxe_iteratee_log_lines;
    document.getElementById("logOpenFolderBtn").disabled = !state.open_logs_folder_enabled;
    document.getElementById("logOpenSelectedBtn").classList.toggle("hidden", lSrc !== 1);
    document.getElementById("logOpenSelectedBtn").disabled = !state.selected_game_log_enabled;
    document.getElementById("logRefreshBtn").disabled = !(state.open_logs_folder_enabled && state.refresh_logs_enabled);

    const picker = document.getElementById("logSessionPicker");
    picker.classList.toggle("hidden", lSrc !== 1);
    if (lSrc === 1) {
      picker.innerHTML = (state.game_log_sessions || [])
        .map((s, idx) => `
          <button class="ver-item ${idx === Number(state.selected_game_log_index) ? "active" : ""}" data-gsess="${idx}">
            <div class="ver-title">${esc(s.title)}</div>
            <div class="ver-detail">${esc(s.detail)}</div>
          </button>
        `)
        .join("");
      picker.querySelectorAll("[data-gsess]").forEach((b) => {
        b.addEventListener("click", () => call("select_game_log", [Number(b.dataset.gsess)]));
      });
    }

    const logViewer = document.getElementById("logViewer");
    const lines = state.log_lines || [];
    const sig = `${lSrc}:${state.selected_game_log_index}:${lines.length}:${lines[0]?.text || ""}:${lines[lines.length - 1]?.text || ""}`;
    if (logViewer.dataset.sig !== sig) {
      logViewer.dataset.sig = sig;
      logViewer.innerHTML = lines
        .map((l) => `<div class="log-line" style="color:${esc(l.color || "#e2e8f0")}">${esc(l.text)}</div>`)
        .join("");
      if (lSrc === 0) logViewer.scrollTop = logViewer.scrollHeight;
    }

    renderModals();
  };

  let chartCache = { oldPts: [], newPts: [], xOf: null };
  function renderAnalyzerChart(oldPts, newPts) {
    const card = document.getElementById("analyzerChartCard");
    const canvas = document.getElementById("analyzerChartCanvas");
    const tip = document.getElementById("analyzerChartTooltip");
    if (!card || !canvas) return;
    const hasData = (newPts && newPts.length > 0) || (oldPts && oldPts.length > 0);
    card.classList.toggle("hidden", !hasData);
    if (!hasData) return;

    const dpr = window.devicePixelRatio || 1;
    const rect = canvas.getBoundingClientRect();
    const cssW = Math.max(320, rect.width || card.clientWidth - 36 || 680);
    const cssH = 190;
    canvas.width = Math.round(cssW * dpr);
    canvas.height = Math.round(cssH * dpr);
    canvas.style.height = `${cssH}px`;
    const ctx = canvas.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssW, cssH);

    const padL = 44, padR = 16, padT = 14, padB = 26;
    const plotW = cssW - padL - padR;
    const plotH = cssH - padT - padB;
    const allPts = [...(oldPts || []), ...(newPts || [])];
    const maxMin = Math.max(1, ...allPts.map((p) => Number(p.minute) || 0));
    const rawMaxFps = Math.max(60, ...allPts.map((p) => Math.max(Number(p.avg_fps) || 0, Number(p.low1_fps) || 0)));
    const maxFps = Math.ceil(rawMaxFps / 50) * 50;

    const xOf = (m) => padL + (m / maxMin) * plotW;
    const yOf = (f) => padT + plotH - (Math.max(0, Math.min(maxFps, f)) / maxFps) * plotH;

    ctx.font = "11px Hack, monospace";
    ctx.textAlign = "right";
    ctx.textBaseline = "middle";
    for (let i = 0; i <= 4; i++) {
      const f = (maxFps / 4) * i;
      const y = yOf(f);
      ctx.strokeStyle = "rgba(255,255,255,0.07)";
      ctx.lineWidth = 1;
      ctx.beginPath(); ctx.moveTo(padL, y); ctx.lineTo(cssW - padR, y); ctx.stroke();
      ctx.fillStyle = "rgba(255,255,255,0.45)";
      ctx.fillText(`${Math.round(f)}`, padL - 7, y);
    }
    ctx.textAlign = "center";
    ctx.textBaseline = "top";
    const xTicks = Math.min(6, Math.max(2, Math.round(maxMin)));
    for (let i = 0; i <= xTicks; i++) {
      const m = (maxMin / xTicks) * i;
      ctx.fillStyle = "rgba(255,255,255,0.42)";
      ctx.fillText(`${m.toFixed(m < 2 ? 1 : 0)}m`, xOf(m), cssH - padB + 7);
    }

    const drawSeries = (pts, key, color, width, dash, fill) => {
      if (!pts || pts.length === 0) return;
      ctx.save();
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.lineJoin = "round";
      ctx.lineCap = "round";
      if (dash) ctx.setLineDash(dash);
      ctx.beginPath();
      pts.forEach((p, idx) => {
        const x = xOf(Number(p.minute) || 0);
        const y = yOf(Number(p[key]) || 0);
        if (idx === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      });
      ctx.stroke();
      if (fill && pts.length > 1) {
        const grad = ctx.createLinearGradient(0, padT, 0, padT + plotH);
        grad.addColorStop(0, "rgba(240,122,55,0.22)");
        grad.addColorStop(1, "rgba(240,122,55,0.01)");
        ctx.lineTo(xOf(Number(pts[pts.length - 1].minute) || 0), padT + plotH);
        ctx.lineTo(xOf(Number(pts[0].minute) || 0), padT + plotH);
        ctx.closePath();
        ctx.fillStyle = grad;
        ctx.fill();
      }
      if (pts.length === 1) {
        ctx.fillStyle = color;
        ctx.beginPath(); ctx.arc(xOf(Number(pts[0].minute) || 0), yOf(Number(pts[0][key]) || 0), 3.5, 0, Math.PI * 2); ctx.fill();
      }
      ctx.restore();
    };

    drawSeries(oldPts, "avg_fps", "rgba(56,189,248,0.8)", 1.75, [5, 4], false);
    drawSeries(newPts, "avg_fps", "#f07a37", 2.3, null, true);
    drawSeries(newPts, "low1_fps", "#f2b64a", 1.8, null, false);

    (newPts || []).forEach((p) => {
      if ((Number(p.hitches) || 0) > 0) {
        const x = xOf(Number(p.minute) || 0);
        const y = yOf(Number(p.low1_fps) || 0);
        ctx.fillStyle = "rgba(255,107,122,0.9)";
        ctx.beginPath(); ctx.arc(x, y, Math.min(5, 2.5 + Number(p.hitches) * 0.12), 0, Math.PI * 2); ctx.fill();
      }
    });

    chartCache = { oldPts: oldPts || [], newPts: newPts || [], xOf };
    if (!canvas.dataset.bound) {
      canvas.dataset.bound = "1";
      canvas.addEventListener("mousemove", (e) => {
        const pts = chartCache.newPts.length ? chartCache.newPts : chartCache.oldPts;
        if (!pts.length || !chartCache.xOf) return;
        const br = canvas.getBoundingClientRect();
        const mx = e.clientX - br.left;
        let best = pts[0], bestDist = Infinity;
        for (const p of pts) {
          const d = Math.abs(chartCache.xOf(Number(p.minute) || 0) - mx);
          if (d < bestDist) { bestDist = d; best = p; }
        }
        const label = chartCache.newPts.length ? "NEW" : "OLD";
        tip.innerHTML = `<strong>${label} · ${Number(best.minute).toFixed(1)}m (${esc(best.zone || "Town")})</strong><br/>Avg: <b>${Number(best.avg_fps).toFixed(1)} FPS</b> · 1% Low: <b>${Number(best.low1_fps).toFixed(1)} FPS</b><br/>Worst: ${best.worst_ms} ms · Hitches &gt;50ms: ${best.hitches}`;
        tip.classList.remove("hidden");
        const tx = Math.min(br.width - 210, Math.max(8, mx + 12));
        tip.style.left = `${tx}px`;
        tip.style.top = `10px`;
      });
      canvas.addEventListener("mouseleave", () => tip.classList.add("hidden"));
    }
  }

  post({ kind: "ready" });
})();
