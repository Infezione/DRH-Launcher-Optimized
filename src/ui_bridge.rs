//! WebView2 UI bridge (`wry` + `tao`) exposing a Slint-compatible surface so
//! the launcher's existing backend modules and unit tests operate unmodified.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::io::Cursor;
use std::pin::Pin;
use std::rc::{Rc, Weak as StdWeak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use std::time::{Duration, Instant};

use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use serde::Serialize;
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use wry::http::{Response, StatusCode, header};
use wry::{WebContext, WebView, WebViewBuilder};

pub type SharedString = String;
pub type PlatformError = String;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Brush(pub String);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub fn from_rgb_u8(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

impl From<Color> for Brush {
    fn from(color: Color) -> Self {
        Self(format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StyledText {
    pub markdown: String,
    pub plain: String,
    pub links: Vec<String>,
}

impl StyledText {
    pub fn from_plain_text(text: &str) -> Self {
        Self {
            markdown: text.to_string(),
            plain: text.to_string(),
            links: Vec::new(),
        }
    }

    pub fn from_markdown(text: &str) -> Result<Self, ()> {
        let mut plain = String::with_capacity(text.len());
        let mut links = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        plain.push(next);
                    }
                }
                '[' => {
                    let mut label = String::new();
                    let mut closed = false;
                    while let Some(ch) = chars.next() {
                        if ch == ']' {
                            closed = true;
                            break;
                        }
                        if ch == '\\'
                            && let Some(esc) = chars.next()
                        {
                            label.push(esc);
                            continue;
                        }
                        label.push(ch);
                    }
                    if closed && chars.peek() == Some(&'(') {
                        chars.next();
                        let mut url = String::new();
                        for ch in chars.by_ref() {
                            if ch == ')' {
                                break;
                            }
                            url.push(ch);
                        }
                        plain.push_str(&label);
                        if !url.is_empty() {
                            links.push(url);
                        }
                    } else {
                        plain.push('[');
                        plain.push_str(&label);
                        if closed {
                            plain.push(']');
                        }
                    }
                }
                '*' | '~' => {
                    if chars.peek() == Some(&c) {
                        chars.next();
                    }
                }
                '`' => {}
                _ => plain.push(c),
            }
        }
        Ok(Self {
            markdown: text.to_string(),
            plain,
            links,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb8Pixel {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Clone, Debug, Default)]
pub struct SharedPixelBuffer<T> {
    width: u32,
    height: u32,
    raw: Vec<u8>,
    _marker: std::marker::PhantomData<T>,
}

impl SharedPixelBuffer<Rgb8Pixel> {
    pub fn clone_from_slice(slice: &[u8], width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            raw: slice.to_vec(),
            _marker: std::marker::PhantomData,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn as_slice(&self) -> &[Rgb8Pixel] {
        // SAFETY: Rgb8Pixel is #[repr(C)] with 3 u8 fields, alignment 1.
        let count = self.raw.len() / 3;
        unsafe { std::slice::from_raw_parts(self.raw.as_ptr().cast::<Rgb8Pixel>(), count) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Image {
    pub data_url: String,
}

impl Image {
    pub fn from_rgb8(buffer: SharedPixelBuffer<Rgb8Pixel>) -> Self {
        if buffer.width == 0 || buffer.height == 0 || buffer.raw.is_empty() {
            return Self::default();
        }
        let mut encoded = Vec::new();
        let mut cursor = Cursor::new(&mut encoded);
        let mut encoder = JpegEncoder::new_with_quality(&mut cursor, 84);
        if encoder
            .encode(
                &buffer.raw,
                buffer.width,
                buffer.height,
                image::ExtendedColorType::Rgb8,
            )
            .is_ok()
        {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded);
            Self {
                data_url: format!("data:image/jpeg;base64,{b64}"),
            }
        } else {
            Self::default()
        }
    }
}

pub trait Model: 'static {
    type Data;
    fn row_count(&self) -> usize;
    fn row_data(&self, row: usize) -> Option<Self::Data>;
}

#[derive(Clone, Debug)]
pub struct VecModel<T> {
    items: Rc<RefCell<Vec<T>>>,
}

impl<T: 'static> Default for VecModel<T> {
    fn default() -> Self {
        Self {
            items: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

impl<T: 'static> From<Vec<T>> for VecModel<T> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items: Rc::new(RefCell::new(items)),
        }
    }
}

impl<T: Clone + 'static> Model for VecModel<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        self.items.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.items.borrow().get(row).cloned()
    }
}

#[derive(Clone)]
pub struct ModelRc<T>(Rc<dyn Model<Data = T>>);

impl<T: std::fmt::Debug + 'static> std::fmt::Debug for ModelRc<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for idx in 0..self.row_count() {
            if let Some(item) = self.row_data(idx) {
                list.entry(&item);
            }
        }
        list.finish()
    }
}

impl<T: 'static> Model for ModelRc<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        self.0.row_count()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.0.row_data(row)
    }
}

impl<T: Clone + 'static> Default for ModelRc<T> {
    fn default() -> Self {
        Self(Rc::new(VecModel::<T>::default()))
    }
}

impl<T: 'static> ModelRc<T> {
    pub fn new(model: impl Model<Data = T>) -> Self {
        Self(Rc::new(model))
    }

    pub fn row_count(&self) -> usize {
        self.0.row_count()
    }

    pub fn row_data(&self, row: usize) -> Option<T> {
        self.0.row_data(row)
    }

    pub fn iter(&self) -> ModelIter<'_, T> {
        ModelIter {
            model: self,
            index: 0,
            len: self.row_count(),
        }
    }
}

impl<T: Clone + Serialize + 'static> Serialize for ModelRc<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let len = self.row_count();
        let mut seq = serializer.serialize_seq(Some(len))?;
        for idx in 0..len {
            if let Some(item) = self.row_data(idx) {
                seq.serialize_element(&item)?;
            }
        }
        seq.end()
    }
}

pub struct ModelIter<'a, T> {
    model: &'a ModelRc<T>,
    index: usize,
    len: usize,
}

impl<'a, T: 'static> Iterator for ModelIter<'a, T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.len {
            return None;
        }
        let item = self.model.row_data(self.index);
        self.index += 1;
        item
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusKind {
    #[default]
    Neutral,
    Owned,
    Attention,
    Problem,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NavBadgeKind {
    #[default]
    None,
    Problem,
    Attention,
    Discover,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModTagKind {
    #[default]
    Info,
    Warning,
    Risk,
    Problem,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HomeLaunchPart {
    pub text: SharedString,
    pub page: i32,
    pub version: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LaunchOptionView {
    pub name: SharedString,
    pub flag: SharedString,
    pub checked: bool,
    pub in_game: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LogLineView {
    pub text: SharedString,
    pub color: Brush,
    pub continuation: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GameSessionView {
    pub id: SharedString,
    pub title: SharedString,
    pub detail: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AnalyzerSessionRow {
    pub id: i32,
    pub local_time: SharedString,
    pub dungeons: SharedString,
    pub duration: SharedString,
    pub avg_fps: SharedString,
    pub settings: SharedString,
    pub health_level: i32,
    pub has_telemetry: bool,
    pub is_old: bool,
    pub is_new: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AnalyzerChartPoint {
    pub minute: f32,
    pub avg_fps: f32,
    pub low1_fps: f32,
    pub hitches: i32,
    pub worst_ms: i32,
    pub zone: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VersionEntryView {
    pub title: SharedString,
    pub detail: SharedString,
    pub status: SharedString,
    pub status_kind: StatusKind,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ModTagView {
    pub text: SharedString,
    pub tooltip: SharedString,
    pub kind: ModTagKind,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ModCardView {
    pub name: SharedString,
    pub version: SharedString,
    pub summary: SharedString,
    pub author: SharedString,
    pub owner: SharedString,
    pub uses: ModTagView,
    pub tags: ModelRc<ModTagView>,
    pub status: SharedString,
    pub status_kind: StatusKind,
    pub downloads: SharedString,
    pub downloads_tip: SharedString,
    pub date: SharedString,
    pub is_new: bool,
    pub enabled: bool,
    pub orderable: bool,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MarkdownBlockView {
    pub text: StyledText,
    pub kind: i32,
    pub target: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseRequestResponse {
    HideWindow,
    KeepWindowShown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerMode {
    SingleShot,
    Repeated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventLoopError {
    EventLoopTerminated,
}

impl std::fmt::Display for EventLoopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "event loop terminated")
    }
}

enum UserEvent {
    Invoke,
    Ipc,
    WakeTasks,
    FlushUi,
    SuspendUi,
    ResumeUi,
    Quit,
}

static EVENT_PROXY: OnceLock<Mutex<Option<EventLoopProxy<UserEvent>>>> = OnceLock::new();
static EVENT_LOOP_ALIVE: AtomicBool = AtomicBool::new(false);
static PENDING_INVOKES: OnceLock<Mutex<VecDeque<Box<dyn FnOnce() + Send>>>> = OnceLock::new();
static PENDING_IPC: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static READY_TASK_IDS: OnceLock<Mutex<Vec<u64>>> = OnceLock::new();

fn proxy_slot() -> &'static Mutex<Option<EventLoopProxy<UserEvent>>> {
    EVENT_PROXY.get_or_init(|| Mutex::new(None))
}

fn pending_invokes() -> &'static Mutex<VecDeque<Box<dyn FnOnce() + Send>>> {
    PENDING_INVOKES.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn pending_ipc() -> &'static Mutex<VecDeque<String>> {
    PENDING_IPC.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn ready_task_ids() -> &'static Mutex<Vec<u64>> {
    READY_TASK_IDS.get_or_init(|| Mutex::new(Vec::new()))
}

fn send_user_event(event: UserEvent) -> bool {
    let guard = proxy_slot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .as_ref()
        .is_some_and(|proxy| proxy.send_event(event).is_ok())
}

pub fn set_xdg_app_id(_app_id: &str) -> Result<(), PlatformError> {
    Ok(())
}

pub fn invoke_from_event_loop(
    callback: impl FnOnce() + Send + 'static,
) -> Result<(), EventLoopError> {
    if !EVENT_LOOP_ALIVE.load(Ordering::Relaxed) {
        return Err(EventLoopError::EventLoopTerminated);
    }
    pending_invokes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push_back(Box::new(callback));
    if !send_user_event(UserEvent::Invoke) {
        return Err(EventLoopError::EventLoopTerminated);
    }
    Ok(())
}

struct TimerEntry {
    id: u64,
    mode: TimerMode,
    interval: Duration,
    next_fire: Instant,
    active: bool,
    owned: bool,
    callback: Rc<RefCell<dyn FnMut()>>,
}

struct LocalTask {
    id: u64,
    future: Pin<Box<dyn Future<Output = ()>>>,
}

thread_local! {
    static NEXT_TIMER_ID: Cell<u64> = const { Cell::new(1) };
    static TIMERS: RefCell<Vec<TimerEntry>> = RefCell::new(Vec::new());
    static NEXT_TASK_ID: Cell<u64> = const { Cell::new(1) };
    static LOCAL_TASKS: RefCell<Vec<LocalTask>> = RefCell::new(Vec::new());
}

#[derive(Default)]
pub struct Timer {
    id: Cell<Option<u64>>,
}

impl Timer {
    pub fn start(
        &self,
        mode: TimerMode,
        interval: Duration,
        callback: impl FnMut() + 'static,
    ) {
        self.stop();
        let id = NEXT_TIMER_ID.with(|cell| {
            let next = cell.get();
            cell.set(next.wrapping_add(1));
            next
        });
        self.id.set(Some(id));
        let now = Instant::now();
        let cb: Rc<RefCell<dyn FnMut()>> = Rc::new(RefCell::new(callback));
        TIMERS.with(|timers| {
            timers.borrow_mut().push(TimerEntry {
                id,
                mode,
                interval,
                next_fire: now + interval,
                active: true,
                owned: true,
                callback: cb,
            });
        });
        let _ = send_user_event(UserEvent::Invoke);
    }

    pub fn stop(&self) {
        if let Some(id) = self.id.take() {
            TIMERS.with(|timers| {
                timers.borrow_mut().retain(|t| t.id != id);
            });
        }
    }

    pub fn single_shot(duration: Duration, callback: impl FnOnce() + 'static) {
        let id = NEXT_TIMER_ID.with(|cell| {
            let next = cell.get();
            cell.set(next.wrapping_add(1));
            next
        });
        let mut cell_cb = Some(callback);
        let cb: Rc<RefCell<dyn FnMut()>> = Rc::new(RefCell::new(move || {
            if let Some(f) = cell_cb.take() {
                f();
            }
        }));
        TIMERS.with(|timers| {
            timers.borrow_mut().push(TimerEntry {
                id,
                mode: TimerMode::SingleShot,
                interval: duration,
                next_fire: Instant::now() + duration,
                active: true,
                owned: false,
                callback: cb,
            });
        });
        let _ = send_user_event(UserEvent::Invoke);
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn process_due_timers() -> Option<Instant> {
    let now = Instant::now();
    let mut due_callbacks: Vec<Rc<RefCell<dyn FnMut()>>> = Vec::new();
    TIMERS.with(|timers| {
        let mut list = timers.borrow_mut();
        for entry in list.iter_mut() {
            if entry.active && entry.next_fire <= now {
                due_callbacks.push(Rc::clone(&entry.callback));
                match entry.mode {
                    TimerMode::SingleShot => entry.active = false,
                    TimerMode::Repeated => {
                        let step = entry.interval.max(Duration::from_millis(1));
                        entry.next_fire = now + step;
                    }
                }
            }
        }
        list.retain(|entry| entry.active || entry.owned);
    });
    for cb in due_callbacks {
        if let Ok(mut f) = cb.try_borrow_mut() {
            f();
        }
    }
    TIMERS.with(|timers| {
        timers
            .borrow()
            .iter()
            .filter(|e| e.active)
            .map(|e| e.next_fire)
            .min()
    })
}

fn task_waker(task_id: u64) -> Waker {
    unsafe fn clone_waker(data: *const ()) -> RawWaker {
        RawWaker::new(data, &VTABLE)
    }
    unsafe fn wake_waker(data: *const ()) {
        let id = data as usize as u64;
        ready_task_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(id);
        let _ = send_user_event(UserEvent::WakeTasks);
    }
    unsafe fn drop_waker(_data: *const ()) {}

    static VTABLE: RawWakerVTable =
        RawWakerVTable::new(clone_waker, wake_waker, wake_waker, drop_waker);
    let raw = RawWaker::new(task_id as usize as *const (), &VTABLE);
    unsafe { Waker::from_raw(raw) }
}

pub fn spawn_local(future: impl Future<Output = ()> + 'static) -> Result<(), EventLoopError> {
    if !EVENT_LOOP_ALIVE.load(Ordering::Relaxed) {
        return Err(EventLoopError::EventLoopTerminated);
    }
    let id = NEXT_TASK_ID.with(|cell| {
        let next = cell.get();
        cell.set(next.wrapping_add(1));
        next
    });
    let mut boxed = Box::pin(future);
    let waker = task_waker(id);
    let mut cx = Context::from_waker(&waker);
    if matches!(boxed.as_mut().poll(&mut cx), Poll::Pending) {
        LOCAL_TASKS.with(|tasks| {
            tasks.borrow_mut().push(LocalTask { id, future: boxed });
        });
    }
    Ok(())
}

fn poll_ready_local_tasks() {
    let ids = {
        let mut guard = ready_task_ids()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    };
    if ids.is_empty() {
        return;
    }
    LOCAL_TASKS.with(|tasks| {
        let mut pending = std::mem::take(&mut *tasks.borrow_mut());
        let mut keep = Vec::with_capacity(pending.len());
        for mut task in pending.drain(..) {
            if ids.contains(&task.id) {
                let waker = task_waker(task.id);
                let mut cx = Context::from_waker(&waker);
                if matches!(task.future.as_mut().poll(&mut cx), Poll::Pending) {
                    keep.push(task);
                }
            } else {
                keep.push(task);
            }
        }
        *tasks.borrow_mut() = keep;
    });
}

#[derive(Clone, Serialize)]
pub struct AppState {
    pub install_status: SharedString,
    pub version_status: SharedString,
    pub install_action_text: SharedString,
    pub install_action_enabled: bool,
    pub update_check_text: SharedString,
    pub update_check_enabled: bool,
    pub home_support_text: SharedString,
    pub home_launch_parts: ModelRc<HomeLaunchPart>,
    pub home_support_kind: StatusKind,
    pub home_art: Image,
    pub home_busy: bool,
    pub home_progress: f32,
    pub home_notice_text: SharedString,
    pub home_notice_detail: SharedString,
    pub home_notice_count: i32,
    pub home_notice_index: i32,
    pub home_notice_dismissible: bool,
    pub home_notice_dismiss_label: SharedString,
    pub home_notice_action_label: SharedString,
    pub home_notice_has_link: bool,
    pub home_notice_link_prefix: SharedString,
    pub home_notice_link_label: SharedString,
    pub home_notice_link_suffix: SharedString,
    pub home_notice_link_url: SharedString,
    pub steam_players_count: SharedString,
    pub steam_players_detail: SharedString,
    pub log_lines: ModelRc<LogLineView>,
    pub game_log_sessions: ModelRc<GameSessionView>,
    pub game_log_sessions_label: SharedString,
    pub game_log_migration_status: SharedString,
    pub refresh_logs_enabled: bool,
    pub drh_version_entries: ModelRc<VersionEntryView>,
    pub mods_page: i32,
    pub mods_installed_tab_text: SharedString,
    pub mods_catalog_tab_text: SharedString,
    pub mod_entries: ModelRc<ModCardView>,
    pub mod_detail_open: bool,
    pub mod_list_empty_text: SharedString,
    pub mod_search: SharedString,
    pub mods_hide_installed: bool,
    pub mods_hide_disabled: bool,
    pub mod_sort_names: ModelRc<SharedString>,
    pub mod_sort: i32,
    pub mods_busy: bool,
    pub mods_error: SharedString,
    pub page_error: SharedString,
    pub page_error_page: i32,
    pub page_error_retry: bool,
    pub mods_run_text: SharedString,
    pub mods_disclosure_visible: bool,
    pub mods_disclosure_asking: bool,
    pub mods_run_warning: bool,
    pub mod_confirm_visible: bool,
    pub mod_confirm_title: SharedString,
    pub mod_confirm_text: SharedString,
    pub mod_confirm_button: SharedString,
    pub mod_elsewhere_visible: bool,
    pub mod_elsewhere_link: SharedString,
    pub mod_elsewhere_working: SharedString,
    pub mod_elsewhere_error: SharedString,
    pub mods_index_status: SharedString,
    pub mods_updates: i32,
    pub mods_badge: SharedString,
    pub mods_badge_kind: NavBadgeKind,
    pub mod_installed_filter: i32,
    pub mods_installed_count: i32,
    pub mods_enabled_count: i32,
    pub game_booster_detected: bool,
    pub perf_preset_index: i32,
    pub perf_preset_label: SharedString,
    pub perf_texture_quality: i32,
    pub perf_render_scale: i32,
    pub perf_no_filters: bool,
    pub perf_low_vfx: bool,
    pub perf_freeze_bg_anims: bool,
    pub perf_no_prop_shadows: bool,
    pub perf_fast_revive_tint: bool,
    pub perf_crowd_boost: bool,
    pub perf_floater_cap: bool,
    pub perf_quiet_logs: bool,
    pub perf_light_input: bool,
    pub perf_gc_tune: bool,
    pub perf_hide_other_damage: bool,
    pub perf_lighter_ultimates: bool,
    pub perf_telemetry: bool,
    pub perf_high_priority: bool,
    pub perf_render_threads: i32,
    pub perf_custom_binary: SharedString,
    pub perf_detected_binary: SharedString,
    pub perf_active_summary: SharedString,
    pub perf_recommended_preset: i32,
    pub perf_recommended_texture: i32,
    pub perf_recommended_threads: i32,
    pub perf_recommended_render_scale: i32,
    pub perf_hardware_summary: SharedString,
    pub perf_hardware_recommendation: SharedString,
    pub analyzer_sessions: ModelRc<AnalyzerSessionRow>,
    pub analyzer_search: SharedString,
    pub analyzer_only_telemetry: bool,
    pub analyzer_dungeon_only: bool,
    pub analyzer_list_summary: SharedString,
    pub analyzer_has_sessions: bool,
    pub analyzer_dungeon_filter_options: ModelRc<SharedString>,
    pub analyzer_dungeon_filter_index: i32,
    pub analyzer_verdict_text: SharedString,
    pub analyzer_verdict_state: i32,
    pub analyzer_different_maps: bool,
    pub analyzer_copy_label: SharedString,
    pub analyzer_old_title: SharedString,
    pub analyzer_old_duration: SharedString,
    pub analyzer_old_dungeons: SharedString,
    pub analyzer_old_settings: SharedString,
    pub analyzer_old_avg_fps: SharedString,
    pub analyzer_old_low1_fps: SharedString,
    pub analyzer_old_worst_ms: SharedString,
    pub analyzer_old_hitches_50: SharedString,
    pub analyzer_old_hitches_small: SharedString,
    pub analyzer_old_heap_peak: SharedString,
    pub analyzer_old_mod_total: SharedString,
    pub analyzer_old_mod_breakdown: SharedString,
    pub analyzer_old_health: SharedString,
    pub analyzer_old_health_level: i32,
    pub analyzer_new_title: SharedString,
    pub analyzer_new_duration: SharedString,
    pub analyzer_new_dungeons: SharedString,
    pub analyzer_new_settings: SharedString,
    pub analyzer_new_avg_fps: SharedString,
    pub analyzer_new_low1_fps: SharedString,
    pub analyzer_new_worst_ms: SharedString,
    pub analyzer_new_hitches_50: SharedString,
    pub analyzer_new_hitches_small: SharedString,
    pub analyzer_new_heap_peak: SharedString,
    pub analyzer_new_mod_total: SharedString,
    pub analyzer_new_mod_breakdown: SharedString,
    pub analyzer_new_health: SharedString,
    pub analyzer_new_health_level: i32,
    pub analyzer_delta_avg_fps: SharedString,
    pub analyzer_delta_avg_fps_state: i32,
    pub analyzer_delta_low1_fps: SharedString,
    pub analyzer_delta_low1_fps_state: i32,
    pub analyzer_delta_worst_ms: SharedString,
    pub analyzer_delta_worst_ms_state: i32,
    pub analyzer_delta_hitches_50: SharedString,
    pub analyzer_delta_hitches_50_state: i32,
    pub analyzer_delta_hitches_small: SharedString,
    pub analyzer_delta_hitches_small_state: i32,
    pub analyzer_delta_heap_peak: SharedString,
    pub analyzer_delta_heap_peak_state: i32,
    pub analyzer_delta_mod_impact: SharedString,
    pub analyzer_delta_mod_impact_state: i32,
    pub analyzer_delta_settings: SharedString,
    pub analyzer_old_upload_gc: SharedString,
    pub analyzer_new_upload_gc: SharedString,
    pub analyzer_old_spikes: SharedString,
    pub analyzer_new_spikes: SharedString,
    pub analyzer_old_chart: ModelRc<AnalyzerChartPoint>,
    pub analyzer_new_chart: ModelRc<AnalyzerChartPoint>,
    pub selected_mod_title: SharedString,
    pub selected_mod_description: SharedString,
    pub selected_mod_author: SharedString,
    pub selected_mod_owner: SharedString,
    pub selected_mod_stats: SharedString,
    pub selected_mod_folder_visible: bool,
    pub mod_list_scroll: f32,
    pub mod_detail_scroll: f32,
    pub selected_mod_tags: ModelRc<ModTagView>,
    pub selected_mod_blocks: ModelRc<MarkdownBlockView>,
    pub selected_mod_primary_text: SharedString,
    pub selected_mod_primary_enabled: bool,
    pub selected_mod_update_text: SharedString,
    pub selected_mod_uninstall_visible: bool,
    pub selected_mod_repository_enabled: bool,
    pub launcher_version_entries: ModelRc<VersionEntryView>,
    pub selected_version_changelog_blocks: ModelRc<MarkdownBlockView>,
    pub drh_version_list_label: SharedString,
    pub launcher_version_list_label: SharedString,
    pub launcher_log_wrap_columns: i32,
    pub game_log_wrap_columns: i32,
    pub log_source: i32,
    pub selected_game_log_index: i32,
    pub launcher_log_content_y: f32,
    pub launcher_log_position_known: bool,
    pub launcher_log_at_end: bool,
    pub game_log_content_y: f32,
    pub game_log_position_known: bool,
    pub game_log_at_end: bool,
    pub selected_game_log_id: SharedString,
    pub selected_game_log_title: SharedString,
    pub selected_game_log_enabled: bool,
    pub launcher_log_title: SharedString,
    pub log_meta: SharedString,
    pub hide_haxe_iteratee_log_lines: bool,
    pub launcher_version: SharedString,
    pub launcher_update_visible: bool,
    pub launcher_update_status: SharedString,
    pub launcher_update_action_text: SharedString,
    pub launcher_update_action_enabled: bool,
    pub linux_integration_visible: bool,
    pub linux_integration_advanced: bool,
    pub linux_integration_status: SharedString,
    pub linux_integration_path: SharedString,
    pub open_linux_integration_folder_enabled: bool,
    pub linux_integration_action_text: SharedString,
    pub linux_integration_action_enabled: bool,
    pub config_path: SharedString,
    pub install_folder_path: SharedString,
    pub download_cache_limit: SharedString,
    pub saved_download_cache_limit: SharedString,
    pub download_cache_save_text: SharedString,
    pub download_cache_limit_error: SharedString,
    pub hide_official_ownership_notice: bool,
    pub saved_hide_official_ownership_notice: bool,
    pub start_steam_with_launcher: bool,
    pub saved_start_steam_with_launcher: bool,
    pub hide_launcher_while_playing: bool,
    pub saved_hide_launcher_while_playing: bool,
    pub drh_previews: bool,
    pub saved_drh_previews: bool,
    pub pre_launch_command: SharedString,
    pub pre_launch_command_error: SharedString,
    pub frame_rate_controls_visible: bool,
    pub frame_rate_supported: bool,
    pub frame_rate_in_game: bool,
    pub frame_rate_mode: i32,
    pub saved_frame_rate_mode: i32,
    pub game_frame_rate: SharedString,
    pub saved_game_frame_rate: SharedString,
    pub game_frame_rate_error: SharedString,
    pub frame_rate_notice: SharedString,
    pub frame_rate_presets: ModelRc<i32>,
    pub frame_rate_preset_index: f32,
    pub frame_rate_preset_maximum: f32,
    pub launch_arguments_mode: i32,
    pub custom_game_args: SharedString,
    pub saved_pre_launch_command: SharedString,
    pub saved_launch_arguments_mode: i32,
    pub saved_custom_game_args: SharedString,
    pub launch_options_save_text: SharedString,
    pub launch_options_empty_text: SharedString,
    pub launch_argument_controls_visible: bool,
    pub launch_argument_modes_enabled: bool,
    pub launch_options: ModelRc<LaunchOptionView>,
    pub launch_options_state: SharedString,
    pub saved_launch_options_state: SharedString,
    pub open_install_folder_enabled: bool,
    pub open_logs_folder_enabled: bool,
    pub restore_previous_enabled: bool,
    pub restore_previous_text: SharedString,
    pub reinstall_current_enabled: bool,
    pub reinstall_current_text: SharedString,
    pub active_page: i32,
    pub version_history_page: i32,
    pub selected_drh_version_index: i32,
    pub wanted_drh_version: SharedString,
    pub reveal_drh_version: bool,
    pub selected_launcher_version_index: i32,
    pub version_history_loading: bool,
    pub refresh_version_history_enabled: bool,
    pub selected_version_title: SharedString,
    pub selected_version_detail: SharedString,
    pub selected_version_release_enabled: bool,
    pub selected_version_action_text: SharedString,
    pub selected_version_action_enabled: bool,
    pub selected_version_replace_confirmation_visible: bool,
    pub selected_version_replace_confirmation_text: SharedString,
    pub settings_page: i32,
    pub advanced_settings_open: bool,
    pub help_menu_open: bool,
    pub more_mods_open: bool,
    pub close_confirmation_visible: bool,
    pub close_confirmation_busy: bool,
    pub close_confirmation_error: SharedString,
    pub appimage_dialog_visible: bool,
    pub appimage_dialog_mode: i32,
    pub appimage_dialog_busy: bool,
    pub appimage_dialog_error: SharedString,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            install_status: String::new(),
            version_status: String::new(),
            install_action_text: String::new(),
            install_action_enabled: true,
            update_check_text: "Check for updates".to_string(),
            update_check_enabled: true,
            home_support_text: String::new(),
            home_launch_parts: ModelRc::default(),
            home_support_kind: StatusKind::Neutral,
            home_art: Image::default(),
            home_busy: false,
            home_progress: -1.0,
            home_notice_text: String::new(),
            home_notice_detail: String::new(),
            home_notice_count: 0,
            home_notice_index: 0,
            home_notice_dismissible: false,
            home_notice_dismiss_label: "Hide".to_string(),
            home_notice_action_label: String::new(),
            home_notice_has_link: false,
            home_notice_link_prefix: String::new(),
            home_notice_link_label: String::new(),
            home_notice_link_suffix: String::new(),
            home_notice_link_url: String::new(),
            steam_players_count: String::new(),
            steam_players_detail: String::new(),
            log_lines: ModelRc::default(),
            game_log_sessions: ModelRc::default(),
            game_log_sessions_label: "Game sessions".to_string(),
            game_log_migration_status: String::new(),
            refresh_logs_enabled: true,
            drh_version_entries: ModelRc::default(),
            mods_page: 0,
            mods_installed_tab_text: "Installed".to_string(),
            mods_catalog_tab_text: "Catalog".to_string(),
            mod_entries: ModelRc::default(),
            mod_detail_open: false,
            mod_list_empty_text: String::new(),
            mod_search: String::new(),
            mods_hide_installed: false,
            mods_hide_disabled: false,
            mod_sort_names: ModelRc::default(),
            mod_sort: 0,
            mods_busy: false,
            mods_error: String::new(),
            page_error: String::new(),
            page_error_page: -1,
            page_error_retry: false,
            mods_run_text: String::new(),
            mods_disclosure_visible: false,
            mods_disclosure_asking: false,
            mods_run_warning: false,
            mod_confirm_visible: false,
            mod_confirm_title: String::new(),
            mod_confirm_text: String::new(),
            mod_confirm_button: String::new(),
            mod_elsewhere_visible: false,
            mod_elsewhere_link: String::new(),
            mod_elsewhere_working: String::new(),
            mod_elsewhere_error: String::new(),
            mods_index_status: String::new(),
            mods_updates: 0,
            mods_badge: String::new(),
            mods_badge_kind: NavBadgeKind::None,
            mod_installed_filter: 0,
            mods_installed_count: 0,
            mods_enabled_count: 0,
            game_booster_detected: false,
            perf_preset_index: 0,
            perf_preset_label: "Custom".to_string(),
            perf_texture_quality: 0,
            perf_render_scale: 0,
            perf_no_filters: false,
            perf_low_vfx: false,
            perf_freeze_bg_anims: false,
            perf_no_prop_shadows: false,
            perf_fast_revive_tint: false,
            perf_crowd_boost: false,
            perf_floater_cap: false,
            perf_quiet_logs: true,
            perf_light_input: true,
            perf_gc_tune: true,
            perf_hide_other_damage: false,
            perf_lighter_ultimates: false,
            perf_telemetry: true,
            perf_high_priority: false,
            perf_render_threads: -1,
            perf_custom_binary: String::new(),
            perf_detected_binary: String::new(),
            perf_active_summary: "4K Textures".to_string(),
            perf_recommended_preset: 0,
            perf_recommended_texture: 0,
            perf_recommended_threads: -1,
            perf_recommended_render_scale: 0,
            perf_hardware_summary: String::new(),
            perf_hardware_recommendation: String::new(),
            analyzer_sessions: ModelRc::default(),
            analyzer_search: String::new(),
            analyzer_only_telemetry: true,
            analyzer_dungeon_only: false,
            analyzer_list_summary: "0 sessions".to_string(),
            analyzer_has_sessions: false,
            analyzer_dungeon_filter_options: ModelRc::new(VecModel::from(vec![
                "All Dungeons".to_string(),
            ])),
            analyzer_dungeon_filter_index: 0,
            analyzer_verdict_text: String::new(),
            analyzer_verdict_state: 0,
            analyzer_different_maps: false,
            analyzer_copy_label: "Copy Report".to_string(),
            analyzer_old_title: "Old Session".to_string(),
            analyzer_old_duration: String::new(),
            analyzer_old_dungeons: String::new(),
            analyzer_old_settings: String::new(),
            analyzer_old_avg_fps: String::new(),
            analyzer_old_low1_fps: String::new(),
            analyzer_old_worst_ms: String::new(),
            analyzer_old_hitches_50: String::new(),
            analyzer_old_hitches_small: String::new(),
            analyzer_old_heap_peak: String::new(),
            analyzer_old_mod_total: String::new(),
            analyzer_old_mod_breakdown: String::new(),
            analyzer_old_health: String::new(),
            analyzer_old_health_level: 0,
            analyzer_new_title: "New Session".to_string(),
            analyzer_new_duration: String::new(),
            analyzer_new_dungeons: String::new(),
            analyzer_new_settings: String::new(),
            analyzer_new_avg_fps: String::new(),
            analyzer_new_low1_fps: String::new(),
            analyzer_new_worst_ms: String::new(),
            analyzer_new_hitches_50: String::new(),
            analyzer_new_hitches_small: String::new(),
            analyzer_new_heap_peak: String::new(),
            analyzer_new_mod_total: String::new(),
            analyzer_new_mod_breakdown: String::new(),
            analyzer_new_health: String::new(),
            analyzer_new_health_level: 0,
            analyzer_delta_avg_fps: String::new(),
            analyzer_delta_avg_fps_state: 0,
            analyzer_delta_low1_fps: String::new(),
            analyzer_delta_low1_fps_state: 0,
            analyzer_delta_worst_ms: String::new(),
            analyzer_delta_worst_ms_state: 0,
            analyzer_delta_hitches_50: String::new(),
            analyzer_delta_hitches_50_state: 0,
            analyzer_delta_hitches_small: String::new(),
            analyzer_delta_hitches_small_state: 0,
            analyzer_delta_heap_peak: String::new(),
            analyzer_delta_heap_peak_state: 0,
            analyzer_delta_mod_impact: String::new(),
            analyzer_delta_mod_impact_state: 0,
            analyzer_delta_settings: String::new(),
            analyzer_old_upload_gc: String::new(),
            analyzer_new_upload_gc: String::new(),
            analyzer_old_spikes: String::new(),
            analyzer_new_spikes: String::new(),
            analyzer_old_chart: ModelRc::default(),
            analyzer_new_chart: ModelRc::default(),
            selected_mod_title: "No mod selected".to_string(),
            selected_mod_description: String::new(),
            selected_mod_author: String::new(),
            selected_mod_owner: String::new(),
            selected_mod_stats: String::new(),
            selected_mod_folder_visible: false,
            mod_list_scroll: 0.0,
            mod_detail_scroll: 0.0,
            selected_mod_tags: ModelRc::default(),
            selected_mod_blocks: ModelRc::default(),
            selected_mod_primary_text: String::new(),
            selected_mod_primary_enabled: false,
            selected_mod_update_text: String::new(),
            selected_mod_uninstall_visible: false,
            selected_mod_repository_enabled: false,
            launcher_version_entries: ModelRc::default(),
            selected_version_changelog_blocks: ModelRc::default(),
            drh_version_list_label: "DRH releases".to_string(),
            launcher_version_list_label: "DRH Launcher releases".to_string(),
            launcher_log_wrap_columns: 120,
            game_log_wrap_columns: 120,
            log_source: 0,
            selected_game_log_index: -1,
            launcher_log_content_y: 0.0,
            launcher_log_position_known: false,
            launcher_log_at_end: false,
            game_log_content_y: 0.0,
            game_log_position_known: false,
            game_log_at_end: false,
            selected_game_log_id: String::new(),
            selected_game_log_title: "No game session selected".to_string(),
            selected_game_log_enabled: false,
            launcher_log_title: "Launcher log".to_string(),
            log_meta: String::new(),
            hide_haxe_iteratee_log_lines: true,
            launcher_version: String::new(),
            launcher_update_visible: false,
            launcher_update_status: String::new(),
            launcher_update_action_text: "Update and restart".to_string(),
            launcher_update_action_enabled: true,
            linux_integration_visible: false,
            linux_integration_advanced: false,
            linux_integration_status: String::new(),
            linux_integration_path: String::new(),
            open_linux_integration_folder_enabled: false,
            linux_integration_action_text: String::new(),
            linux_integration_action_enabled: false,
            config_path: String::new(),
            install_folder_path: String::new(),
            download_cache_limit: String::new(),
            saved_download_cache_limit: String::new(),
            download_cache_save_text: "Save".to_string(),
            download_cache_limit_error: String::new(),
            hide_official_ownership_notice: false,
            saved_hide_official_ownership_notice: false,
            start_steam_with_launcher: false,
            saved_start_steam_with_launcher: false,
            hide_launcher_while_playing: true,
            saved_hide_launcher_while_playing: true,
            drh_previews: false,
            saved_drh_previews: false,
            pre_launch_command: String::new(),
            pre_launch_command_error: String::new(),
            frame_rate_controls_visible: false,
            frame_rate_supported: false,
            frame_rate_in_game: false,
            frame_rate_mode: 0,
            saved_frame_rate_mode: 0,
            game_frame_rate: String::new(),
            saved_game_frame_rate: String::new(),
            game_frame_rate_error: String::new(),
            frame_rate_notice: String::new(),
            frame_rate_presets: ModelRc::default(),
            frame_rate_preset_index: 0.0,
            frame_rate_preset_maximum: 1.0,
            launch_arguments_mode: 1,
            custom_game_args: String::new(),
            saved_pre_launch_command: String::new(),
            saved_launch_arguments_mode: 1,
            saved_custom_game_args: String::new(),
            launch_options_save_text: "Save".to_string(),
            launch_options_empty_text:
                "No known launch options loaded from the release manifest.".to_string(),
            launch_argument_controls_visible: false,
            launch_argument_modes_enabled: false,
            launch_options: ModelRc::default(),
            launch_options_state: String::new(),
            saved_launch_options_state: String::new(),
            open_install_folder_enabled: false,
            open_logs_folder_enabled: false,
            restore_previous_enabled: false,
            restore_previous_text: "Restore previous".to_string(),
            reinstall_current_enabled: false,
            reinstall_current_text: "Reinstall current".to_string(),
            active_page: 0,
            version_history_page: 0,
            selected_drh_version_index: -1,
            wanted_drh_version: String::new(),
            reveal_drh_version: false,
            selected_launcher_version_index: -1,
            version_history_loading: false,
            refresh_version_history_enabled: true,
            selected_version_title: "No release selected".to_string(),
            selected_version_detail: String::new(),
            selected_version_release_enabled: false,
            selected_version_action_text: "Install selected version".to_string(),
            selected_version_action_enabled: false,
            selected_version_replace_confirmation_visible: false,
            selected_version_replace_confirmation_text: String::new(),
            settings_page: 0,
            advanced_settings_open: false,
            help_menu_open: false,
            more_mods_open: false,
            close_confirmation_visible: false,
            close_confirmation_busy: false,
            close_confirmation_error: String::new(),
            appimage_dialog_visible: false,
            appimage_dialog_mode: 1,
            appimage_dialog_busy: false,
            appimage_dialog_error: String::new(),
        }
    }
}

macro_rules! cb_fields {
    ($($name:ident : $ty:ty),* $(,)?) => {
        #[derive(Default)]
        pub struct Callbacks {
            pub close_requested: Option<Box<dyn FnMut() -> CloseRequestResponse>>,
            $(pub $name: Option<Box<$ty>>,)*
        }
    };
}

cb_fields! {
    install_or_play: dyn FnMut(),
    check_updates: dyn FnMut(),
    home_shown: dyn FnMut(),
    open_config_folder: dyn FnMut(),
    open_install_folder: dyn FnMut(),
    open_logs_folder: dyn FnMut(),
    open_selected_game_log: dyn FnMut(),
    open_discord_link: dyn FnMut(),
    open_drh_github_link: dyn FnMut(),
    open_drhl_github_link: dyn FnMut(),
    open_ax4_github_link: dyn FnMut(),
    launcher_update_action: dyn FnMut(),
    linux_integration_action: dyn FnMut(),
    open_linux_integration_folder: dyn FnMut(),
    cancel_appimage_dialog: dyn FnMut(),
    confirm_appimage_action: dyn FnMut(),
    refresh_logs: dyn FnMut(),
    ensure_logs: dyn FnMut(),
    ensure_version_history: dyn FnMut(),
    refresh_version_statuses: dyn FnMut(),
    ensure_mods: dyn FnMut(),
    select_mods_page: dyn FnMut(i32),
    select_mod: dyn FnMut(i32),
    mod_search_edited: dyn FnMut(SharedString),
    mod_sort_selected: dyn FnMut(i32),
    mods_hide_installed_toggled: dyn FnMut(bool),
    mods_hide_disabled_toggled: dyn FnMut(bool),
    mod_primary_action: dyn FnMut(),
    mod_update: dyn FnMut(),
    mods_update_all: dyn FnMut(),
    mod_uninstall: dyn FnMut(),
    open_mod_folder: dyn FnMut(),
    mod_confirm_accepted: dyn FnMut(),
    mod_confirm_cancelled: dyn FnMut(),
    dismiss_mods_error: dyn FnMut(),
    mods_disclosure_continue: dyn FnMut(),
    mods_disclosure_close: dyn FnMut(),
    mod_install_from_link: dyn FnMut(SharedString),
    mod_install_from_zip: dyn FnMut(),
    mod_elsewhere_cancelled: dyn FnMut(),
    mod_elsewhere_ready: dyn FnMut(),
    open_mod_guide: dyn FnMut(),
    toggle_mod: dyn FnMut(i32),
    move_mod: dyn FnMut(i32, i32),
    open_mod_repository: dyn FnMut(),
    refresh_mods: dyn FnMut(),
    open_mods_folder: dyn FnMut(),
    refresh_version_history: dyn FnMut(),
    select_version_history_source: dyn FnMut(i32),
    select_drh_version: dyn FnMut(i32),
    select_launcher_version: dyn FnMut(i32),
    open_selected_version_release: dyn FnMut(),
    open_markdown_link: dyn FnMut(SharedString),
    install_selected_drh_version: dyn FnMut(),
    cancel_selected_drh_version_install: dyn FnMut(),
    select_log_source: dyn FnMut(i32),
    select_game_log: dyn FnMut(i32),
    set_hide_haxe_iteratee_log_lines: dyn FnMut(bool),
    log_wrap_columns_measured: dyn FnMut(i32, i32),
    copy_log_selection: dyn FnMut(i32, i32, i32, i32) -> SharedString,
    increment_download_cache_limit: dyn FnMut(),
    decrement_download_cache_limit: dyn FnMut(),
    save_general_settings: dyn FnMut(),
    cancel_general_settings: dyn FnMut(),
    restore_previous_version: dyn FnMut(),
    reinstall_current_version: dyn FnMut(),
    select_frame_rate_mode: dyn FnMut(i32),
    select_frame_rate_preset: dyn FnMut(f32),
    save_launch_options: dyn FnMut(),
    select_launch_arguments_mode: dyn FnMut(i32),
    toggle_launch_option: dyn FnMut(i32, bool),
    cancel_launch_options: dyn FnMut(),
    cancel_close: dyn FnMut(),
    confirm_close: dyn FnMut(),
    select_home_notice: dyn FnMut(i32),
    dismiss_home_notice: dyn FnMut(),
    run_home_notice_action: dyn FnMut(),
    open_home_notice_link: dyn FnMut(SharedString),
    mod_filter_selected: dyn FnMut(i32),
    mods_enable_all: dyn FnMut(),
    mods_disable_all: dyn FnMut(),
    perf_select_preset: dyn FnMut(i32),
    perf_set_texture_quality: dyn FnMut(i32),
    perf_set_render_scale: dyn FnMut(i32),
    perf_set_flags: dyn FnMut(bool, bool, bool, bool, bool),
    perf_set_crowd_flags: dyn FnMut(bool, bool, bool, bool, bool, bool),
    perf_set_extra_flags: dyn FnMut(bool, bool, bool),
    perf_set_render_threads: dyn FnMut(i32),
    uninstall_game_booster: dyn FnMut(),
    analyzer_refresh: dyn FnMut(),
    analyzer_select_old: dyn FnMut(i32),
    analyzer_select_new: dyn FnMut(i32),
    analyzer_swap: dyn FnMut(),
    analyzer_latest_pair: dyn FnMut(),
    analyzer_toggle_only_telemetry: dyn FnMut(bool),
    analyzer_toggle_dungeon_only: dyn FnMut(bool),
    analyzer_select_dungeon_filter: dyn FnMut(i32),
    analyzer_search_changed: dyn FnMut(SharedString),
    analyzer_copy_report: dyn FnMut(),
    perf_use_detected_binary: dyn FnMut(),
    perf_browse_binary: dyn FnMut(),
    perf_clear_binary: dyn FnMut(),
}

struct Inner {
    state: RefCell<AppState>,
    callbacks: RefCell<Callbacks>,
    window: Rc<Window>,
    webview: RefCell<Option<WebView>>,
    _web_context: RefCell<Option<WebContext>>,
    dirty: Cell<bool>,
    flush_queued: Cell<bool>,
    ready: Cell<bool>,
    ui_suspended: Cell<bool>,
}

pub struct WindowHandle {
    inner: Rc<Inner>,
}

impl WindowHandle {
    pub fn on_close_requested(&self, cb: impl FnMut() -> CloseRequestResponse + 'static) {
        self.inner.callbacks.borrow_mut().close_requested = Some(Box::new(cb));
    }

    pub fn window_handle(&self) -> &Window {
        &self.inner.window
    }

    pub fn hide(&self) -> Result<(), PlatformError> {
        self.inner.window.set_visible(false);
        let _ = send_user_event(UserEvent::Quit);
        Ok(())
    }
}

thread_local! {
    static NEXT_WINDOW_TOKEN: Cell<u64> = const { Cell::new(1) };
    static CURRENT_WINDOW: RefCell<Option<(u64, StdWeak<Inner>)>> = const { RefCell::new(None) };
}

#[derive(Clone)]
pub struct AppWindow {
    token: u64,
    inner: Rc<Inner>,
    event_loop: Rc<RefCell<Option<EventLoop<UserEvent>>>>,
}

pub struct Weak<T> {
    token: u64,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T> Clone for Weak<T> {
    fn clone(&self) -> Self {
        Self {
            token: self.token,
            _marker: std::marker::PhantomData,
        }
    }
}

impl Weak<AppWindow> {
    pub fn upgrade(&self) -> Option<AppWindow> {
        let token = self.token;
        CURRENT_WINDOW.with(|slot| {
            let guard = slot.borrow();
            let (cur_token, weak) = guard.as_ref()?;
            if *cur_token != token {
                return None;
            }
            weak.upgrade().map(|inner| AppWindow {
                token,
                inner,
                event_loop: Rc::new(RefCell::new(None)),
            })
        })
    }

    pub fn unwrap(&self) -> AppWindow {
        self.upgrade()
            .expect("attempted to unwrap Weak<AppWindow> after window closed")
    }
}

pub trait ComponentHandle {
    fn as_weak(&self) -> Weak<AppWindow>;
    fn unwrap(&self) -> AppWindow;
}

impl ComponentHandle for AppWindow {
    fn as_weak(&self) -> Weak<AppWindow> {
        Weak {
            token: self.token,
            _marker: std::marker::PhantomData,
        }
    }

    fn unwrap(&self) -> AppWindow {
        self.clone()
    }
}

impl AppWindow {
    pub fn as_weak(&self) -> Weak<AppWindow> {
        <Self as ComponentHandle>::as_weak(self)
    }

    pub fn window(&self) -> WindowHandle {
        WindowHandle {
            inner: Rc::clone(&self.inner),
        }
    }

    fn mark_dirty(&self) {
        self.inner.dirty.set(true);
        if self.inner.ready.get() && !self.inner.flush_queued.get() && !self.inner.ui_suspended.get()
        {
            self.inner.flush_queued.set(true);
            let _ = send_user_event(UserEvent::FlushUi);
        }
    }

    /// Hides the launcher window and queues WebView2 teardown on the next event
    /// loop turn (never synchronously inside an IPC callback).
    pub fn suspend_ui_for_game(&self) {
        if self.inner.ui_suspended.replace(true) {
            return;
        }
        let _ = send_user_event(UserEvent::SuspendUi);
    }

    /// Restores the launcher window and recreates WebView2 if it was unloaded.
    pub fn resume_ui_after_game(&self) {
        let was_suspended = self.inner.ui_suspended.replace(false);
        if !was_suspended && self.inner.webview.borrow().is_some() {
            return;
        }
        let _ = send_user_event(UserEvent::ResumeUi);
    }

    pub fn new() -> Result<Self, PlatformError> {
        let event_loop: EventLoop<UserEvent> = EventLoopBuilder::with_user_event().build();
        *proxy_slot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(event_loop.create_proxy());
        EVENT_LOOP_ALIVE.store(true, Ordering::Relaxed);

        #[cfg(not(target_os = "windows"))]
        let small_icon = load_small_icon();
        #[cfg_attr(target_os = "windows", allow(unused_mut))]
        let mut builder = WindowBuilder::new()
            .with_title("DRH Launcher")
            .with_inner_size(LogicalSize::new(1380.0, 740.0))
            .with_min_inner_size(LogicalSize::new(1040.0, 620.0))
            .with_decorations(false)
            .with_visible(false);
        #[cfg(not(target_os = "windows"))]
        if let Some(icon) = small_icon.clone() {
            builder = builder.with_window_icon(Some(icon));
        }
        let window = Rc::new(
            builder
                .build(&event_loop)
                .map_err(|e| format!("Could not create window: {e}"))?,
        );
        #[cfg(target_os = "windows")]
        if !apply_win32_window_icons(&window) {
            use tao::platform::windows::WindowExtWindows;
            if let Some(icon) = load_small_icon() {
                window.set_window_icon(Some(icon));
            }
            if let Some(icon) = load_taskbar_icon() {
                window.set_taskbar_icon(Some(icon));
            }
        }

        let inner = Rc::new(Inner {
            state: RefCell::new(AppState::default()),
            callbacks: RefCell::new(Callbacks::default()),
            window: Rc::clone(&window),
            webview: RefCell::new(None),
            _web_context: RefCell::new(None),
            dirty: Cell::new(true),
            flush_queued: Cell::new(false),
            ready: Cell::new(false),
            ui_suspended: Cell::new(false),
        });

        let (web_context, webview) = create_webview_for_window(&inner)?;
        *inner._web_context.borrow_mut() = Some(web_context);
        *inner.webview.borrow_mut() = Some(webview);

        let token = NEXT_WINDOW_TOKEN.with(|cell| {
            let t = cell.get();
            cell.set(t.wrapping_add(1));
            t
        });
        CURRENT_WINDOW.with(|slot| {
            *slot.borrow_mut() = Some((token, Rc::downgrade(&inner)));
        });

        Ok(Self {
            token,
            inner,
            event_loop: Rc::new(RefCell::new(Some(event_loop))),
        })
    }

    pub fn run(self) -> Result<(), PlatformError> {
        let Some(event_loop) = self.event_loop.borrow_mut().take() else {
            return Err("Event loop already consumed".to_string());
        };
        let inner = Rc::clone(&self.inner);
        #[cfg(target_os = "windows")]
        {
            let _ = apply_win32_window_icons(&inner.window);
        }
        inner.window.set_visible(true);
        #[cfg(target_os = "windows")]
        {
            let _ = apply_win32_window_icons(&inner.window);
        }
        event_loop.run(move |event, _, control_flow| {
            let next_timer = process_due_timers();
            match event {
                Event::NewEvents(StartCause::Init) => {
                    #[cfg(target_os = "windows")]
                    {
                        let _ = apply_win32_window_icons(&inner.window);
                    }
                }
                Event::UserEvent(UserEvent::Invoke) => {
                    drain_pending_invokes();
                }
                Event::UserEvent(UserEvent::Ipc) => {
                    drain_pending_ipc(&inner);
                }
                Event::UserEvent(UserEvent::WakeTasks) => {
                    poll_ready_local_tasks();
                }
                Event::UserEvent(UserEvent::FlushUi) => {
                    inner.flush_queued.set(false);
                    if !inner.ui_suspended.get() && inner.dirty.get() && inner.ready.get() {
                        flush_state_to_webview(&inner);
                    }
                }
                Event::UserEvent(UserEvent::SuspendUi) => {
                    if inner.ui_suspended.get() {
                        inner.window.set_visible(false);
                        inner.ready.set(false);
                        inner.flush_queued.set(false);
                        // Drop WebView first so ICoreWebView2Controller::Close() runs while WebContext is still alive.
                        let _ = inner.webview.borrow_mut().take();
                        let _ = inner._web_context.borrow_mut().take();
                    }
                }
                Event::UserEvent(UserEvent::ResumeUi) => {
                    if !inner.ui_suspended.get() {
                        if inner.webview.borrow().is_none() {
                            if let Ok((web_context, webview)) = create_webview_for_window(&inner) {
                                *inner._web_context.borrow_mut() = Some(web_context);
                                *inner.webview.borrow_mut() = Some(webview);
                            }
                        }
                        inner.dirty.set(true);
                        #[cfg(target_os = "windows")]
                        {
                            let _ = apply_win32_window_icons(&inner.window);
                        }
                        inner.window.set_visible(true);
                        inner.window.set_focus();
                        #[cfg(target_os = "windows")]
                        {
                            let _ = apply_win32_window_icons(&inner.window);
                        }
                        if inner.ready.get() {
                            inner.flush_queued.set(false);
                            flush_state_to_webview(&inner);
                        }
                    }
                }
                Event::UserEvent(UserEvent::Quit) => {
                    EVENT_LOOP_ALIVE.store(false, Ordering::Relaxed);
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    let resp = invoke_close_requested(&inner);
                    if resp == CloseRequestResponse::HideWindow {
                        inner.window.set_visible(false);
                        EVENT_LOOP_ALIVE.store(false, Ordering::Relaxed);
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                }
                Event::MainEventsCleared => {
                    drain_pending_invokes();
                    drain_pending_ipc(&inner);
                    poll_ready_local_tasks();
                    if inner.dirty.get() && inner.ready.get() {
                        inner.flush_queued.set(false);
                        flush_state_to_webview(&inner);
                    }
                }
                Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                    let _ = process_due_timers();
                }
                _ => {}
            }

            let next_deadline = process_due_timers();
            let effective = match (next_timer, next_deadline) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            *control_flow = match effective {
                Some(deadline) => ControlFlow::WaitUntil(deadline),
                None => ControlFlow::Wait,
            };
        });
        #[allow(unreachable_code)]
        Ok(())
    }
}

fn create_webview_for_window(inner: &Rc<Inner>) -> Result<(WebContext, WebView), PlatformError> {
    let webview_data_dir =
        crate::paths::data_dir(&crate::paths::default_install_dir()).join("webview2");
    let _ = std::fs::create_dir_all(&webview_data_dir);
    let mut web_context = WebContext::new(Some(webview_data_dir));
    let ipc_inner = Rc::downgrade(inner);
    let webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_background_color((7, 6, 10, 255))
        .with_custom_protocol("drh".into(), |_id, request| serve_asset(request.uri().path()))
        .with_ipc_handler(move |req| {
            let body = req.body();
            let is_win_drag = serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(|s| s == "win_drag"))
                .unwrap_or(false);
            if is_win_drag {
                if let Some(inner) = ipc_inner.upgrade() {
                    let _ = inner.window.drag_window();
                }
                return;
            }
            pending_ipc()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push_back(body.to_string());
            let _ = send_user_event(UserEvent::Ipc);
        })
        .with_url("drh://localhost/")
        .build(inner.window.as_ref())
        .map_err(|e| format!("Could not initialize WebView2: {e}"))?;
    Ok((web_context, webview))
}

fn drain_pending_ipc(inner: &Rc<Inner>) {
    loop {
        let next = pending_ipc()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        let Some(raw) = next else {
            break;
        };
        handle_ipc(inner, &raw);
    }
}

fn invoke_close_requested(inner: &Rc<Inner>) -> CloseRequestResponse {
    let cb = inner.callbacks.borrow_mut().close_requested.take();
    if let Some(mut f) = cb {
        let resp = f();
        let mut slot = inner.callbacks.borrow_mut();
        if slot.close_requested.is_none() {
            slot.close_requested = Some(f);
        }
        resp
    } else {
        CloseRequestResponse::HideWindow
    }
}

fn drain_pending_invokes() {
    loop {
        let next = pending_invokes()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        let Some(f) = next else {
            break;
        };
        f();
    }
}

fn flush_state_to_webview(inner: &Inner) {
    inner.dirty.set(false);
    let json = {
        let state = inner.state.borrow();
        serde_json::to_string(&*state).unwrap_or_else(|_| "{}".to_string())
    };
    if let Some(webview) = inner.webview.borrow().as_ref() {
        let script = format!("window.__DRH_UPDATE__ && window.__DRH_UPDATE__({json});");
        let _ = webview.evaluate_script(&script);
    }
}

#[cfg(target_os = "windows")]
fn apply_win32_window_icons(window: &Window) -> bool {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::{HANDLE, HWND};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GCLP_HICON, GCLP_HICONSM, GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON,
        LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
        SendMessageW, WM_SETICON,
    };
    #[cfg(any(target_arch = "aarch64", target_arch = "arm64ec", target_arch = "x86_64"))]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetClassLongPtrW;
    #[cfg(not(any(target_arch = "aarch64", target_arch = "arm64ec", target_arch = "x86_64")))]
    use windows_sys::Win32::UI::WindowsAndMessaging::SetClassLongW;

    let hwnd = window.hwnd() as HWND;
    if hwnd.is_null() {
        return false;
    }

    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let res_id = 1usize as *const u16; // matches `1 ICON "assets/icons/app-icon.ico"` from winresource

        let big_w = GetSystemMetrics(SM_CXICON);
        let big_h = GetSystemMetrics(SM_CYICON);
        let mut big_icon: HANDLE =
            LoadImageW(hinstance, res_id, IMAGE_ICON, big_w, big_h, LR_SHARED);
        if big_icon.is_null() {
            big_icon = LoadImageW(
                hinstance,
                res_id,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            );
        }

        let small_w = GetSystemMetrics(SM_CXSMICON);
        let small_h = GetSystemMetrics(SM_CYSMICON);
        let mut small_icon: HANDLE =
            LoadImageW(hinstance, res_id, IMAGE_ICON, small_w, small_h, LR_SHARED);
        if small_icon.is_null() {
            small_icon = big_icon;
        }

        if big_icon.is_null() {
            return false;
        }

        #[cfg(any(target_arch = "aarch64", target_arch = "arm64ec", target_arch = "x86_64"))]
        {
            SetClassLongPtrW(hwnd, GCLP_HICON, big_icon as isize);
            SetClassLongPtrW(hwnd, GCLP_HICONSM, small_icon as isize);
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "arm64ec", target_arch = "x86_64")))]
        {
            SetClassLongW(hwnd, GCLP_HICON, big_icon as i32);
            SetClassLongW(hwnd, GCLP_HICONSM, small_icon as i32);
        }

        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big_icon as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small_icon as isize);
        true
    }
}

fn decode_icon(bytes: &[u8]) -> Option<Icon> {
    let decoded = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = decoded.dimensions();
    Icon::from_rgba(decoded.into_raw(), w, h).ok()
}

fn load_small_icon() -> Option<Icon> {
    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::IconExtWindows;
        if let Ok(icon) = Icon::from_resource(1, Some(tao::dpi::PhysicalSize::new(32, 32))) {
            return Some(icon);
        }
    }
    decode_icon(include_bytes!("../assets/icons/app-icon-32.png"))
}

fn load_taskbar_icon() -> Option<Icon> {
    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::IconExtWindows;
        if let Ok(icon) = Icon::from_resource(1, None) {
            return Some(icon);
        }
    }
    decode_icon(include_bytes!("../assets/icons/app-icon-48.png"))
}

fn serve_asset(path: &str) -> Response<Cow<'static, [u8]>> {
    let clean = path.trim_start_matches('/');
    let (mime, bytes): (&str, &'static [u8]) = match clean {
        "" | "index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../ui-web/index.html"),
        ),
        "styles.css" => (
            "text/css; charset=utf-8",
            include_bytes!("../ui-web/styles.css"),
        ),
        "app.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("../ui-web/app.js"),
        ),
        "assets/fonts/Outfit-Variable.ttf" => (
            "font/ttf",
            include_bytes!("../assets/fonts/Outfit-Variable.ttf"),
        ),
        "assets/fonts/WendyOne-Regular.ttf" => (
            "font/ttf",
            include_bytes!("../assets/fonts/WendyOne-Regular.ttf"),
        ),
        "assets/fonts/Hack-Regular.ttf" => (
            "font/ttf",
            include_bytes!("../assets/fonts/Hack-Regular.ttf"),
        ),
        "assets/icons/app-icon-256.png" => (
            "image/png",
            include_bytes!("../assets/icons/app-icon-256.png"),
        ),
        "assets/icons/drh-icon-256.png" => (
            "image/png",
            include_bytes!("../assets/icons/drh-icon-256.png"),
        ),
        _ => {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Cow::Borrowed(b"Not found".as_slice()))
                .unwrap();
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .body(Cow::Borrowed(bytes))
        .unwrap()
}

fn handle_ipc(inner: &Rc<Inner>, raw: &str) {
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let kind = msg.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "ready" => {
            inner.ready.set(true);
            inner.dirty.set(true);
            flush_state_to_webview(inner);
        }
        "set" => {
            if let Some(updates) = msg.get("values").and_then(|v| v.as_object()) {
                let mut st = inner.state.borrow_mut();
                for (k, v) in updates {
                    apply_frontend_set(&mut st, k, v);
                }
            } else if let (Some(key), Some(val)) = (
                msg.get("key").and_then(|v| v.as_str()),
                msg.get("value"),
            ) {
                let mut st = inner.state.borrow_mut();
                apply_frontend_set(&mut st, key, val);
            }
        }
        "call" => {
            if let Some(updates) = msg.get("values").and_then(|v| v.as_object()) {
                let mut st = inner.state.borrow_mut();
                for (k, v) in updates {
                    apply_frontend_set(&mut st, k, v);
                }
            }
            let name = msg.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = msg
                .get("args")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            dispatch_action(inner, name, &args);
        }
        "copy_all_logs" => {
            let text = {
                let st = inner.state.borrow();
                st.log_lines
                    .iter()
                    .map(|l| l.text)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if let Some(webview) = inner.webview.borrow().as_ref() {
                let json = serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".to_string());
                let _ = webview.evaluate_script(&format!(
                    "window.__DRH_COPIED_LOGS__ && window.__DRH_COPIED_LOGS__({json});"
                ));
            }
        }
        "win_drag" => {
            let _ = inner.window.drag_window();
        }
        "win_minimize" => {
            inner.window.set_minimized(true);
        }
        "win_maximize" => {
            let next = !inner.window.is_maximized();
            inner.window.set_maximized(next);
            if let Some(webview) = inner.webview.borrow().as_ref() {
                let _ = webview.evaluate_script(&format!(
                    "window.__DRH_WIN_MAX__ && window.__DRH_WIN_MAX__({next});"
                ));
            }
        }
        "win_close" => {
            let resp = invoke_close_requested(inner);
            if resp == CloseRequestResponse::HideWindow {
                inner.window.set_visible(false);
                EVENT_LOOP_ALIVE.store(false, Ordering::Relaxed);
                let _ = send_user_event(UserEvent::Quit);
                return;
            }
        }
        _ => {}
    }

    if inner.dirty.get() && inner.ready.get() {
        flush_state_to_webview(inner);
    }
}

fn apply_frontend_set(st: &mut AppState, key: &str, v: &serde_json::Value) {
    match key {
        "active_page" => if let Some(n) = v.as_i64() { st.active_page = n as i32; },
        "mods_page" => if let Some(n) = v.as_i64() { st.mods_page = n as i32; },
        "mod_detail_open" => if let Some(b) = v.as_bool() { st.mod_detail_open = b; },
        "mod_search" => if let Some(s) = v.as_str() { st.mod_search = s.to_string(); },
        "mod_sort" => if let Some(n) = v.as_i64() { st.mod_sort = n as i32; },
        "mod_installed_filter" => if let Some(n) = v.as_i64() { st.mod_installed_filter = n as i32; },
        "mods_disclosure_visible" => if let Some(b) = v.as_bool() { st.mods_disclosure_visible = b; },
        "mods_disclosure_asking" => if let Some(b) = v.as_bool() { st.mods_disclosure_asking = b; },
        "mod_elsewhere_visible" => if let Some(b) = v.as_bool() { st.mod_elsewhere_visible = b; },
        "mod_elsewhere_link" => if let Some(s) = v.as_str() { st.mod_elsewhere_link = s.to_string(); },
        "page_error" => if let Some(s) = v.as_str() { st.page_error = s.to_string(); },
        "page_error_page" => if let Some(n) = v.as_i64() { st.page_error_page = n as i32; },
        "analyzer_search" => if let Some(s) = v.as_str() { st.analyzer_search = s.to_string(); },
        "analyzer_dungeon_filter_index" => if let Some(n) = v.as_i64() { st.analyzer_dungeon_filter_index = n as i32; },
        "settings_page" => if let Some(n) = v.as_i64() { st.settings_page = n as i32; },
        "version_history_page" => if let Some(n) = v.as_i64() { st.version_history_page = n as i32; },
        "wanted_drh_version" => if let Some(s) = v.as_str() { st.wanted_drh_version = s.to_string(); },
        "reveal_drh_version" => if let Some(b) = v.as_bool() { st.reveal_drh_version = b; },
        "selected_version_replace_confirmation_visible" => if let Some(b) = v.as_bool() { st.selected_version_replace_confirmation_visible = b; },
        "download_cache_limit" => if let Some(s) = v.as_str() { st.download_cache_limit = s.to_string(); },
        "hide_official_ownership_notice" => if let Some(b) = v.as_bool() { st.hide_official_ownership_notice = b; },
        "start_steam_with_launcher" => if let Some(b) = v.as_bool() { st.start_steam_with_launcher = b; },
        "hide_launcher_while_playing" => if let Some(b) = v.as_bool() { st.hide_launcher_while_playing = b; },
        "drh_previews" => if let Some(b) = v.as_bool() { st.drh_previews = b; },
        "pre_launch_command" => if let Some(s) = v.as_str() { st.pre_launch_command = s.to_string(); },
        "game_frame_rate" => if let Some(s) = v.as_str() { st.game_frame_rate = s.to_string(); },
        "frame_rate_mode" => if let Some(n) = v.as_i64() { st.frame_rate_mode = n as i32; },
        "frame_rate_preset_index" => if let Some(f) = v.as_f64() { st.frame_rate_preset_index = f as f32; },
        "launch_arguments_mode" => if let Some(n) = v.as_i64() { st.launch_arguments_mode = n as i32; },
        "custom_game_args" => if let Some(s) = v.as_str() { st.custom_game_args = s.to_string(); },
        "advanced_settings_open" => if let Some(b) = v.as_bool() { st.advanced_settings_open = b; },
        "help_menu_open" => if let Some(b) = v.as_bool() { st.help_menu_open = b; },
        "more_mods_open" => if let Some(b) = v.as_bool() { st.more_mods_open = b; },
        _ => {}
    }
}

fn dispatch_action(inner: &Rc<Inner>, name: &str, args: &[serde_json::Value]) {
    dispatch_callbacks(&inner.callbacks, name, args);
}

fn dispatch_callbacks(callbacks: &RefCell<Callbacks>, name: &str, args: &[serde_json::Value]) {
    let arg_i32 = |i: usize| args.get(i).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
    let arg_f32 = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let arg_bool = |i: usize| args.get(i).and_then(|v| v.as_bool()).unwrap_or(false);
    let arg_str = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();

    macro_rules! run_cb {
        ($field:ident $(, $arg:expr)*) => {{
            let cb = callbacks.borrow_mut().$field.take();
            if let Some(mut f) = cb {
                f($($arg),*);
                let mut slot = callbacks.borrow_mut();
                if slot.$field.is_none() {
                    slot.$field = Some(f);
                }
            }
        }};
    }

    match name {
        "install_or_play" => run_cb!(install_or_play),
        "check_updates" => run_cb!(check_updates),
        "home_shown" => run_cb!(home_shown),
        "open_config_folder" => run_cb!(open_config_folder),
        "open_install_folder" => run_cb!(open_install_folder),
        "open_logs_folder" => run_cb!(open_logs_folder),
        "open_selected_game_log" => run_cb!(open_selected_game_log),
        "open_discord_link" => run_cb!(open_discord_link),
        "open_drh_github_link" => run_cb!(open_drh_github_link),
        "open_drhl_github_link" => run_cb!(open_drhl_github_link),
        "open_ax4_github_link" => run_cb!(open_ax4_github_link),
        "launcher_update_action" => run_cb!(launcher_update_action),
        "linux_integration_action" => run_cb!(linux_integration_action),
        "open_linux_integration_folder" => run_cb!(open_linux_integration_folder),
        "cancel_appimage_dialog" => run_cb!(cancel_appimage_dialog),
        "confirm_appimage_action" => run_cb!(confirm_appimage_action),
        "refresh_logs" => run_cb!(refresh_logs),
        "ensure_logs" => run_cb!(ensure_logs),
        "ensure_version_history" => run_cb!(ensure_version_history),
        "refresh_version_statuses" => run_cb!(refresh_version_statuses),
        "ensure_mods" => run_cb!(ensure_mods),
        "select_mods_page" => run_cb!(select_mods_page, arg_i32(0)),
        "select_mod" => run_cb!(select_mod, arg_i32(0)),
        "mod_search_edited" => run_cb!(mod_search_edited, arg_str(0)),
        "mod_sort_selected" => run_cb!(mod_sort_selected, arg_i32(0)),
        "mods_hide_installed_toggled" => run_cb!(mods_hide_installed_toggled, arg_bool(0)),
        "mods_hide_disabled_toggled" => run_cb!(mods_hide_disabled_toggled, arg_bool(0)),
        "mod_primary_action" => run_cb!(mod_primary_action),
        "mod_update" => run_cb!(mod_update),
        "mods_update_all" => run_cb!(mods_update_all),
        "mod_uninstall" => run_cb!(mod_uninstall),
        "open_mod_folder" => run_cb!(open_mod_folder),
        "mod_confirm_accepted" => run_cb!(mod_confirm_accepted),
        "mod_confirm_cancelled" => run_cb!(mod_confirm_cancelled),
        "dismiss_mods_error" => run_cb!(dismiss_mods_error),
        "mods_disclosure_continue" => run_cb!(mods_disclosure_continue),
        "mods_disclosure_close" => run_cb!(mods_disclosure_close),
        "mod_install_from_link" => run_cb!(mod_install_from_link, arg_str(0)),
        "mod_install_from_zip" => run_cb!(mod_install_from_zip),
        "mod_elsewhere_cancelled" => run_cb!(mod_elsewhere_cancelled),
        "mod_elsewhere_ready" => run_cb!(mod_elsewhere_ready),
        "open_mod_guide" => run_cb!(open_mod_guide),
        "toggle_mod" => run_cb!(toggle_mod, arg_i32(0)),
        "move_mod" => run_cb!(move_mod, arg_i32(0), arg_i32(1)),
        "open_mod_repository" => run_cb!(open_mod_repository),
        "refresh_mods" => run_cb!(refresh_mods),
        "open_mods_folder" => run_cb!(open_mods_folder),
        "refresh_version_history" => run_cb!(refresh_version_history),
        "select_version_history_source" => run_cb!(select_version_history_source, arg_i32(0)),
        "select_drh_version" => run_cb!(select_drh_version, arg_i32(0)),
        "select_launcher_version" => run_cb!(select_launcher_version, arg_i32(0)),
        "open_selected_version_release" => run_cb!(open_selected_version_release),
        "open_markdown_link" => run_cb!(open_markdown_link, arg_str(0)),
        "install_selected_drh_version" => run_cb!(install_selected_drh_version),
        "cancel_selected_drh_version_install" => run_cb!(cancel_selected_drh_version_install),
        "select_log_source" => run_cb!(select_log_source, arg_i32(0)),
        "select_game_log" => run_cb!(select_game_log, arg_i32(0)),
        "set_hide_haxe_iteratee_log_lines" => run_cb!(set_hide_haxe_iteratee_log_lines, arg_bool(0)),
        "log_wrap_columns_measured" => run_cb!(log_wrap_columns_measured, arg_i32(0), arg_i32(1)),
        "increment_download_cache_limit" => run_cb!(increment_download_cache_limit),
        "decrement_download_cache_limit" => run_cb!(decrement_download_cache_limit),
        "save_general_settings" => run_cb!(save_general_settings),
        "cancel_general_settings" => run_cb!(cancel_general_settings),
        "restore_previous_version" => run_cb!(restore_previous_version),
        "reinstall_current_version" => run_cb!(reinstall_current_version),
        "select_frame_rate_mode" => run_cb!(select_frame_rate_mode, arg_i32(0)),
        "select_frame_rate_preset" => run_cb!(select_frame_rate_preset, arg_f32(0)),
        "save_launch_options" => run_cb!(save_launch_options),
        "select_launch_arguments_mode" => run_cb!(select_launch_arguments_mode, arg_i32(0)),
        "toggle_launch_option" => run_cb!(toggle_launch_option, arg_i32(0), arg_bool(1)),
        "cancel_launch_options" => run_cb!(cancel_launch_options),
        "cancel_close" => run_cb!(cancel_close),
        "confirm_close" => run_cb!(confirm_close),
        "select_home_notice" => run_cb!(select_home_notice, arg_i32(0)),
        "dismiss_home_notice" => run_cb!(dismiss_home_notice),
        "run_home_notice_action" => run_cb!(run_home_notice_action),
        "open_home_notice_link" => run_cb!(open_home_notice_link, arg_str(0)),
        "mod_filter_selected" => run_cb!(mod_filter_selected, arg_i32(0)),
        "mods_enable_all" => run_cb!(mods_enable_all),
        "mods_disable_all" => run_cb!(mods_disable_all),
        "perf_select_preset" => run_cb!(perf_select_preset, arg_i32(0)),
        "perf_set_texture_quality" => run_cb!(perf_set_texture_quality, arg_i32(0)),
        "perf_set_render_scale" => run_cb!(perf_set_render_scale, arg_i32(0)),
        "perf_set_flags" => run_cb!(perf_set_flags, arg_bool(0), arg_bool(1), arg_bool(2), arg_bool(3), arg_bool(4)),
        "perf_set_crowd_flags" => run_cb!(perf_set_crowd_flags, arg_bool(0), arg_bool(1), arg_bool(2), arg_bool(3), arg_bool(4), arg_bool(5)),
        "perf_set_extra_flags" => run_cb!(perf_set_extra_flags, arg_bool(0), arg_bool(1), arg_bool(2)),
        "perf_set_render_threads" => run_cb!(perf_set_render_threads, arg_i32(0)),
        "uninstall_game_booster" => run_cb!(uninstall_game_booster),
        "analyzer_refresh" => run_cb!(analyzer_refresh),
        "analyzer_select_old" => run_cb!(analyzer_select_old, arg_i32(0)),
        "analyzer_select_new" => run_cb!(analyzer_select_new, arg_i32(0)),
        "analyzer_swap" => run_cb!(analyzer_swap),
        "analyzer_latest_pair" => run_cb!(analyzer_latest_pair),
        "analyzer_toggle_only_telemetry" => run_cb!(analyzer_toggle_only_telemetry, arg_bool(0)),
        "analyzer_toggle_dungeon_only" => run_cb!(analyzer_toggle_dungeon_only, arg_bool(0)),
        "analyzer_select_dungeon_filter" => run_cb!(analyzer_select_dungeon_filter, arg_i32(0)),
        "analyzer_search_changed" => run_cb!(analyzer_search_changed, arg_str(0)),
        "analyzer_copy_report" => run_cb!(analyzer_copy_report),
        "perf_use_detected_binary" => run_cb!(perf_use_detected_binary),
        "perf_browse_binary" => run_cb!(perf_browse_binary),
        "perf_clear_binary" => run_cb!(perf_clear_binary),
        _ => {}
    }
}

macro_rules! prop_accessors {
    ($(($get:ident, $set:ident, $field:ident, $ty:ty)),* $(,)?) => {
        impl AppWindow {
            $(
                pub fn $get(&self) -> $ty {
                    self.inner.state.borrow().$field.clone()
                }
                pub fn $set(&self, value: $ty) {
                    self.inner.state.borrow_mut().$field = value;
                    self.mark_dirty();
                }
            )*
        }
    };
}

macro_rules! cb_accessors {
    ($(($on:ident, $invoke:ident, $field:ident, ($($arg_ty:ty),*) -> $ret:ty)),* $(,)?) => {
        impl AppWindow {
            $(
                pub fn $on(&self, cb: impl FnMut($($arg_ty),*) -> $ret + 'static) {
                    self.inner.callbacks.borrow_mut().$field = Some(Box::new(cb));
                }
            )*
        }
    };
}

macro_rules! cb_void_accessors {
    ($(($on:ident, $invoke:ident, $field:ident, ($($arg:ident : $arg_ty:ty),*))),* $(,)?) => {
        impl AppWindow {
            $(
                pub fn $on(&self, cb: impl FnMut($($arg_ty),*) + 'static) {
                    self.inner.callbacks.borrow_mut().$field = Some(Box::new(cb));
                }
                #[allow(dead_code)]
                pub fn $invoke(&self, $($arg : $arg_ty),*) {
                    let cb = self.inner.callbacks.borrow_mut().$field.take();
                    if let Some(mut f) = cb {
                        f($($arg),*);
                        let mut slot = self.inner.callbacks.borrow_mut();
                        if slot.$field.is_none() {
                            slot.$field = Some(f);
                        }
                    }
                }
            )*
        }
    };
}

prop_accessors! {
    (get_install_status, set_install_status, install_status, SharedString),
    (get_version_status, set_version_status, version_status, SharedString),
    (get_install_action_text, set_install_action_text, install_action_text, SharedString),
    (get_install_action_enabled, set_install_action_enabled, install_action_enabled, bool),
    (get_update_check_text, set_update_check_text, update_check_text, SharedString),
    (get_update_check_enabled, set_update_check_enabled, update_check_enabled, bool),
    (get_home_support_text, set_home_support_text, home_support_text, SharedString),
    (get_home_launch_parts, set_home_launch_parts, home_launch_parts, ModelRc<HomeLaunchPart>),
    (get_home_support_kind, set_home_support_kind, home_support_kind, StatusKind),
    (get_home_art, set_home_art, home_art, Image),
    (get_home_busy, set_home_busy, home_busy, bool),
    (get_home_progress, set_home_progress, home_progress, f32),
    (get_home_notice_text, set_home_notice_text, home_notice_text, SharedString),
    (get_home_notice_detail, set_home_notice_detail, home_notice_detail, SharedString),
    (get_home_notice_count, set_home_notice_count, home_notice_count, i32),
    (get_home_notice_index, set_home_notice_index, home_notice_index, i32),
    (get_home_notice_dismissible, set_home_notice_dismissible, home_notice_dismissible, bool),
    (get_home_notice_dismiss_label, set_home_notice_dismiss_label, home_notice_dismiss_label, SharedString),
    (get_home_notice_action_label, set_home_notice_action_label, home_notice_action_label, SharedString),
    (get_home_notice_has_link, set_home_notice_has_link, home_notice_has_link, bool),
    (get_home_notice_link_prefix, set_home_notice_link_prefix, home_notice_link_prefix, SharedString),
    (get_home_notice_link_label, set_home_notice_link_label, home_notice_link_label, SharedString),
    (get_home_notice_link_suffix, set_home_notice_link_suffix, home_notice_link_suffix, SharedString),
    (get_home_notice_link_url, set_home_notice_link_url, home_notice_link_url, SharedString),
    (get_steam_players_count, set_steam_players_count, steam_players_count, SharedString),
    (get_steam_players_detail, set_steam_players_detail, steam_players_detail, SharedString),
    (get_log_lines, set_log_lines, log_lines, ModelRc<LogLineView>),
    (get_game_log_sessions, set_game_log_sessions, game_log_sessions, ModelRc<GameSessionView>),
    (get_game_log_sessions_label, set_game_log_sessions_label, game_log_sessions_label, SharedString),
    (get_game_log_migration_status, set_game_log_migration_status, game_log_migration_status, SharedString),
    (get_refresh_logs_enabled, set_refresh_logs_enabled, refresh_logs_enabled, bool),
    (get_drh_version_entries, set_drh_version_entries, drh_version_entries, ModelRc<VersionEntryView>),
    (get_mods_page, set_mods_page, mods_page, i32),
    (get_mods_installed_tab_text, set_mods_installed_tab_text, mods_installed_tab_text, SharedString),
    (get_mods_catalog_tab_text, set_mods_catalog_tab_text, mods_catalog_tab_text, SharedString),
    (get_mod_entries, set_mod_entries, mod_entries, ModelRc<ModCardView>),
    (get_mod_detail_open, set_mod_detail_open, mod_detail_open, bool),
    (get_mod_list_empty_text, set_mod_list_empty_text, mod_list_empty_text, SharedString),
    (get_mod_search, set_mod_search, mod_search, SharedString),
    (get_mods_hide_installed, set_mods_hide_installed, mods_hide_installed, bool),
    (get_mods_hide_disabled, set_mods_hide_disabled, mods_hide_disabled, bool),
    (get_mod_sort_names, set_mod_sort_names, mod_sort_names, ModelRc<SharedString>),
    (get_mod_sort, set_mod_sort, mod_sort, i32),
    (get_mods_busy, set_mods_busy, mods_busy, bool),
    (get_mods_error, set_mods_error, mods_error, SharedString),
    (get_page_error, set_page_error, page_error, SharedString),
    (get_page_error_page, set_page_error_page, page_error_page, i32),
    (get_page_error_retry, set_page_error_retry, page_error_retry, bool),
    (get_mods_run_text, set_mods_run_text, mods_run_text, SharedString),
    (get_mods_disclosure_visible, set_mods_disclosure_visible, mods_disclosure_visible, bool),
    (get_mods_disclosure_asking, set_mods_disclosure_asking, mods_disclosure_asking, bool),
    (get_mods_run_warning, set_mods_run_warning, mods_run_warning, bool),
    (get_mod_confirm_visible, set_mod_confirm_visible, mod_confirm_visible, bool),
    (get_mod_confirm_title, set_mod_confirm_title, mod_confirm_title, SharedString),
    (get_mod_confirm_text, set_mod_confirm_text, mod_confirm_text, SharedString),
    (get_mod_confirm_button, set_mod_confirm_button, mod_confirm_button, SharedString),
    (get_mod_elsewhere_visible, set_mod_elsewhere_visible, mod_elsewhere_visible, bool),
    (get_mod_elsewhere_link, set_mod_elsewhere_link, mod_elsewhere_link, SharedString),
    (get_mod_elsewhere_working, set_mod_elsewhere_working, mod_elsewhere_working, SharedString),
    (get_mod_elsewhere_error, set_mod_elsewhere_error, mod_elsewhere_error, SharedString),
    (get_mods_index_status, set_mods_index_status, mods_index_status, SharedString),
    (get_mods_updates, set_mods_updates, mods_updates, i32),
    (get_mods_badge, set_mods_badge, mods_badge, SharedString),
    (get_mods_badge_kind, set_mods_badge_kind, mods_badge_kind, NavBadgeKind),
    (get_mod_installed_filter, set_mod_installed_filter, mod_installed_filter, i32),
    (get_mods_installed_count, set_mods_installed_count, mods_installed_count, i32),
    (get_mods_enabled_count, set_mods_enabled_count, mods_enabled_count, i32),
    (get_game_booster_detected, set_game_booster_detected, game_booster_detected, bool),
    (get_perf_preset_index, set_perf_preset_index, perf_preset_index, i32),
    (get_perf_preset_label, set_perf_preset_label, perf_preset_label, SharedString),
    (get_perf_texture_quality, set_perf_texture_quality, perf_texture_quality, i32),
    (get_perf_render_scale, set_perf_render_scale, perf_render_scale, i32),
    (get_perf_no_filters, set_perf_no_filters, perf_no_filters, bool),
    (get_perf_low_vfx, set_perf_low_vfx, perf_low_vfx, bool),
    (get_perf_freeze_bg_anims, set_perf_freeze_bg_anims, perf_freeze_bg_anims, bool),
    (get_perf_no_prop_shadows, set_perf_no_prop_shadows, perf_no_prop_shadows, bool),
    (get_perf_fast_revive_tint, set_perf_fast_revive_tint, perf_fast_revive_tint, bool),
    (get_perf_crowd_boost, set_perf_crowd_boost, perf_crowd_boost, bool),
    (get_perf_floater_cap, set_perf_floater_cap, perf_floater_cap, bool),
    (get_perf_quiet_logs, set_perf_quiet_logs, perf_quiet_logs, bool),
    (get_perf_light_input, set_perf_light_input, perf_light_input, bool),
    (get_perf_gc_tune, set_perf_gc_tune, perf_gc_tune, bool),
    (get_perf_hide_other_damage, set_perf_hide_other_damage, perf_hide_other_damage, bool),
    (get_perf_lighter_ultimates, set_perf_lighter_ultimates, perf_lighter_ultimates, bool),
    (get_perf_telemetry, set_perf_telemetry, perf_telemetry, bool),
    (get_perf_high_priority, set_perf_high_priority, perf_high_priority, bool),
    (get_perf_render_threads, set_perf_render_threads, perf_render_threads, i32),
    (get_perf_custom_binary, set_perf_custom_binary, perf_custom_binary, SharedString),
    (get_perf_detected_binary, set_perf_detected_binary, perf_detected_binary, SharedString),
    (get_perf_active_summary, set_perf_active_summary, perf_active_summary, SharedString),
    (get_perf_recommended_preset, set_perf_recommended_preset, perf_recommended_preset, i32),
    (get_perf_recommended_texture, set_perf_recommended_texture, perf_recommended_texture, i32),
    (get_perf_recommended_threads, set_perf_recommended_threads, perf_recommended_threads, i32),
    (get_perf_recommended_render_scale, set_perf_recommended_render_scale, perf_recommended_render_scale, i32),
    (get_perf_hardware_summary, set_perf_hardware_summary, perf_hardware_summary, SharedString),
    (get_perf_hardware_recommendation, set_perf_hardware_recommendation, perf_hardware_recommendation, SharedString),
    (get_analyzer_sessions, set_analyzer_sessions, analyzer_sessions, ModelRc<AnalyzerSessionRow>),
    (get_analyzer_search, set_analyzer_search, analyzer_search, SharedString),
    (get_analyzer_only_telemetry, set_analyzer_only_telemetry, analyzer_only_telemetry, bool),
    (get_analyzer_dungeon_only, set_analyzer_dungeon_only, analyzer_dungeon_only, bool),
    (get_analyzer_list_summary, set_analyzer_list_summary, analyzer_list_summary, SharedString),
    (get_analyzer_has_sessions, set_analyzer_has_sessions, analyzer_has_sessions, bool),
    (get_analyzer_dungeon_filter_options, set_analyzer_dungeon_filter_options, analyzer_dungeon_filter_options, ModelRc<SharedString>),
    (get_analyzer_dungeon_filter_index, set_analyzer_dungeon_filter_index, analyzer_dungeon_filter_index, i32),
    (get_analyzer_verdict_text, set_analyzer_verdict_text, analyzer_verdict_text, SharedString),
    (get_analyzer_verdict_state, set_analyzer_verdict_state, analyzer_verdict_state, i32),
    (get_analyzer_different_maps, set_analyzer_different_maps, analyzer_different_maps, bool),
    (get_analyzer_copy_label, set_analyzer_copy_label, analyzer_copy_label, SharedString),
    (get_analyzer_old_title, set_analyzer_old_title, analyzer_old_title, SharedString),
    (get_analyzer_old_duration, set_analyzer_old_duration, analyzer_old_duration, SharedString),
    (get_analyzer_old_dungeons, set_analyzer_old_dungeons, analyzer_old_dungeons, SharedString),
    (get_analyzer_old_settings, set_analyzer_old_settings, analyzer_old_settings, SharedString),
    (get_analyzer_old_avg_fps, set_analyzer_old_avg_fps, analyzer_old_avg_fps, SharedString),
    (get_analyzer_old_low1_fps, set_analyzer_old_low1_fps, analyzer_old_low1_fps, SharedString),
    (get_analyzer_old_worst_ms, set_analyzer_old_worst_ms, analyzer_old_worst_ms, SharedString),
    (get_analyzer_old_hitches_50, set_analyzer_old_hitches_50, analyzer_old_hitches_50, SharedString),
    (get_analyzer_old_hitches_small, set_analyzer_old_hitches_small, analyzer_old_hitches_small, SharedString),
    (get_analyzer_old_heap_peak, set_analyzer_old_heap_peak, analyzer_old_heap_peak, SharedString),
    (get_analyzer_old_mod_total, set_analyzer_old_mod_total, analyzer_old_mod_total, SharedString),
    (get_analyzer_old_mod_breakdown, set_analyzer_old_mod_breakdown, analyzer_old_mod_breakdown, SharedString),
    (get_analyzer_old_health, set_analyzer_old_health, analyzer_old_health, SharedString),
    (get_analyzer_old_health_level, set_analyzer_old_health_level, analyzer_old_health_level, i32),
    (get_analyzer_new_title, set_analyzer_new_title, analyzer_new_title, SharedString),
    (get_analyzer_new_duration, set_analyzer_new_duration, analyzer_new_duration, SharedString),
    (get_analyzer_new_dungeons, set_analyzer_new_dungeons, analyzer_new_dungeons, SharedString),
    (get_analyzer_new_settings, set_analyzer_new_settings, analyzer_new_settings, SharedString),
    (get_analyzer_new_avg_fps, set_analyzer_new_avg_fps, analyzer_new_avg_fps, SharedString),
    (get_analyzer_new_low1_fps, set_analyzer_new_low1_fps, analyzer_new_low1_fps, SharedString),
    (get_analyzer_new_worst_ms, set_analyzer_new_worst_ms, analyzer_new_worst_ms, SharedString),
    (get_analyzer_new_hitches_50, set_analyzer_new_hitches_50, analyzer_new_hitches_50, SharedString),
    (get_analyzer_new_hitches_small, set_analyzer_new_hitches_small, analyzer_new_hitches_small, SharedString),
    (get_analyzer_new_heap_peak, set_analyzer_new_heap_peak, analyzer_new_heap_peak, SharedString),
    (get_analyzer_new_mod_total, set_analyzer_new_mod_total, analyzer_new_mod_total, SharedString),
    (get_analyzer_new_mod_breakdown, set_analyzer_new_mod_breakdown, analyzer_new_mod_breakdown, SharedString),
    (get_analyzer_new_health, set_analyzer_new_health, analyzer_new_health, SharedString),
    (get_analyzer_new_health_level, set_analyzer_new_health_level, analyzer_new_health_level, i32),
    (get_analyzer_delta_avg_fps, set_analyzer_delta_avg_fps, analyzer_delta_avg_fps, SharedString),
    (get_analyzer_delta_avg_fps_state, set_analyzer_delta_avg_fps_state, analyzer_delta_avg_fps_state, i32),
    (get_analyzer_delta_low1_fps, set_analyzer_delta_low1_fps, analyzer_delta_low1_fps, SharedString),
    (get_analyzer_delta_low1_fps_state, set_analyzer_delta_low1_fps_state, analyzer_delta_low1_fps_state, i32),
    (get_analyzer_delta_worst_ms, set_analyzer_delta_worst_ms, analyzer_delta_worst_ms, SharedString),
    (get_analyzer_delta_worst_ms_state, set_analyzer_delta_worst_ms_state, analyzer_delta_worst_ms_state, i32),
    (get_analyzer_delta_hitches_50, set_analyzer_delta_hitches_50, analyzer_delta_hitches_50, SharedString),
    (get_analyzer_delta_hitches_50_state, set_analyzer_delta_hitches_50_state, analyzer_delta_hitches_50_state, i32),
    (get_analyzer_delta_hitches_small, set_analyzer_delta_hitches_small, analyzer_delta_hitches_small, SharedString),
    (get_analyzer_delta_hitches_small_state, set_analyzer_delta_hitches_small_state, analyzer_delta_hitches_small_state, i32),
    (get_analyzer_delta_heap_peak, set_analyzer_delta_heap_peak, analyzer_delta_heap_peak, SharedString),
    (get_analyzer_delta_heap_peak_state, set_analyzer_delta_heap_peak_state, analyzer_delta_heap_peak_state, i32),
    (get_analyzer_delta_mod_impact, set_analyzer_delta_mod_impact, analyzer_delta_mod_impact, SharedString),
    (get_analyzer_delta_mod_impact_state, set_analyzer_delta_mod_impact_state, analyzer_delta_mod_impact_state, i32),
    (get_analyzer_delta_settings, set_analyzer_delta_settings, analyzer_delta_settings, SharedString),
    (get_analyzer_old_upload_gc, set_analyzer_old_upload_gc, analyzer_old_upload_gc, SharedString),
    (get_analyzer_new_upload_gc, set_analyzer_new_upload_gc, analyzer_new_upload_gc, SharedString),
    (get_analyzer_old_spikes, set_analyzer_old_spikes, analyzer_old_spikes, SharedString),
    (get_analyzer_new_spikes, set_analyzer_new_spikes, analyzer_new_spikes, SharedString),
    (get_analyzer_old_chart, set_analyzer_old_chart, analyzer_old_chart, ModelRc<AnalyzerChartPoint>),
    (get_analyzer_new_chart, set_analyzer_new_chart, analyzer_new_chart, ModelRc<AnalyzerChartPoint>),
    (get_selected_mod_title, set_selected_mod_title, selected_mod_title, SharedString),
    (get_selected_mod_description, set_selected_mod_description, selected_mod_description, SharedString),
    (get_selected_mod_author, set_selected_mod_author, selected_mod_author, SharedString),
    (get_selected_mod_owner, set_selected_mod_owner, selected_mod_owner, SharedString),
    (get_selected_mod_stats, set_selected_mod_stats, selected_mod_stats, SharedString),
    (get_selected_mod_folder_visible, set_selected_mod_folder_visible, selected_mod_folder_visible, bool),
    (get_mod_list_scroll, set_mod_list_scroll, mod_list_scroll, f32),
    (get_mod_detail_scroll, set_mod_detail_scroll, mod_detail_scroll, f32),
    (get_selected_mod_tags, set_selected_mod_tags, selected_mod_tags, ModelRc<ModTagView>),
    (get_selected_mod_blocks, set_selected_mod_blocks, selected_mod_blocks, ModelRc<MarkdownBlockView>),
    (get_selected_mod_primary_text, set_selected_mod_primary_text, selected_mod_primary_text, SharedString),
    (get_selected_mod_primary_enabled, set_selected_mod_primary_enabled, selected_mod_primary_enabled, bool),
    (get_selected_mod_update_text, set_selected_mod_update_text, selected_mod_update_text, SharedString),
    (get_selected_mod_uninstall_visible, set_selected_mod_uninstall_visible, selected_mod_uninstall_visible, bool),
    (get_selected_mod_repository_enabled, set_selected_mod_repository_enabled, selected_mod_repository_enabled, bool),
    (get_launcher_version_entries, set_launcher_version_entries, launcher_version_entries, ModelRc<VersionEntryView>),
    (get_selected_version_changelog_blocks, set_selected_version_changelog_blocks, selected_version_changelog_blocks, ModelRc<MarkdownBlockView>),
    (get_drh_version_list_label, set_drh_version_list_label, drh_version_list_label, SharedString),
    (get_launcher_version_list_label, set_launcher_version_list_label, launcher_version_list_label, SharedString),
    (get_launcher_log_wrap_columns, set_launcher_log_wrap_columns, launcher_log_wrap_columns, i32),
    (get_game_log_wrap_columns, set_game_log_wrap_columns, game_log_wrap_columns, i32),
    (get_log_source, set_log_source, log_source, i32),
    (get_selected_game_log_index, set_selected_game_log_index, selected_game_log_index, i32),
    (get_launcher_log_content_y, set_launcher_log_content_y, launcher_log_content_y, f32),
    (get_launcher_log_position_known, set_launcher_log_position_known, launcher_log_position_known, bool),
    (get_launcher_log_at_end, set_launcher_log_at_end, launcher_log_at_end, bool),
    (get_game_log_content_y, set_game_log_content_y, game_log_content_y, f32),
    (get_game_log_position_known, set_game_log_position_known, game_log_position_known, bool),
    (get_game_log_at_end, set_game_log_at_end, game_log_at_end, bool),
    (get_selected_game_log_id, set_selected_game_log_id, selected_game_log_id, SharedString),
    (get_selected_game_log_title, set_selected_game_log_title, selected_game_log_title, SharedString),
    (get_selected_game_log_enabled, set_selected_game_log_enabled, selected_game_log_enabled, bool),
    (get_launcher_log_title, set_launcher_log_title, launcher_log_title, SharedString),
    (get_log_meta, set_log_meta, log_meta, SharedString),
    (get_hide_haxe_iteratee_log_lines, set_hide_haxe_iteratee_log_lines, hide_haxe_iteratee_log_lines, bool),
    (get_launcher_version, set_launcher_version, launcher_version, SharedString),
    (get_launcher_update_visible, set_launcher_update_visible, launcher_update_visible, bool),
    (get_launcher_update_status, set_launcher_update_status, launcher_update_status, SharedString),
    (get_launcher_update_action_text, set_launcher_update_action_text, launcher_update_action_text, SharedString),
    (get_launcher_update_action_enabled, set_launcher_update_action_enabled, launcher_update_action_enabled, bool),
    (get_linux_integration_visible, set_linux_integration_visible, linux_integration_visible, bool),
    (get_linux_integration_advanced, set_linux_integration_advanced, linux_integration_advanced, bool),
    (get_linux_integration_status, set_linux_integration_status, linux_integration_status, SharedString),
    (get_linux_integration_path, set_linux_integration_path, linux_integration_path, SharedString),
    (get_open_linux_integration_folder_enabled, set_open_linux_integration_folder_enabled, open_linux_integration_folder_enabled, bool),
    (get_linux_integration_action_text, set_linux_integration_action_text, linux_integration_action_text, SharedString),
    (get_linux_integration_action_enabled, set_linux_integration_action_enabled, linux_integration_action_enabled, bool),
    (get_config_path, set_config_path, config_path, SharedString),
    (get_install_folder_path, set_install_folder_path, install_folder_path, SharedString),
    (get_download_cache_limit, set_download_cache_limit, download_cache_limit, SharedString),
    (get_saved_download_cache_limit, set_saved_download_cache_limit, saved_download_cache_limit, SharedString),
    (get_download_cache_save_text, set_download_cache_save_text, download_cache_save_text, SharedString),
    (get_download_cache_limit_error, set_download_cache_limit_error, download_cache_limit_error, SharedString),
    (get_hide_official_ownership_notice, set_hide_official_ownership_notice, hide_official_ownership_notice, bool),
    (get_saved_hide_official_ownership_notice, set_saved_hide_official_ownership_notice, saved_hide_official_ownership_notice, bool),
    (get_start_steam_with_launcher, set_start_steam_with_launcher, start_steam_with_launcher, bool),
    (get_saved_start_steam_with_launcher, set_saved_start_steam_with_launcher, saved_start_steam_with_launcher, bool),
    (get_hide_launcher_while_playing, set_hide_launcher_while_playing, hide_launcher_while_playing, bool),
    (get_saved_hide_launcher_while_playing, set_saved_hide_launcher_while_playing, saved_hide_launcher_while_playing, bool),
    (get_drh_previews, set_drh_previews, drh_previews, bool),
    (get_saved_drh_previews, set_saved_drh_previews, saved_drh_previews, bool),
    (get_pre_launch_command, set_pre_launch_command, pre_launch_command, SharedString),
    (get_pre_launch_command_error, set_pre_launch_command_error, pre_launch_command_error, SharedString),
    (get_frame_rate_controls_visible, set_frame_rate_controls_visible, frame_rate_controls_visible, bool),
    (get_frame_rate_supported, set_frame_rate_supported, frame_rate_supported, bool),
    (get_frame_rate_in_game, set_frame_rate_in_game, frame_rate_in_game, bool),
    (get_frame_rate_mode, set_frame_rate_mode, frame_rate_mode, i32),
    (get_saved_frame_rate_mode, set_saved_frame_rate_mode, saved_frame_rate_mode, i32),
    (get_game_frame_rate, set_game_frame_rate, game_frame_rate, SharedString),
    (get_saved_game_frame_rate, set_saved_game_frame_rate, saved_game_frame_rate, SharedString),
    (get_game_frame_rate_error, set_game_frame_rate_error, game_frame_rate_error, SharedString),
    (get_frame_rate_notice, set_frame_rate_notice, frame_rate_notice, SharedString),
    (get_frame_rate_presets, set_frame_rate_presets, frame_rate_presets, ModelRc<i32>),
    (get_frame_rate_preset_index, set_frame_rate_preset_index, frame_rate_preset_index, f32),
    (get_frame_rate_preset_maximum, set_frame_rate_preset_maximum, frame_rate_preset_maximum, f32),
    (get_launch_arguments_mode, set_launch_arguments_mode, launch_arguments_mode, i32),
    (get_custom_game_args, set_custom_game_args, custom_game_args, SharedString),
    (get_saved_pre_launch_command, set_saved_pre_launch_command, saved_pre_launch_command, SharedString),
    (get_saved_launch_arguments_mode, set_saved_launch_arguments_mode, saved_launch_arguments_mode, i32),
    (get_saved_custom_game_args, set_saved_custom_game_args, saved_custom_game_args, SharedString),
    (get_launch_options_save_text, set_launch_options_save_text, launch_options_save_text, SharedString),
    (get_launch_options_empty_text, set_launch_options_empty_text, launch_options_empty_text, SharedString),
    (get_launch_argument_controls_visible, set_launch_argument_controls_visible, launch_argument_controls_visible, bool),
    (get_launch_argument_modes_enabled, set_launch_argument_modes_enabled, launch_argument_modes_enabled, bool),
    (get_launch_options, set_launch_options, launch_options, ModelRc<LaunchOptionView>),
    (get_launch_options_state, set_launch_options_state, launch_options_state, SharedString),
    (get_saved_launch_options_state, set_saved_launch_options_state, saved_launch_options_state, SharedString),
    (get_open_install_folder_enabled, set_open_install_folder_enabled, open_install_folder_enabled, bool),
    (get_open_logs_folder_enabled, set_open_logs_folder_enabled, open_logs_folder_enabled, bool),
    (get_restore_previous_enabled, set_restore_previous_enabled, restore_previous_enabled, bool),
    (get_restore_previous_text, set_restore_previous_text, restore_previous_text, SharedString),
    (get_reinstall_current_enabled, set_reinstall_current_enabled, reinstall_current_enabled, bool),
    (get_reinstall_current_text, set_reinstall_current_text, reinstall_current_text, SharedString),
    (get_active_page, set_active_page, active_page, i32),
    (get_version_history_page, set_version_history_page, version_history_page, i32),
    (get_selected_drh_version_index, set_selected_drh_version_index, selected_drh_version_index, i32),
    (get_wanted_drh_version, set_wanted_drh_version, wanted_drh_version, SharedString),
    (get_reveal_drh_version, set_reveal_drh_version, reveal_drh_version, bool),
    (get_selected_launcher_version_index, set_selected_launcher_version_index, selected_launcher_version_index, i32),
    (get_version_history_loading, set_version_history_loading, version_history_loading, bool),
    (get_refresh_version_history_enabled, set_refresh_version_history_enabled, refresh_version_history_enabled, bool),
    (get_selected_version_title, set_selected_version_title, selected_version_title, SharedString),
    (get_selected_version_detail, set_selected_version_detail, selected_version_detail, SharedString),
    (get_selected_version_release_enabled, set_selected_version_release_enabled, selected_version_release_enabled, bool),
    (get_selected_version_action_text, set_selected_version_action_text, selected_version_action_text, SharedString),
    (get_selected_version_action_enabled, set_selected_version_action_enabled, selected_version_action_enabled, bool),
    (get_selected_version_replace_confirmation_visible, set_selected_version_replace_confirmation_visible, selected_version_replace_confirmation_visible, bool),
    (get_selected_version_replace_confirmation_text, set_selected_version_replace_confirmation_text, selected_version_replace_confirmation_text, SharedString),
    (get_settings_page, set_settings_page, settings_page, i32),
    (get_advanced_settings_open, set_advanced_settings_open, advanced_settings_open, bool),
    (get_help_menu_open, set_help_menu_open, help_menu_open, bool),
    (get_more_mods_open, set_more_mods_open, more_mods_open, bool),
    (get_close_confirmation_visible, set_close_confirmation_visible, close_confirmation_visible, bool),
    (get_close_confirmation_busy, set_close_confirmation_busy, close_confirmation_busy, bool),
    (get_close_confirmation_error, set_close_confirmation_error, close_confirmation_error, SharedString),
    (get_appimage_dialog_visible, set_appimage_dialog_visible, appimage_dialog_visible, bool),
    (get_appimage_dialog_mode, set_appimage_dialog_mode, appimage_dialog_mode, i32),
    (get_appimage_dialog_busy, set_appimage_dialog_busy, appimage_dialog_busy, bool),
    (get_appimage_dialog_error, set_appimage_dialog_error, appimage_dialog_error, SharedString),
}

cb_void_accessors! {
    (on_install_or_play, invoke_install_or_play, install_or_play, ()),
    (on_check_updates, invoke_check_updates, check_updates, ()),
    (on_home_shown, invoke_home_shown, home_shown, ()),
    (on_open_config_folder, invoke_open_config_folder, open_config_folder, ()),
    (on_open_install_folder, invoke_open_install_folder, open_install_folder, ()),
    (on_open_logs_folder, invoke_open_logs_folder, open_logs_folder, ()),
    (on_open_selected_game_log, invoke_open_selected_game_log, open_selected_game_log, ()),
    (on_open_discord_link, invoke_open_discord_link, open_discord_link, ()),
    (on_open_drh_github_link, invoke_open_drh_github_link, open_drh_github_link, ()),
    (on_open_drhl_github_link, invoke_open_drhl_github_link, open_drhl_github_link, ()),
    (on_open_ax4_github_link, invoke_open_ax4_github_link, open_ax4_github_link, ()),
    (on_launcher_update_action, invoke_launcher_update_action, launcher_update_action, ()),
    (on_linux_integration_action, invoke_linux_integration_action, linux_integration_action, ()),
    (on_open_linux_integration_folder, invoke_open_linux_integration_folder, open_linux_integration_folder, ()),
    (on_cancel_appimage_dialog, invoke_cancel_appimage_dialog, cancel_appimage_dialog, ()),
    (on_confirm_appimage_action, invoke_confirm_appimage_action, confirm_appimage_action, ()),
    (on_refresh_logs, invoke_refresh_logs, refresh_logs, ()),
    (on_ensure_logs, invoke_ensure_logs, ensure_logs, ()),
    (on_ensure_version_history, invoke_ensure_version_history, ensure_version_history, ()),
    (on_refresh_version_statuses, invoke_refresh_version_statuses, refresh_version_statuses, ()),
    (on_ensure_mods, invoke_ensure_mods, ensure_mods, ()),
    (on_select_mods_page, invoke_select_mods_page, select_mods_page, (tab: i32)),
    (on_select_mod, invoke_select_mod, select_mod, (row: i32)),
    (on_mod_search_edited, invoke_mod_search_edited, mod_search_edited, (text: SharedString)),
    (on_mod_sort_selected, invoke_mod_sort_selected, mod_sort_selected, (sort: i32)),
    (on_mods_hide_installed_toggled, invoke_mods_hide_installed_toggled, mods_hide_installed_toggled, (hide: bool)),
    (on_mods_hide_disabled_toggled, invoke_mods_hide_disabled_toggled, mods_hide_disabled_toggled, (hide: bool)),
    (on_mod_primary_action, invoke_mod_primary_action, mod_primary_action, ()),
    (on_mod_update, invoke_mod_update, mod_update, ()),
    (on_mods_update_all, invoke_mods_update_all, mods_update_all, ()),
    (on_mod_uninstall, invoke_mod_uninstall, mod_uninstall, ()),
    (on_open_mod_folder, invoke_open_mod_folder, open_mod_folder, ()),
    (on_mod_confirm_accepted, invoke_mod_confirm_accepted, mod_confirm_accepted, ()),
    (on_mod_confirm_cancelled, invoke_mod_confirm_cancelled, mod_confirm_cancelled, ()),
    (on_dismiss_mods_error, invoke_dismiss_mods_error, dismiss_mods_error, ()),
    (on_mods_disclosure_continue, invoke_mods_disclosure_continue, mods_disclosure_continue, ()),
    (on_mods_disclosure_close, invoke_mods_disclosure_close, mods_disclosure_close, ()),
    (on_mod_install_from_link, invoke_mod_install_from_link, mod_install_from_link, (link: SharedString)),
    (on_mod_install_from_zip, invoke_mod_install_from_zip, mod_install_from_zip, ()),
    (on_mod_elsewhere_cancelled, invoke_mod_elsewhere_cancelled, mod_elsewhere_cancelled, ()),
    (on_mod_elsewhere_ready, invoke_mod_elsewhere_ready, mod_elsewhere_ready, ()),
    (on_open_mod_guide, invoke_open_mod_guide, open_mod_guide, ()),
    (on_toggle_mod, invoke_toggle_mod, toggle_mod, (row: i32)),
    (on_move_mod, invoke_move_mod, move_mod, (row: i32, delta: i32)),
    (on_open_mod_repository, invoke_open_mod_repository, open_mod_repository, ()),
    (on_refresh_mods, invoke_refresh_mods, refresh_mods, ()),
    (on_open_mods_folder, invoke_open_mods_folder, open_mods_folder, ()),
    (on_refresh_version_history, invoke_refresh_version_history, refresh_version_history, ()),
    (on_select_version_history_source, invoke_select_version_history_source, select_version_history_source, (source: i32)),
    (on_select_drh_version, invoke_select_drh_version, select_drh_version, (index: i32)),
    (on_select_launcher_version, invoke_select_launcher_version, select_launcher_version, (index: i32)),
    (on_open_selected_version_release, invoke_open_selected_version_release, open_selected_version_release, ()),
    (on_open_markdown_link, invoke_open_markdown_link, open_markdown_link, (url: SharedString)),
    (on_install_selected_drh_version, invoke_install_selected_drh_version, install_selected_drh_version, ()),
    (on_cancel_selected_drh_version_install, invoke_cancel_selected_drh_version_install, cancel_selected_drh_version_install, ()),
    (on_select_log_source, invoke_select_log_source, select_log_source, (source: i32)),
    (on_select_game_log, invoke_select_game_log, select_game_log, (index: i32)),
    (on_set_hide_haxe_iteratee_log_lines, invoke_set_hide_haxe_iteratee_log_lines, set_hide_haxe_iteratee_log_lines, (hide: bool)),
    (on_log_wrap_columns_measured, invoke_log_wrap_columns_measured, log_wrap_columns_measured, (source: i32, columns: i32)),
    (on_increment_download_cache_limit, invoke_increment_download_cache_limit, increment_download_cache_limit, ()),
    (on_decrement_download_cache_limit, invoke_decrement_download_cache_limit, decrement_download_cache_limit, ()),
    (on_save_general_settings, invoke_save_general_settings, save_general_settings, ()),
    (on_cancel_general_settings, invoke_cancel_general_settings, cancel_general_settings, ()),
    (on_restore_previous_version, invoke_restore_previous_version, restore_previous_version, ()),
    (on_reinstall_current_version, invoke_reinstall_current_version, reinstall_current_version, ()),
    (on_select_frame_rate_mode, invoke_select_frame_rate_mode, select_frame_rate_mode, (mode: i32)),
    (on_select_frame_rate_preset, invoke_select_frame_rate_preset, select_frame_rate_preset, (index: f32)),
    (on_save_launch_options, invoke_save_launch_options, save_launch_options, ()),
    (on_select_launch_arguments_mode, invoke_select_launch_arguments_mode, select_launch_arguments_mode, (mode: i32)),
    (on_toggle_launch_option, invoke_toggle_launch_option, toggle_launch_option, (index: i32, checked: bool)),
    (on_cancel_launch_options, invoke_cancel_launch_options, cancel_launch_options, ()),
    (on_cancel_close, invoke_cancel_close, cancel_close, ()),
    (on_confirm_close, invoke_confirm_close, confirm_close, ()),
    (on_select_home_notice, invoke_select_home_notice, select_home_notice, (index: i32)),
    (on_dismiss_home_notice, invoke_dismiss_home_notice, dismiss_home_notice, ()),
    (on_run_home_notice_action, invoke_run_home_notice_action, run_home_notice_action, ()),
    (on_open_home_notice_link, invoke_open_home_notice_link, open_home_notice_link, (url: SharedString)),
    (on_mod_filter_selected, invoke_mod_filter_selected, mod_filter_selected, (filter: i32)),
    (on_mods_enable_all, invoke_mods_enable_all, mods_enable_all, ()),
    (on_mods_disable_all, invoke_mods_disable_all, mods_disable_all, ()),
    (on_perf_select_preset, invoke_perf_select_preset, perf_select_preset, (preset_index: i32)),
    (on_perf_set_texture_quality, invoke_perf_set_texture_quality, perf_set_texture_quality, (quality_index: i32)),
    (on_perf_set_render_scale, invoke_perf_set_render_scale, perf_set_render_scale, (scale_index: i32)),
    (on_perf_set_flags, invoke_perf_set_flags, perf_set_flags, (a: bool, b: bool, c: bool, d: bool, e: bool)),
    (on_perf_set_crowd_flags, invoke_perf_set_crowd_flags, perf_set_crowd_flags, (a: bool, b: bool, c: bool, d: bool, e: bool, f: bool)),
    (on_perf_set_extra_flags, invoke_perf_set_extra_flags, perf_set_extra_flags, (a: bool, b: bool, c: bool)),
    (on_perf_set_render_threads, invoke_perf_set_render_threads, perf_set_render_threads, (threads: i32)),
    (on_uninstall_game_booster, invoke_uninstall_game_booster, uninstall_game_booster, ()),
    (on_analyzer_refresh, invoke_analyzer_refresh, analyzer_refresh, ()),
    (on_analyzer_select_old, invoke_analyzer_select_old, analyzer_select_old, (id: i32)),
    (on_analyzer_select_new, invoke_analyzer_select_new, analyzer_select_new, (id: i32)),
    (on_analyzer_swap, invoke_analyzer_swap, analyzer_swap, ()),
    (on_analyzer_latest_pair, invoke_analyzer_latest_pair, analyzer_latest_pair, ()),
    (on_analyzer_toggle_only_telemetry, invoke_analyzer_toggle_only_telemetry, analyzer_toggle_only_telemetry, (enabled: bool)),
    (on_analyzer_toggle_dungeon_only, invoke_analyzer_toggle_dungeon_only, analyzer_toggle_dungeon_only, (enabled: bool)),
    (on_analyzer_select_dungeon_filter, invoke_analyzer_select_dungeon_filter, analyzer_select_dungeon_filter, (index: i32)),
    (on_analyzer_search_changed, invoke_analyzer_search_changed, analyzer_search_changed, (query: SharedString)),
    (on_analyzer_copy_report, invoke_analyzer_copy_report, analyzer_copy_report, ()),
    (on_perf_use_detected_binary, invoke_perf_use_detected_binary, perf_use_detected_binary, ()),
    (on_perf_browse_binary, invoke_perf_browse_binary, perf_browse_binary, ()),
    (on_perf_clear_binary, invoke_perf_clear_binary, perf_clear_binary, ()),
}

cb_accessors! {
    (on_copy_log_selection, invoke_copy_log_selection, copy_log_selection, (i32, i32, i32, i32) -> SharedString),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_callbacks_allows_reentrant_invoke_and_restores_handlers() {
        let callbacks = Rc::new(RefCell::new(Callbacks::default()));
        let log = Rc::new(RefCell::new(Vec::<String>::new()));

        {
            let log_inner = Rc::clone(&log);
            callbacks.borrow_mut().select_mods_page = Some(Box::new(move |tab| {
                log_inner.borrow_mut().push(format!("select:{tab}"));
            }));
        }
        {
            let cbs_reenter = Rc::clone(&callbacks);
            let log_outer = Rc::clone(&log);
            callbacks.borrow_mut().mod_confirm_accepted = Some(Box::new(move || {
                log_outer.borrow_mut().push("confirm:start".to_string());
                dispatch_callbacks(
                    &cbs_reenter,
                    "select_mods_page",
                    &[serde_json::json!(0)],
                );
                log_outer.borrow_mut().push("confirm:end".to_string());
            }));
        }

        dispatch_callbacks(&callbacks, "mod_confirm_accepted", &[]);
        dispatch_callbacks(&callbacks, "mod_confirm_accepted", &[]);

        assert_eq!(
            *log.borrow(),
            vec![
                "confirm:start",
                "select:0",
                "confirm:end",
                "confirm:start",
                "select:0",
                "confirm:end",
            ]
        );
        assert!(callbacks.borrow().mod_confirm_accepted.is_some());
        assert!(callbacks.borrow().select_mods_page.is_some());
    }
}
