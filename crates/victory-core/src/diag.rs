//! Centralized, asynchronous runtime tracing and diagnostics for Lattice.
//!
//! Captures every instrumented Xbox GDK, Win32, D3D12.X, shader, PSO, resource,
//! XMem, CPU/thread/exception, DirectStorage/VFS, audio, input, and frame event
//! with microsecond timing, OS thread ID, call sequence count, status
//! classification, and automatic GDK 261000 header/HRESULT resolution.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use crate::gdk_headers::GdkHeaderIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum LogMode {
    Summary = 0,
    Debug = 1,
    Trace = 2,
}

impl LogMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "summary" | "info" | "0" => Some(Self::Summary),
            "debug" | "1" => Some(Self::Debug),
            "trace" | "full" | "all" | "2" => Some(Self::Trace),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "SUMMARY",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Debug,
            2 => Self::Trace,
            _ => Self::Summary,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Subsystem {
    GdkApi = 0,
    Win32Api = 1,
    D3D12X = 2,
    Shader = 3,
    Pipeline = 4,
    Resource = 5,
    XMem = 6,
    CpuThread = 7,
    DStorageVfs = 8,
    Audio = 9,
    Input = 10,
    XGameRuntime = 11,
    Frame = 12,
}

impl Subsystem {
    pub const ALL: [Self; 13] = [
        Self::GdkApi,
        Self::Win32Api,
        Self::D3D12X,
        Self::Shader,
        Self::Pipeline,
        Self::Resource,
        Self::XMem,
        Self::CpuThread,
        Self::DStorageVfs,
        Self::Audio,
        Self::Input,
        Self::XGameRuntime,
        Self::Frame,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::GdkApi => "GDK_API",
            Self::Win32Api => "WIN32_API",
            Self::D3D12X => "D3D12_X",
            Self::Shader => "SHADER",
            Self::Pipeline => "PIPELINE",
            Self::Resource => "RESOURCE",
            Self::XMem => "XMEM",
            Self::CpuThread => "CPU_THREAD",
            Self::DStorageVfs => "DSTORAGE_VFS",
            Self::Audio => "AUDIO",
            Self::Input => "INPUT",
            Self::XGameRuntime => "XGAMERUNTIME",
            Self::Frame => "FRAME",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum OpStatus {
    Success = 0,
    Warning = 1,
    Failed = 2,
    Unsupported = 3,
    Fallback = 4,
    Unimplemented = 5,
    Dropped = 6,
    Approximated = 7,
}

impl OpStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "SUCCESS",
            Self::Warning => "WARNING",
            Self::Failed => "FAILED",
            Self::Unsupported => "UNSUPPORTED",
            Self::Fallback => "FALLBACK",
            Self::Unimplemented => "UNIMPLEMENTED",
            Self::Dropped => "DROPPED",
            Self::Approximated => "APPROXIMATED",
        }
    }

    pub fn is_problem(self) -> bool {
        self != Self::Success
    }
}

#[derive(Debug, Clone, Default)]
pub struct FrameSnapshot {
    pub presents: u64,
    pub fps: f64,
    pub frame_ms: f64,
    pub cpu_ms: f64,
    pub gpu_ms: f64,
    pub upload_ms: f64,
    pub raw_create_ms: f64,
    pub exec_ms: f64,
    pub pso_compile_ms: f64,
    pub present_ms: f64,
    pub wait_ms: f64,
    pub draws: u64,
    pub dispatches: u64,
    pub mesh_dispatches: u64,
    pub cmdlists: u64,
    pub pso_native: u64,
    pub pso_translated: u64,
    pub pso_fallback: u64,
    pub pso_approximated: u64,
    pub pso_failed: u64,
    pub dropped_work: u64,
    pub stage_native: u64,
    pub stage_scarlett: u64,
    pub stage_unsupported: u64,
    pub live_textures: u64,
    pub bg_queue_len: u64,
    pub vram_used_gib: f64,
    pub vram_budget_gib: f64,
    pub ram_ws_gib: f64,
    pub total_errors: u64,
    pub gpu_ready: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FramePercentiles {
    pub frames: u64,
    pub avg_fps: f64,
    pub low_1pct_fps: f64,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub render_crit_ms: f64,
    pub worker_cumul_ms: f64,
}

#[derive(Debug, Clone)]
pub struct DiagSessionConfig {
    pub mode: LogMode,
    pub log_dir: PathBuf,
    pub title_name: String,
    pub console_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct DiagSessionInfo {
    pub mode: LogMode,
    pub log_path: PathBuf,
    pub report_path: PathBuf,
    pub console_enabled: bool,
}

#[derive(Debug)]
pub struct OpMetrics {
    pub subsystem: Subsystem,
    pub api: &'static str,
    pub resolved_gdk: Mutex<Option<String>>,
    pub calls: AtomicU64,
    pub success: AtomicU64,
    pub warning: AtomicU64,
    pub failed: AtomicU64,
    pub unsupported: AtomicU64,
    pub fallback: AtomicU64,
    pub unimplemented: AtomicU64,
    pub dropped: AtomicU64,
    pub approximated: AtomicU64,
    pub repeated_problems: AtomicU64,
    pub unique_keys: Mutex<HashSet<u64>>,
    pub total_ns: AtomicU64,
    pub max_ns: AtomicU64,
    pub last_result: AtomicI64,
    pub last_status: AtomicU8,
    pub last_detail: Mutex<Option<String>>,
}

impl OpMetrics {
    fn new(subsystem: Subsystem, api: &'static str, resolved_gdk: Option<String>) -> Self {
        Self {
            subsystem,
            api,
            resolved_gdk: Mutex::new(resolved_gdk),
            calls: AtomicU64::new(0),
            success: AtomicU64::new(0),
            warning: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            unsupported: AtomicU64::new(0),
            fallback: AtomicU64::new(0),
            unimplemented: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            approximated: AtomicU64::new(0),
            repeated_problems: AtomicU64::new(0),
            unique_keys: Mutex::new(HashSet::new()),
            total_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            last_result: AtomicI64::new(0),
            last_status: AtomicU8::new(OpStatus::Success as u8),
            last_detail: Mutex::new(None),
        }
    }

    fn record(
        &self,
        duration_ns: u64,
        result_code: i64,
        status: OpStatus,
        unique_key: Option<u64>,
        resolved_gdk: Option<&str>,
        detail: Option<&str>,
    ) -> (u64, u64) {
        let seq = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        let status_seq = match status {
            OpStatus::Success => self.success.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Warning => self.warning.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Failed => self.failed.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Unsupported => self.unsupported.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Fallback => self.fallback.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Unimplemented => self.unimplemented.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Dropped => self.dropped.fetch_add(1, Ordering::Relaxed) + 1,
            OpStatus::Approximated => self.approximated.fetch_add(1, Ordering::Relaxed) + 1,
        };
        if status.is_problem() {
            if let Some(k) = unique_key {
                if let Ok(mut keys) = self.unique_keys.lock() {
                    if keys.contains(&k) {
                        self.repeated_problems.fetch_add(1, Ordering::Relaxed);
                    } else if keys.len() < 16_384 {
                        keys.insert(k);
                    }
                }
            }
        }
        self.total_ns.fetch_add(duration_ns, Ordering::Relaxed);
        let _ = self.max_ns.fetch_max(duration_ns, Ordering::Relaxed);
        self.last_result.store(result_code, Ordering::Relaxed);
        self.last_status.store(status as u8, Ordering::Relaxed);
        if let Some(gdk) = resolved_gdk {
            if let Ok(mut g) = self.resolved_gdk.lock() {
                if g.is_none() {
                    *g = Some(gdk.to_string());
                }
            }
        }
        if let Some(d) = detail {
            if status != OpStatus::Success || seq == 1 {
                if let Ok(mut last) = self.last_detail.lock() {
                    *last = Some(d.to_string());
                }
            }
        }
        (seq, status_seq)
    }

    pub fn non_success_count(&self) -> u64 {
        self.warning.load(Ordering::Relaxed)
            + self.failed.load(Ordering::Relaxed)
            + self.unsupported.load(Ordering::Relaxed)
            + self.fallback.load(Ordering::Relaxed)
            + self.unimplemented.load(Ordering::Relaxed)
            + self.dropped.load(Ordering::Relaxed)
            + self.approximated.load(Ordering::Relaxed)
    }

    pub fn unique_key_count(&self) -> usize {
        self.unique_keys.lock().map(|g| g.len()).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct DiagEvent {
    pub subsystem: Subsystem,
    pub api: &'static str,
    pub resolved_gdk: Option<String>,
    pub timestamp_ns: u64,
    pub thread_id: u32,
    pub call_count: u64,
    pub duration_ns: u64,
    pub result_code: i64,
    pub status: OpStatus,
    pub detail: Option<String>,
}

enum WriterMsg {
    Event(DiagEvent),
    Line {
        to_console: bool,
        to_file: bool,
        text: String,
    },
    Flush(SyncSender<()>),
    Shutdown(SyncSender<()>),
}

struct SessionRuntime {
    tx: Sender<WriterMsg>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
    log_path: PathBuf,
    report_path: PathBuf,
    title_name: String,
}

#[derive(Debug, Clone)]
pub struct CausalEntry {
    pub timestamp_ns: u64,
    pub thread_id: u32,
    pub subsystem: Subsystem,
    pub api: &'static str,
    pub status: OpStatus,
    pub status_seq: u64,
    pub total_seq: u64,
    pub result_code: i64,
    pub post_device_removal: bool,
    pub detail: Option<String>,
}

const CAUSAL_TIMELINE_CAP: usize = 32;
const FRAME_HIST_BUCKETS: usize = 4096;

#[derive(Default)]
struct UniqueShaderIssues {
    /// `(category, reason) -> (total_occurrences, unique_shader_hashes)`
    entries: BTreeMap<(String, String), (u64, HashSet<u64>)>,
}

struct FrameHistogram {
    buckets: Vec<AtomicU64>,
    count: AtomicU64,
    sum_ns: AtomicU64,
    max_ns: AtomicU64,
    overflow_sum_ns: AtomicU64,
    overflow_count: AtomicU64,
}

impl FrameHistogram {
    fn new() -> Self {
        let mut buckets = Vec::with_capacity(FRAME_HIST_BUCKETS);
        for _ in 0..FRAME_HIST_BUCKETS {
            buckets.push(AtomicU64::new(0));
        }
        Self {
            buckets,
            count: AtomicU64::new(0),
            sum_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            overflow_sum_ns: AtomicU64::new(0),
            overflow_count: AtomicU64::new(0),
        }
    }
}

thread_local! {
    static IS_RENDER_THREAD: Cell<bool> = const { Cell::new(false) };
}

static BOOT_INSTANT: OnceLock<Instant> = OnceLock::new();
static ACTIVE_MODE: AtomicU8 = AtomicU8::new(0);
static ACTIVE_MODE_INIT: OnceLock<()> = OnceLock::new();
static CONSOLE_ENABLED: AtomicBool = AtomicBool::new(false);
static CONSOLE_TRACE: AtomicBool = AtomicBool::new(false);
static HAS_WRITER: AtomicBool = AtomicBool::new(false);
static REPORT_FINALIZED: AtomicBool = AtomicBool::new(false);
static TOTAL_PROBLEM_EVENTS: AtomicU64 = AtomicU64::new(0);
static TOTAL_DROPPED_EVENTS: AtomicU64 = AtomicU64::new(0);
static DEVICE_REMOVED_AT_NS: AtomicU64 = AtomicU64::new(0);
static DEVICE_REMOVED_HR: AtomicI64 = AtomicI64::new(0);
static POST_REMOVAL_PROBLEMS: AtomicU64 = AtomicU64::new(0);
static CAUSAL_FULL: AtomicBool = AtomicBool::new(false);
static RENDER_CRIT_NS: AtomicU64 = AtomicU64::new(0);
static WORKER_CUMUL_NS: AtomicU64 = AtomicU64::new(0);

static HAS_LIVE_PSO_COUNTS: AtomicBool = AtomicBool::new(false);
static LIVE_PSO_NATIVE: AtomicU64 = AtomicU64::new(0);
static LIVE_PSO_TRANSLATED: AtomicU64 = AtomicU64::new(0);
static LIVE_PSO_FALLBACK: AtomicU64 = AtomicU64::new(0);
static LIVE_PSO_APPROX: AtomicU64 = AtomicU64::new(0);
static LIVE_PSO_FAILED: AtomicU64 = AtomicU64::new(0);

static CAUSAL_TIMELINE: OnceLock<Mutex<Vec<CausalEntry>>> = OnceLock::new();
static UNIQUE_SHADER_ISSUES: OnceLock<Mutex<UniqueShaderIssues>> = OnceLock::new();
static FRAME_HIST: OnceLock<FrameHistogram> = OnceLock::new();
static INTERNER: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
static OPS_REGISTRY: OnceLock<RwLock<HashMap<(u8, &'static str), Arc<OpMetrics>>>> = OnceLock::new();
static SESSION: Mutex<Option<SessionRuntime>> = Mutex::new(None);
static LAST_FRAME_SNAPSHOT: OnceLock<RwLock<FrameSnapshot>> = OnceLock::new();

pub fn mark_render_thread() {
    IS_RENDER_THREAD.with(|c| c.set(true));
}

pub fn total_dropped_events() -> u64 {
    TOTAL_DROPPED_EVENTS.load(Ordering::Relaxed)
}

pub fn is_device_removed() -> bool {
    DEVICE_REMOVED_AT_NS.load(Ordering::Acquire) != 0
}

pub fn post_removal_problem_count() -> u64 {
    POST_REMOVAL_PROBLEMS.load(Ordering::Relaxed)
}

pub fn note_device_removed(hr: i32, source: &str) -> bool {
    let ts = elapsed_ns().max(1);
    if DEVICE_REMOVED_AT_NS
        .compare_exchange(0, ts, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        DEVICE_REMOVED_HR.store(i64::from(hr), Ordering::Release);
        let msg = format!(
            "first_device_removal hr={:#010x} source={source} at=+{:.3}s",
            hr as u32,
            ts as f64 / 1e9
        );
        emit_console_line("DEVICE_REMOVED", &msg, true);
        true
    } else {
        false
    }
}

pub fn update_live_pso_counts(nat: u64, tr: u64, fb: u64, approx: u64, failed: u64) {
    LIVE_PSO_NATIVE.store(nat, Ordering::Relaxed);
    LIVE_PSO_TRANSLATED.store(tr, Ordering::Relaxed);
    LIVE_PSO_FALLBACK.store(fb, Ordering::Relaxed);
    LIVE_PSO_APPROX.store(approx, Ordering::Relaxed);
    LIVE_PSO_FAILED.store(failed, Ordering::Relaxed);
    HAS_LIVE_PSO_COUNTS.store(true, Ordering::Release);
}

pub fn record_unique_shader_issue(category: &str, shader_hash: u64, reason: &str) {
    let map_lock = UNIQUE_SHADER_ISSUES.get_or_init(|| Mutex::new(UniqueShaderIssues::default()));
    let short_reason = if reason.len() > 160 {
        format!("{}...", &reason[..157])
    } else {
        reason.to_string()
    };
    if let Ok(mut guard) = map_lock.lock() {
        let entry = guard
            .entries
            .entry((category.to_string(), short_reason))
            .or_insert_with(|| (0, HashSet::new()));
        entry.0 = entry.0.saturating_add(1);
        if entry.1.len() < 16_384 {
            entry.1.insert(shader_hash);
        }
    }
}

pub fn record_frame_time_ns(frame_ns: u64) {
    if frame_ns == 0 {
        return;
    }
    let hist = FRAME_HIST.get_or_init(FrameHistogram::new);
    let bucket = ((frame_ns / 100_000) as usize).min(FRAME_HIST_BUCKETS - 1);
    hist.buckets[bucket].fetch_add(1, Ordering::Relaxed);
    hist.count.fetch_add(1, Ordering::Relaxed);
    hist.sum_ns.fetch_add(frame_ns, Ordering::Relaxed);
    let _ = hist.max_ns.fetch_max(frame_ns, Ordering::Relaxed);
    if bucket == FRAME_HIST_BUCKETS - 1 {
        hist.overflow_sum_ns.fetch_add(frame_ns, Ordering::Relaxed);
        hist.overflow_count.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn frame_percentiles() -> FramePercentiles {
    let hist = FRAME_HIST.get_or_init(FrameHistogram::new);
    let count = hist.count.load(Ordering::Relaxed);
    let render_crit_ms = RENDER_CRIT_NS.load(Ordering::Relaxed) as f64 / 1e6;
    let worker_cumul_ms = WORKER_CUMUL_NS.load(Ordering::Relaxed) as f64 / 1e6;
    if count == 0 {
        return FramePercentiles {
            render_crit_ms,
            worker_cumul_ms,
            ..Default::default()
        };
    }

    let sum_ns = hist.sum_ns.load(Ordering::Relaxed);
    let avg_ms = (sum_ns as f64 / count as f64) / 1e6;
    let avg_fps = if avg_ms > 0.0 { 1000.0 / avg_ms } else { 0.0 };
    let max_ms = hist.max_ns.load(Ordering::Relaxed) as f64 / 1e6;

    let mut counts = [0u64; FRAME_HIST_BUCKETS];
    for (i, slot) in hist.buckets.iter().enumerate() {
        counts[i] = slot.load(Ordering::Relaxed);
    }
    let bucket_center_ms = |idx: usize| -> f64 {
        if idx == FRAME_HIST_BUCKETS - 1 {
            let oc = hist.overflow_count.load(Ordering::Relaxed);
            if oc > 0 {
                (hist.overflow_sum_ns.load(Ordering::Relaxed) as f64 / oc as f64) / 1e6
            } else {
                (idx as f64 + 0.5) * 0.1
            }
        } else {
            (idx as f64 + 0.5) * 0.1
        }
    };

    let target_p50 = (count.saturating_mul(50)).div_ceil(100).max(1);
    let target_p95 = (count.saturating_mul(95)).div_ceil(100).max(1);
    let target_p99 = (count.saturating_mul(99)).div_ceil(100).max(1);
    let mut p50_ms = 0.0;
    let mut p95_ms = 0.0;
    let mut p99_ms = 0.0;
    let mut acc = 0u64;
    for (i, &c) in counts.iter().enumerate() {
        if c == 0 {
            continue;
        }
        acc += c;
        let ms = bucket_center_ms(i);
        if p50_ms == 0.0 && acc >= target_p50 {
            p50_ms = ms;
        }
        if p95_ms == 0.0 && acc >= target_p95 {
            p95_ms = ms;
        }
        if p99_ms == 0.0 && acc >= target_p99 {
            p99_ms = ms;
            break;
        }
    }

    let slow_k = (count / 100).max(1);
    let mut rem = slow_k;
    let mut slow_sum_ms = 0.0;
    for i in (0..FRAME_HIST_BUCKETS).rev() {
        let c = counts[i];
        if c == 0 {
            continue;
        }
        let take = rem.min(c);
        slow_sum_ms += (take as f64) * bucket_center_ms(i);
        rem -= take;
        if rem == 0 {
            break;
        }
    }
    let low_1pct_ms = slow_sum_ms / (slow_k as f64);
    let low_1pct_fps = if low_1pct_ms > 0.0 {
        1000.0 / low_1pct_ms
    } else {
        0.0
    };

    FramePercentiles {
        frames: count,
        avg_fps,
        low_1pct_fps,
        avg_ms,
        p50_ms,
        p95_ms,
        p99_ms,
        max_ms,
        render_crit_ms,
        worker_cumul_ms,
    }
}

fn boot_instant() -> Instant {
    *BOOT_INSTANT.get_or_init(Instant::now)
}

pub fn elapsed_ns() -> u64 {
    boot_instant().elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

pub fn elapsed_secs() -> f64 {
    boot_instant().elapsed().as_secs_f64()
}

pub fn current_tid() -> u32 {
    #[cfg(windows)]
    {
        // SAFETY: parameterless Win32 query for the calling thread ID.
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }
        unsafe { GetCurrentThreadId() }
    }
    #[cfg(not(windows))]
    {
        static NEXT_TID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        thread_local! {
            static TID: u32 = NEXT_TID.fetch_add(1, Ordering::Relaxed);
        }
        TID.with(|&id| id)
    }
}

pub fn intern_api_name(name: impl AsRef<str>) -> &'static str {
    let s = name.as_ref();
    let map = INTERNER.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&interned) = g.get(s) {
        return interned;
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    g.insert(s.to_string(), leaked);
    leaked
}

pub fn active_mode() -> LogMode {
    ACTIVE_MODE_INIT.get_or_init(|| {
        let env_mode = std::env::var("LATTICE_LOG_MODE")
            .ok()
            .and_then(|v| LogMode::parse(&v))
            .unwrap_or_else(|| {
                if std::env::var_os("LATTICE_TRACE_BOOT").is_some() {
                    LogMode::Debug
                } else {
                    LogMode::Summary
                }
            });
        ACTIVE_MODE.store(env_mode as u8, Ordering::Relaxed);
        if std::env::var_os("LATTICE_CONSOLE_LIVE").is_some_and(|v| v == "1")
            || std::env::var_os("LATTICE_TRACE_BOOT").is_some()
        {
            CONSOLE_ENABLED.store(true, Ordering::Relaxed);
        }
        if std::env::var_os("LATTICE_CONSOLE_TRACE").is_some_and(|v| v == "1") {
            CONSOLE_TRACE.store(true, Ordering::Relaxed);
        }
    });
    LogMode::from_u8(ACTIVE_MODE.load(Ordering::Relaxed))
}

pub fn set_mode(mode: LogMode) {
    let _ = ACTIVE_MODE_INIT.set(());
    ACTIVE_MODE.store(mode as u8, Ordering::Relaxed);
}

pub fn console_live_enabled() -> bool {
    let _ = active_mode();
    if std::env::var_os("LATTICE_QUIET").is_some_and(|v| v == "1") {
        return false;
    }
    CONSOLE_ENABLED.load(Ordering::Relaxed)
        || std::env::var_os("LATTICE_CONSOLE_LIVE").is_some_and(|v| v == "1")
        || std::env::var_os("LATTICE_TRACE_BOOT").is_some()
}

pub fn total_problem_events() -> u64 {
    TOTAL_PROBLEM_EVENTS.load(Ordering::Relaxed)
}

pub fn update_frame_snapshot(snap: FrameSnapshot) {
    let lock = LAST_FRAME_SNAPSHOT.get_or_init(|| RwLock::new(FrameSnapshot::default()));
    if let Ok(mut g) = lock.write() {
        *g = snap;
    }
}

pub fn current_frame_snapshot() -> FrameSnapshot {
    let lock = LAST_FRAME_SNAPSHOT.get_or_init(|| RwLock::new(FrameSnapshot::default()));
    lock.read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn ops_map() -> &'static RwLock<HashMap<(u8, &'static str), Arc<OpMetrics>>> {
    OPS_REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_or_create_metrics(
    subsystem: Subsystem,
    api: &'static str,
    resolved_gdk: Option<&str>,
) -> Arc<OpMetrics> {
    let key = (subsystem as u8, api);
    {
        let r = ops_map().read().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = r.get(&key) {
            return Arc::clone(m);
        }
    }
    let mut w = ops_map().write().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = w.get(&key) {
        return Arc::clone(m);
    }
    let m = Arc::new(OpMetrics::new(
        subsystem,
        api,
        resolved_gdk.map(str::to_string),
    ));
    w.insert(key, Arc::clone(&m));
    m
}

pub fn local_timestamp_tag() -> String {
    #[cfg(windows)]
    {
        // SAFETY: `st` is initialized cleanly by Win32 `GetLocalTime`.
        #[repr(C)]
        #[allow(non_snake_case)]
        struct SystemTime {
            wYear: u16,
            wMonth: u16,
            wDayOfWeek: u16,
            wDay: u16,
            wHour: u16,
            wMinute: u16,
            wSecond: u16,
            wMilliseconds: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTime);
        }
        let mut st = SystemTime {
            wYear: 0,
            wMonth: 0,
            wDayOfWeek: 0,
            wDay: 0,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}{:02}{:02}_{:02}{:02}{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        format!("{secs}")
    }
}

fn should_write_event_to_file(
    mode: LogMode,
    subsystem: Subsystem,
    status: OpStatus,
    total_seq: u64,
    status_seq: u64,
) -> bool {
    match mode {
        LogMode::Trace => true,
        LogMode::Debug => {
            if status.is_problem() {
                true
            } else {
                match subsystem {
                    Subsystem::Shader | Subsystem::Pipeline | Subsystem::CpuThread | Subsystem::GdkApi => {
                        true
                    }
                    Subsystem::Resource | Subsystem::DStorageVfs | Subsystem::Audio | Subsystem::Input | Subsystem::XGameRuntime => {
                        total_seq <= 256 || total_seq % 32 == 0
                    }
                    Subsystem::XMem | Subsystem::Win32Api | Subsystem::D3D12X | Subsystem::Frame => {
                        total_seq <= 64 || total_seq % 64 == 0
                    }
                }
            }
        }
        LogMode::Summary => {
            status.is_problem()
                && (status_seq <= 16 || status_seq.is_power_of_two() || status_seq % 256 == 0)
        }
    }
}

fn should_print_event_to_console(status: OpStatus, status_seq: u64, mode: LogMode) -> bool {
    if std::env::var_os("LATTICE_QUIET").is_some_and(|v| v == "1") {
        return false;
    }
    if matches!(status, OpStatus::Failed | OpStatus::Dropped) {
        return status_seq <= 16 || status_seq.is_power_of_two() || status_seq % 256 == 0;
    }
    if status.is_problem() {
        return status_seq <= 8 || status_seq % 2048 == 0;
    }
    mode == LogMode::Trace && CONSOLE_TRACE.load(Ordering::Relaxed)
}

fn format_result_hex(code: i64) -> String {
    if code < 0 && code >= i64::from(i32::MIN) {
        format!("{:#010x}", code as u32)
    } else {
        format!("{code:#x}")
    }
}

fn format_event_line(ev: &DiagEvent) -> String {
    let ts_ms = ev.timestamp_ns as f64 / 1_000_000_000.0;
    let dur_us = ev.duration_ns as f64 / 1_000.0;
    let hr_val = ev.result_code as u64;
    let hr_sym = if ev.result_code < 0 || (hr_val & 0x8000_0000) != 0 {
        GdkHeaderIndex::global()
            .resolve_hresult(ev.result_code as i32)
            .map(|s| format!(" ({s})"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let gdk_part = ev
        .resolved_gdk
        .as_deref()
        .map(|g| format!(" gdk={g}"))
        .unwrap_or_default();
    let detail_part = ev
        .detail
        .as_deref()
        .map(|d| format!(" | {d}"))
        .unwrap_or_default();
    let res_hex = format_result_hex(ev.result_code);
    format!(
        "[+{ts_ms:>7.3}s] [tid={:<6}] [{:<12}] [{:<13}] {}#{}{} res={res_hex}{hr_sym} dur={dur_us:.1}us{detail_part}",
        ev.thread_id,
        ev.subsystem.as_str(),
        ev.status.as_str(),
        ev.api,
        ev.call_count,
        gdk_part,
    )
}

fn writer_send(msg: WriterMsg) {
    if let Ok(g) = SESSION.lock() {
        if let Some(ref rt) = *g {
            let _ = rt.tx.send(msg);
        }
    }
}

pub fn init_session(cfg: DiagSessionConfig) -> std::io::Result<DiagSessionInfo> {
    let _ = boot_instant();
    set_mode(cfg.mode);
    CONSOLE_ENABLED.store(cfg.console_enabled, Ordering::Relaxed);
    REPORT_FINALIZED.store(false, Ordering::Release);
    fs::create_dir_all(&cfg.log_dir)?;
    let ts_tag = local_timestamp_tag();
    let pid = std::process::id();
    let mut log_path = cfg.log_dir.join(format!("lattice_{ts_tag}.log"));
    let mut report_path = cfg.log_dir.join(format!("lattice_{ts_tag}_report.txt"));
    if log_path.exists() {
        log_path = cfg.log_dir.join(format!("lattice_{ts_tag}_p{pid}.log"));
        report_path = cfg.log_dir.join(format!("lattice_{ts_tag}_p{pid}_report.txt"));
    }

    let file = File::create(&log_path)?;
    let (tx, rx) = mpsc::channel::<WriterMsg>();
    let gdk = GdkHeaderIndex::global();
    let banner = format!(
        "=== Lattice Runtime Diagnostics Session ===\n\
         title: {}\n\
         mode: {}\n\
         pid: {}\n\
         gdk_root: {}\n\
         gdk_tables: {} ({} COM methods, {} HRESULT codes)\n\
         log_file: {}\n\
         report_file: {}\n\
         ===========================================\n",
        cfg.title_name,
        cfg.mode.as_str(),
        pid,
        gdk.gdk_root()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<not installed>".to_string()),
        gdk.table_count(),
        gdk.method_count(),
        gdk.hresult_count(),
        log_path.display(),
        report_path.display(),
    );

    let handle = std::thread::Builder::new()
        .name(String::from("lattice-diag-writer"))
        .spawn(move || {
            let mut writer = BufWriter::with_capacity(256 * 1024, file);
            let _ = writer.write_all(banner.as_bytes());
            let _ = writer.flush();
            let mut last_flush = Instant::now();

            loop {
                match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(WriterMsg::Event(ev)) => {
                        let line = format_event_line(&ev);
                        let _ = writeln!(writer, "{line}");
                        if ev.status.is_problem() {
                            let _ = writer.flush();
                        }
                    }
                    Ok(WriterMsg::Line {
                        to_console,
                        to_file,
                        text,
                    }) => {
                        if to_file {
                            let _ = writeln!(writer, "{text}");
                        }
                        if to_console {
                            let mut err = std::io::stderr().lock();
                            let _ = writeln!(err, "{text}");
                            let _ = err.flush();
                        }
                    }
                    Ok(WriterMsg::Flush(ack)) => {
                        let _ = writer.flush();
                        let _ = ack.send(());
                    }
                    Ok(WriterMsg::Shutdown(ack)) => {
                        let _ = writer.flush();
                        let _ = ack.send(());
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if last_flush.elapsed() >= Duration::from_millis(250) {
                            let _ = writer.flush();
                            last_flush = Instant::now();
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        let _ = writer.flush();
                        break;
                    }
                }
                if last_flush.elapsed() >= Duration::from_millis(500) {
                    let _ = writer.flush();
                    last_flush = Instant::now();
                }
            }
        })?;

    HAS_WRITER.store(true, Ordering::Release);
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(SessionRuntime {
        tx,
        handle: Mutex::new(Some(handle)),
        log_path: log_path.clone(),
        report_path: report_path.clone(),
        title_name: cfg.title_name,
    });

    Ok(DiagSessionInfo {
        mode: cfg.mode,
        log_path,
        report_path,
        console_enabled: cfg.console_enabled,
    })
}

pub fn record(
    subsystem: Subsystem,
    api: &'static str,
    duration_ns: u64,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> u64 {
    record_inner(subsystem, api, None, None, duration_ns, result_code, status, detail)
}

pub fn record_since(
    subsystem: Subsystem,
    api: &'static str,
    start: Instant,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> u64 {
    let dur = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
    record_inner(subsystem, api, None, None, dur, result_code, status, detail)
}

pub fn record_keyed(
    subsystem: Subsystem,
    api: &'static str,
    key_hash: u64,
    duration_ns: u64,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> u64 {
    record_inner(
        subsystem,
        api,
        None,
        Some(key_hash),
        duration_ns,
        result_code,
        status,
        detail,
    )
}

pub fn record_keyed_since(
    subsystem: Subsystem,
    api: &'static str,
    key_hash: u64,
    start: Instant,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> u64 {
    let dur = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
    record_inner(
        subsystem,
        api,
        None,
        Some(key_hash),
        dur,
        result_code,
        status,
        detail,
    )
}

pub fn record_with_gdk_slot(
    subsystem: Subsystem,
    iface: &str,
    slot: usize,
    duration_ns: u64,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> (u64, String) {
    let resolved = GdkHeaderIndex::global().resolve_vtable_slot(iface, slot);
    let (api_str, gdk_desc) = match resolved {
        Some(r) => (
            intern_api_name(format!("{iface}::{}", r.method)),
            Some(format!(
                "{}::{} (slot {}, +{:#x} in {})",
                r.interface, r.method, r.slot, r.byte_offset, r.header
            )),
        ),
        None => (
            intern_api_name(format!("{iface}::slot_{slot}")),
            Some(format!(
                "{iface}::slot_{slot} (+{:#x}, unresolved in GDK headers)",
                slot.saturating_mul(std::mem::size_of::<usize>())
            )),
        ),
    };
    let gdk_out = gdk_desc.clone().unwrap_or_default();
    let seq = record_inner(
        subsystem,
        api_str,
        gdk_desc,
        Some(slot as u64),
        duration_ns,
        result_code,
        status,
        detail,
    );
    (seq, gdk_out)
}

fn record_inner(
    subsystem: Subsystem,
    api: &'static str,
    resolved_gdk: Option<String>,
    unique_key: Option<u64>,
    duration_ns: u64,
    result_code: i64,
    status: OpStatus,
    detail: Option<String>,
) -> u64 {
    let _ = boot_instant();
    if duration_ns > 0 {
        if IS_RENDER_THREAD.with(|c| c.get()) {
            RENDER_CRIT_NS.fetch_add(duration_ns, Ordering::Relaxed);
        } else {
            WORKER_CUMUL_NS.fetch_add(duration_ns, Ordering::Relaxed);
        }
    }
    let mode = active_mode();
    let already_removed = is_device_removed();
    let is_dev_rem_hr = matches!(
        result_code as u32,
        0x887A_0005 | 0x887A_0006 | 0x887A_0007
    );
    if is_dev_rem_hr && !already_removed {
        note_device_removed(result_code as i32, api);
    }

    let post_removal = already_removed && status.is_problem();
    if status.is_problem() {
        TOTAL_PROBLEM_EVENTS.fetch_add(1, Ordering::Relaxed);
        if status == OpStatus::Dropped {
            TOTAL_DROPPED_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        if post_removal {
            POST_REMOVAL_PROBLEMS.fetch_add(1, Ordering::Relaxed);
        }
    }

    let eff_detail = if post_removal {
        match detail {
            Some(d) => Some(format!("{d} post_device_removal=true")),
            None => Some(String::from("post_device_removal=true")),
        }
    } else {
        detail
    };

    let m = get_or_create_metrics(subsystem, api, resolved_gdk.as_deref());
    let (total_seq, status_seq) = m.record(
        duration_ns,
        result_code,
        status,
        unique_key,
        resolved_gdk.as_deref(),
        eff_detail.as_deref(),
    );
    let ts_ns = elapsed_ns();
    let tid = current_tid();

    if status.is_problem() && !CAUSAL_FULL.load(Ordering::Acquire) {
        let lock = CAUSAL_TIMELINE.get_or_init(|| Mutex::new(Vec::with_capacity(CAUSAL_TIMELINE_CAP)));
        if let Ok(mut ring) = lock.lock() {
            if ring.len() < CAUSAL_TIMELINE_CAP {
                ring.push(CausalEntry {
                    timestamp_ns: ts_ns,
                    thread_id: tid,
                    subsystem,
                    api,
                    status,
                    status_seq,
                    total_seq,
                    result_code,
                    post_device_removal: post_removal,
                    detail: eff_detail.clone(),
                });
                if ring.len() >= CAUSAL_TIMELINE_CAP {
                    CAUSAL_FULL.store(true, Ordering::Release);
                }
            } else {
                CAUSAL_FULL.store(true, Ordering::Release);
            }
        }
    }

    let write_file = HAS_WRITER.load(Ordering::Acquire)
        && should_write_event_to_file(mode, subsystem, status, total_seq, status_seq);
    let print_console = should_print_event_to_console(status, status_seq, mode);

    if write_file || print_console {
        let log_detail = if status.is_problem() && status_seq != total_seq {
            match eff_detail {
                Some(d) => Some(format!("occ=#{status_seq} {d}")),
                None => Some(format!("occ=#{status_seq}")),
            }
        } else {
            eff_detail
        };
        let ev = DiagEvent {
            subsystem,
            api,
            resolved_gdk,
            timestamp_ns: ts_ns,
            thread_id: tid,
            call_count: total_seq,
            duration_ns,
            result_code,
            status,
            detail: log_detail,
        };
        if print_console {
            let line = format_event_line(&ev);
            if HAS_WRITER.load(Ordering::Acquire) {
                writer_send(WriterMsg::Line {
                    to_console: true,
                    to_file: false,
                    text: line,
                });
            } else {
                eprintln!("{line}");
            }
        }
        if write_file {
            writer_send(WriterMsg::Event(ev));
        }
    }

    total_seq
}

pub fn emit_console_line(tag: &str, msg: &str, force_console: bool) {
    let ts = elapsed_secs();
    let text = format!("[+{ts:>6.2}s] [{tag}] {msg}");
    let to_console = force_console || console_live_enabled();
    let to_file = HAS_WRITER.load(Ordering::Acquire);
    if to_file {
        writer_send(WriterMsg::Line {
            to_console,
            to_file: true,
            text,
        });
    } else if to_console {
        eprintln!("{text}");
    }
}

pub fn emit_frame_health_line(line: String) {
    let to_console = console_live_enabled();
    let to_file = HAS_WRITER.load(Ordering::Acquire);
    if to_file {
        writer_send(WriterMsg::Line {
            to_console,
            to_file: true,
            text: line,
        });
    } else if to_console {
        eprintln!("{line}");
    }
}

pub fn flush_async() {
    if !HAS_WRITER.load(Ordering::Acquire) {
        return;
    }
    let (ack_tx, ack_rx) = mpsc::sync_channel(1);
    writer_send(WriterMsg::Flush(ack_tx));
    let _ = ack_rx.recv_timeout(Duration::from_secs(2));
}

pub fn build_final_report(exit_reason: &str) -> String {
    let elapsed = elapsed_secs();
    let mode = active_mode();
    let mut snap = current_frame_snapshot();
    if HAS_LIVE_PSO_COUNTS.load(Ordering::Acquire) {
        snap.pso_native = LIVE_PSO_NATIVE.load(Ordering::Relaxed);
        snap.pso_translated = LIVE_PSO_TRANSLATED.load(Ordering::Relaxed);
        snap.pso_fallback = LIVE_PSO_FALLBACK.load(Ordering::Relaxed);
        snap.pso_approximated = LIVE_PSO_APPROX.load(Ordering::Relaxed);
        snap.pso_failed = LIVE_PSO_FAILED.load(Ordering::Relaxed);
    }
    snap.dropped_work = total_dropped_events();
    let gdk = GdkHeaderIndex::global();
    let pct = frame_percentiles();

    let metrics_snapshot: Vec<Arc<OpMetrics>> = {
        let r = ops_map().read().unwrap_or_else(|e| e.into_inner());
        r.values().cloned().collect()
    };

    #[derive(Default)]
    struct SubsysAgg {
        ops: usize,
        calls: u64,
        success: u64,
        warning: u64,
        failed: u64,
        unsupported: u64,
        fallback: u64,
        unimplemented: u64,
        dropped: u64,
        approximated: u64,
        total_ns: u64,
        max_ns: u64,
    }
    let mut by_subsys: BTreeMap<Subsystem, SubsysAgg> = BTreeMap::new();
    for s in Subsystem::ALL {
        by_subsys.insert(s, SubsysAgg::default());
    }

    let mut total_calls_all = 0u64;
    let mut total_problem_ops_unique = 0usize;
    for m in &metrics_snapshot {
        let agg = by_subsys.entry(m.subsystem).or_default();
        agg.ops += 1;
        let c = m.calls.load(Ordering::Relaxed);
        agg.calls += c;
        total_calls_all += c;
        agg.success += m.success.load(Ordering::Relaxed);
        agg.warning += m.warning.load(Ordering::Relaxed);
        agg.failed += m.failed.load(Ordering::Relaxed);
        agg.unsupported += m.unsupported.load(Ordering::Relaxed);
        agg.fallback += m.fallback.load(Ordering::Relaxed);
        agg.unimplemented += m.unimplemented.load(Ordering::Relaxed);
        agg.dropped += m.dropped.load(Ordering::Relaxed);
        agg.approximated += m.approximated.load(Ordering::Relaxed);
        if m.non_success_count() > 0 {
            total_problem_ops_unique += 1;
        }
        agg.total_ns += m.total_ns.load(Ordering::Relaxed);
        agg.max_ns = agg.max_ns.max(m.max_ns.load(Ordering::Relaxed));
    }

    let mut out = String::with_capacity(24 * 1024);
    out.push_str("================================================================================\n");
    out.push_str("LATTICE FINAL RUNTIME DIAGNOSTICS REPORT\n");
    out.push_str("================================================================================\n");
    if let Ok(g) = SESSION.lock() {
        if let Some(ref rt) = *g {
            out.push_str(&format!("Title          : {}\n", rt.title_name));
            out.push_str(&format!("Log File       : {}\n", rt.log_path.display()));
            out.push_str(&format!("Report File    : {}\n", rt.report_path.display()));
        }
    }
    out.push_str(&format!("Log Mode       : {}\n", mode.as_str()));
    out.push_str(&format!("Elapsed Time   : {elapsed:.2}s\n"));
    out.push_str(&format!("Exit Reason    : {exit_reason}\n"));
    out.push_str(&format!(
        "GDK Headers    : {} ({} tables, {} COM methods, {} HRESULTs)\n",
        gdk.gdk_root()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<not found>".to_string()),
        gdk.table_count(),
        gdk.method_count(),
        gdk.hresult_count()
    ));
    let rem_ns = DEVICE_REMOVED_AT_NS.load(Ordering::Relaxed);
    let total_prob = total_problem_events();
    let post_rem = post_removal_problem_count();
    let root_prob = total_prob.saturating_sub(post_rem);
    if rem_ns > 0 {
        let rem_hr = DEVICE_REMOVED_HR.load(Ordering::Relaxed) as u32;
        out.push_str(&format!(
            "Device Removal : DETECTED at +{:.3}s (hr={rem_hr:#010x}) | problems before/at={root_prob} after={post_rem}\n",
            rem_ns as f64 / 1e9
        ));
    } else {
        out.push_str(&format!(
            "Device Removal : NONE | total_problems={total_prob}\n"
        ));
    }
    out.push_str(&format!(
        "Op Summary     : unique_ops={} unique_problem_ops={} total_calls={} dropped_work={}\n",
        metrics_snapshot.len(),
        total_problem_ops_unique,
        total_calls_all,
        snap.dropped_work
    ));
    out.push_str(&format!(
        "Frame Percentiles: samples={} avg={:.1} FPS 1%_low={:.1} FPS (p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms)\n",
        pct.frames, pct.avg_fps, pct.low_1pct_fps, pct.p50_ms, pct.p95_ms, pct.p99_ms, pct.max_ms
    ));
    out.push_str(&format!(
        "Thread Timing  : render_crit={:.2}ms worker_cumul={:.2}ms\n",
        pct.render_crit_ms, pct.worker_cumul_ms
    ));
    out.push_str(&format!(
        "Frame Telemetry: presents={} fps={:.1} frame={:.2}ms cpu={:.2}ms gpu={:.2}ms up={:.2}ms raw={:.2}ms exec={:.2}ms pso={:.2}ms pres={:.2}ms wait={:.2}ms\n",
        snap.presents,
        snap.fps,
        snap.frame_ms,
        snap.cpu_ms,
        snap.gpu_ms,
        snap.upload_ms,
        snap.raw_create_ms,
        snap.exec_ms,
        snap.pso_compile_ms,
        snap.present_ms,
        snap.wait_ms,
    ));
    out.push_str(&format!(
        "GPU / Memory   : draws={} disp={} mesh={} cmdlists={} pso=(nat:{},tr:{},fb:{},approx:{},fail:{},drop:{}) stages=(nat:{},sc:{},unsup:{}) tex={} (bg_q={}) VRAM={:.2}/{:.2}G RAM={:.2}G\n\n",
        snap.draws,
        snap.dispatches,
        snap.mesh_dispatches,
        snap.cmdlists,
        snap.pso_native,
        snap.pso_translated,
        snap.pso_fallback,
        snap.pso_approximated,
        snap.pso_failed,
        snap.dropped_work,
        snap.stage_native,
        snap.stage_scarlett,
        snap.stage_unsupported,
        snap.live_textures,
        snap.bg_queue_len,
        snap.vram_used_gib,
        snap.vram_budget_gib,
        snap.ram_ws_gib,
    ));

    let causal_snapshot: Vec<CausalEntry> = CAUSAL_TIMELINE
        .get()
        .and_then(|l| l.lock().ok())
        .map(|v| v.clone())
        .unwrap_or_default();
    out.push_str(&format!(
        "--- CAUSAL TIMELINE / EARLIEST FAILURES ({}) ---------------------------------\n",
        causal_snapshot.len()
    ));
    for c in &causal_snapshot {
        let post = if c.post_device_removal { " [POST-REM]" } else { "" };
        let det = c.detail.as_deref().unwrap_or("");
        out.push_str(&format!(
            "  [+{:>7.3}s] [tid={:<6}] [{:<12}] [{:<13}] {}#{}(total={}) res={}{post} | {det}\n",
            c.timestamp_ns as f64 / 1e9,
            c.thread_id,
            c.subsystem.as_str(),
            c.status.as_str(),
            c.api,
            c.status_seq,
            c.total_seq,
            format_result_hex(c.result_code),
        ));
    }
    out.push('\n');

    out.push_str("--- SUBSYSTEM HEALTH -----------------------------------------------------------\n");
    out.push_str(&format!(
        "{:<14} {:>4} {:>10} {:>7} {:>6} {:>7} {:>6} {:>7} {:>7} {:>7} {:>10} {:>9}\n",
        "SUBSYSTEM", "OPS", "CALLS", "WARN", "FAIL", "UNSUP", "FBACK", "UNIMPL", "DROP", "APPROX", "TOTAL_MS", "MAX_MS"
    ));
    for s in Subsystem::ALL {
        if let Some(a) = by_subsys.get(&s) {
            if a.calls == 0 {
                continue;
            }
            out.push_str(&format!(
                "{:<14} {:>4} {:>10} {:>7} {:>6} {:>7} {:>6} {:>7} {:>7} {:>7} {:>10.2} {:>9.2}\n",
                s.as_str(),
                a.ops,
                a.calls,
                a.warning,
                a.failed,
                a.unsupported,
                a.fallback,
                a.unimplemented,
                a.dropped,
                a.approximated,
                a.total_ns as f64 / 1e6,
                a.max_ns as f64 / 1e6,
            ));
        }
    }
    out.push('\n');

    let mut unsupported_items: Vec<&Arc<OpMetrics>> = metrics_snapshot
        .iter()
        .filter(|m| {
            m.unsupported.load(Ordering::Relaxed) > 0
                || m.unimplemented.load(Ordering::Relaxed) > 0
        })
        .collect();
    unsupported_items.sort_by_key(|m| std::cmp::Reverse(m.calls.load(Ordering::Relaxed)));
    out.push_str(&format!(
        "--- UNSUPPORTED & UNIMPLEMENTED FEATURES ({}) ---------------------------------\n",
        unsupported_items.len()
    ));
    for m in unsupported_items {
        let gdk_info = m
            .resolved_gdk
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        let detail = m
            .last_detail
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        let ukeys = m.unique_key_count();
        let rep = m.repeated_problems.load(Ordering::Relaxed);
        out.push_str(&format!(
            "  [{:<12}] {:<44} unsup={} unimpl={} unique_keys={} repeats={} gdk=[{}] {}\n",
            m.subsystem.as_str(),
            m.api,
            m.unsupported.load(Ordering::Relaxed),
            m.unimplemented.load(Ordering::Relaxed),
            ukeys,
            rep,
            gdk_info,
            detail
        ));
    }
    out.push('\n');

    let mut dropped_items: Vec<&Arc<OpMetrics>> = metrics_snapshot
        .iter()
        .filter(|m| m.dropped.load(Ordering::Relaxed) > 0)
        .collect();
    dropped_items.sort_by_key(|m| std::cmp::Reverse(m.dropped.load(Ordering::Relaxed)));
    out.push_str(&format!(
        "--- DROPPED GPU WORK ({}) ------------------------------------------------------\n",
        dropped_items.len()
    ));
    for m in dropped_items {
        let detail = m
            .last_detail
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        out.push_str(&format!(
            "  [{:<12}] {:<44} dropped={} total_calls={} unique_keys={} repeats={} {}\n",
            m.subsystem.as_str(),
            m.api,
            m.dropped.load(Ordering::Relaxed),
            m.calls.load(Ordering::Relaxed),
            m.unique_key_count(),
            m.repeated_problems.load(Ordering::Relaxed),
            detail
        ));
    }
    out.push('\n');

    let mut approx_items: Vec<&Arc<OpMetrics>> = metrics_snapshot
        .iter()
        .filter(|m| m.approximated.load(Ordering::Relaxed) > 0)
        .collect();
    approx_items.sort_by_key(|m| std::cmp::Reverse(m.approximated.load(Ordering::Relaxed)));
    out.push_str(&format!(
        "--- APPROXIMATIONS ({}) --------------------------------------------------------\n",
        approx_items.len()
    ));
    for m in approx_items {
        let detail = m
            .last_detail
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        out.push_str(&format!(
            "  [{:<12}] {:<44} approx={} total_calls={} unique_keys={} {}\n",
            m.subsystem.as_str(),
            m.api,
            m.approximated.load(Ordering::Relaxed),
            m.calls.load(Ordering::Relaxed),
            m.unique_key_count(),
            detail
        ));
    }
    out.push('\n');

    let mut failed_items: Vec<&Arc<OpMetrics>> = metrics_snapshot
        .iter()
        .filter(|m| m.failed.load(Ordering::Relaxed) > 0)
        .collect();
    failed_items.sort_by_key(|m| std::cmp::Reverse(m.failed.load(Ordering::Relaxed)));
    out.push_str(&format!(
        "--- FAILED TRANSLATIONS & OPERATIONS ({}) -------------------------------------\n",
        failed_items.len()
    ));
    for m in failed_items {
        let detail = m
            .last_detail
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        out.push_str(&format!(
            "  [{:<12}] {:<44} failed={} total_calls={} unique_keys={} repeats={} last_res={} {}\n",
            m.subsystem.as_str(),
            m.api,
            m.failed.load(Ordering::Relaxed),
            m.calls.load(Ordering::Relaxed),
            m.unique_key_count(),
            m.repeated_problems.load(Ordering::Relaxed),
            format_result_hex(m.last_result.load(Ordering::Relaxed)),
            detail
        ));
    }
    out.push('\n');

    let mut fallback_items: Vec<&Arc<OpMetrics>> = metrics_snapshot
        .iter()
        .filter(|m| m.fallback.load(Ordering::Relaxed) > 0)
        .collect();
    fallback_items.sort_by_key(|m| std::cmp::Reverse(m.fallback.load(Ordering::Relaxed)));
    out.push_str(&format!(
        "--- FALLBACK PATHS USED ({}) --------------------------------------------------\n",
        fallback_items.len()
    ));
    for m in fallback_items {
        let detail = m
            .last_detail
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_default();
        out.push_str(&format!(
            "  [{:<12}] {:<44} fallback={} total_calls={} unique_keys={} {}\n",
            m.subsystem.as_str(),
            m.api,
            m.fallback.load(Ordering::Relaxed),
            m.calls.load(Ordering::Relaxed),
            m.unique_key_count(),
            detail
        ));
    }
    out.push('\n');

    let shader_issues: Vec<(String, String, u64, usize)> = UNIQUE_SHADER_ISSUES
        .get()
        .and_then(|l| l.lock().ok())
        .map(|g| {
            let mut items: Vec<_> = g
                .entries
                .iter()
                .map(|((cat, rsn), (cnt, set))| (cat.clone(), rsn.clone(), *cnt, set.len()))
                .collect();
            items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
            items
        })
        .unwrap_or_default();
    if !shader_issues.is_empty() {
        out.push_str(&format!(
            "--- UNIQUE SHADER / PIPELINE ISSUES ({}) --------------------------------------\n",
            shader_issues.len()
        ));
        for (cat, reason, occ, uniq) in shader_issues {
            out.push_str(&format!(
                "  [{cat:<16}] occurrences={occ:<6} unique_shaders={uniq:<5} reason={reason}\n"
            ));
        }
        out.push('\n');
    }

    let mut by_total_ms: Vec<&Arc<OpMetrics>> = metrics_snapshot.iter().collect();
    by_total_ms.sort_by_key(|m| std::cmp::Reverse(m.total_ns.load(Ordering::Relaxed)));
    out.push_str("--- TOP PERFORMANCE BOTTLENECKS (CUMULATIVE MS) --------------------------------\n");
    for m in by_total_ms.iter().take(25) {
        let calls = m.calls.load(Ordering::Relaxed).max(1);
        let total_ms = m.total_ns.load(Ordering::Relaxed) as f64 / 1e6;
        let max_ms = m.max_ns.load(Ordering::Relaxed) as f64 / 1e6;
        let avg_us = (m.total_ns.load(Ordering::Relaxed) as f64 / calls as f64) / 1e3;
        out.push_str(&format!(
            "  [{:<12}] {:<44} calls={:<9} total={:>9.2}ms avg={:>8.1}us max={:>8.2}ms\n",
            m.subsystem.as_str(),
            m.api,
            calls,
            total_ms,
            avg_us,
            max_ms
        ));
    }
    out.push('\n');

    let mut all_ops: Vec<&Arc<OpMetrics>> = metrics_snapshot.iter().collect();
    all_ops.sort_by(|a, b| {
        a.subsystem
            .cmp(&b.subsystem)
            .then_with(|| b.calls.load(Ordering::Relaxed).cmp(&a.calls.load(Ordering::Relaxed)))
            .then_with(|| a.api.cmp(b.api))
    });
    out.push_str(&format!(
        "--- ALL ENCOUNTERED OPERATIONS ({}) -------------------------------------------\n",
        all_ops.len()
    ));
    out.push_str(&format!(
        "{:<13} {:<42} {:>9} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6} {:>6} {:>9} {:>8}\n",
        "SUBSYSTEM", "API", "CALLS", "WARN", "FAIL", "UNSUP", "FBACK", "UNIMPL", "DROP", "APPROX", "TOT_MS", "MAX_MS"
    ));
    for m in all_ops {
        out.push_str(&format!(
            "{:<13} {:<42} {:>9} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6} {:>6} {:>9.2} {:>8.2}\n",
            m.subsystem.as_str(),
            m.api,
            m.calls.load(Ordering::Relaxed),
            m.warning.load(Ordering::Relaxed),
            m.failed.load(Ordering::Relaxed),
            m.unsupported.load(Ordering::Relaxed),
            m.fallback.load(Ordering::Relaxed),
            m.unimplemented.load(Ordering::Relaxed),
            m.dropped.load(Ordering::Relaxed),
            m.approximated.load(Ordering::Relaxed),
            m.total_ns.load(Ordering::Relaxed) as f64 / 1e6,
            m.max_ns.load(Ordering::Relaxed) as f64 / 1e6,
        ));
    }
    out.push_str("================================================================================\n");
    out
}

pub fn flush_and_write_report(exit_reason: &str) -> Option<PathBuf> {
    if REPORT_FINALIZED.swap(true, Ordering::AcqRel) {
        return SESSION
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|rt| rt.report_path.clone()));
    }
    flush_async();
    let report = build_final_report(exit_reason);

    let (tx_opt, handle_opt, log_path, report_path) = {
        let mut g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        match g.take() {
            Some(rt) => (
                Some(rt.tx),
                rt.handle.lock().ok().and_then(|mut h| h.take()),
                Some(rt.log_path),
                Some(rt.report_path),
            ),
            None => (None, None, None, None),
        }
    };

    if let Some(tx) = tx_opt {
        let _ = tx.send(WriterMsg::Line {
            to_console: false,
            to_file: true,
            text: report.clone(),
        });
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        let _ = tx.send(WriterMsg::Shutdown(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(5));
    }
    HAS_WRITER.store(false, Ordering::Release);
    if let Some(h) = handle_opt {
        let _ = h.join();
    }

    if let Some(ref rp) = report_path {
        let _ = fs::write(rp, &report);
    }

    let _ = log_path;
    if console_live_enabled() || std::env::var_os("LATTICE_QUIET").is_none() {
        eprintln!("\n{report}");
    }
    report_path
}

pub fn heartbeat_stats() -> (u64, u64, u64) {
    let presents = LAST_FRAME_SNAPSHOT
        .get()
        .and_then(|r| r.read().ok())
        .map_or(0, |s| s.presents);
    let total_ops = OPS_REGISTRY
        .get()
        .and_then(|r| r.read().ok())
        .map_or(0, |m| {
            m.values().map(|v| v.calls.load(Ordering::Relaxed)).sum()
        });
    let problem_ops = TOTAL_PROBLEM_EVENTS.load(Ordering::Relaxed);
    (presents, total_ops, problem_ops)
}

pub fn install_ctrl_c_handler() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn SetConsoleCtrlHandler(
                    handler: Option<unsafe extern "system" fn(u32) -> i32>,
                    add: i32,
                ) -> i32;
            }
            unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> i32 {
                if matches!(ctrl_type, 0 | 1 | 2) {
                    if let Some(rp) = flush_and_write_report("console_interrupt") {
                        eprintln!("diagnostics report: {}", rp.display());
                    }
                }
                0
            }
            let _ = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 1) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SESSION_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn parses_all_three_logging_modes() {
        assert_eq!(LogMode::parse("summary"), Some(LogMode::Summary));
        assert_eq!(LogMode::parse("DEBUG"), Some(LogMode::Debug));
        assert_eq!(LogMode::parse("trace"), Some(LogMode::Trace));
        assert_eq!(LogMode::parse("unknown"), None);
    }

    #[test]
    fn aggregates_operations_writes_trace_and_final_report() {
        let _guard = TEST_SESSION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let info = init_session(DiagSessionConfig {
            mode: LogMode::Trace,
            log_dir: tmp.path().to_path_buf(),
            title_name: "unit_test_title".to_string(),
            console_enabled: false,
        })
        .unwrap();

        record(
            Subsystem::XMem,
            "XMemAllocDefault",
            12_500,
            0x1000,
            OpStatus::Success,
            Some("size=4096".to_string()),
        );
        record_with_gdk_slot(
            Subsystem::D3D12X,
            "XboxDevice",
            70,
            5_000,
            0x8000_4001u32 as i32 as i64,
            OpStatus::Unimplemented,
            Some("synthetic slot test".to_string()),
        );
        record(
            Subsystem::Shader,
            "ShaderTranslateTest",
            42_000,
            -1,
            OpStatus::Failed,
            Some("bad opcode".to_string()),
        );
        record_keyed(
            Subsystem::Frame,
            "UnitDropOp",
            0xdead_beef,
            1_000,
            -1,
            OpStatus::Dropped,
            Some("no pso".to_string()),
        );
        record_keyed(
            Subsystem::D3D12X,
            "UnitApproxOp",
            0x1234,
            500,
            0,
            OpStatus::Approximated,
            Some("hint".to_string()),
        );

        let report_path = flush_and_write_report("unit-test").unwrap();
        assert_eq!(report_path, info.report_path);
        assert!(info.log_path.is_file());
        assert!(report_path.is_file());

        let log_txt = fs::read_to_string(&info.log_path).unwrap();
        assert!(log_txt.contains("XMemAllocDefault#"));
        assert!(log_txt.contains("ShaderTranslateTest#"));
        assert!(log_txt.contains("UnitDropOp#"));
        assert!(log_txt.contains("UnitApproxOp#"));

        let rep_txt = fs::read_to_string(&report_path).unwrap();
        assert!(rep_txt.contains("LATTICE FINAL RUNTIME DIAGNOSTICS REPORT"));
        assert!(rep_txt.contains("CAUSAL TIMELINE / EARLIEST FAILURES"));
        assert!(rep_txt.contains("UNSUPPORTED & UNIMPLEMENTED FEATURES"));
        assert!(rep_txt.contains("DROPPED GPU WORK"));
        assert!(rep_txt.contains("APPROXIMATIONS"));
        assert!(rep_txt.contains("FAILED TRANSLATIONS & OPERATIONS"));
        assert!(rep_txt.contains("TOP PERFORMANCE BOTTLENECKS"));
        assert!(rep_txt.contains("ShaderTranslateTest"));
        assert!(rep_txt.contains("UnitDropOp"));
        assert!(rep_txt.contains("UnitApproxOp"));

        let (_presents, total_ops, problem_ops) = heartbeat_stats();
        assert!(total_ops >= 5, "total_ops={total_ops}");
        assert!(problem_ops >= 4, "problem_ops={problem_ops}");
    }

    #[test]
    fn problem_after_many_successes_is_logged_in_summary_mode_and_tagged() {
        let _guard = TEST_SESSION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let info = init_session(DiagSessionConfig {
            mode: LogMode::Summary,
            log_dir: tmp.path().to_path_buf(),
            title_name: "gating_test".to_string(),
            console_enabled: false,
        })
        .unwrap();

        for i in 0..100 {
            record(
                Subsystem::D3D12X,
                "UnitGatedApi",
                1_000,
                0,
                OpStatus::Success,
                Some(format!("ok {i}")),
            );
        }
        record_keyed(
            Subsystem::D3D12X,
            "UnitGatedApi",
            0xabc1,
            2_000,
            0x8007_0057u32 as i32 as i64,
            OpStatus::Failed,
            Some("first failure after 100 successes".to_string()),
        );
        // Trigger device removal once and verify subsequent problems get post_device_removal=true.
        record_keyed(
            Subsystem::D3D12X,
            "UnitGatedApi",
            0xabc2,
            3_000,
            0x887A_0006u32 as i32 as i64,
            OpStatus::Failed,
            Some("triggering hang".to_string()),
        );
        record_keyed(
            Subsystem::Pipeline,
            "UnitPostRemPso",
            0xabc3,
            1_000,
            0x887A_0005u32 as i32 as i64,
            OpStatus::Failed,
            Some("consequence".to_string()),
        );

        let report_path = flush_and_write_report("gating-test").unwrap();
        let log_txt = fs::read_to_string(&info.log_path).unwrap();
        assert!(
            log_txt.contains("first failure after 100 successes"),
            "first problem after 100 successes must be logged in Summary mode; log:\n{log_txt}"
        );
        assert!(log_txt.contains("triggering hang"));
        assert!(log_txt.contains("post_device_removal=true"));

        let rep_txt = fs::read_to_string(&report_path).unwrap();
        assert!(rep_txt.contains("Device Removal : DETECTED"));
        assert!(rep_txt.contains("UnitPostRemPso"));
    }

    #[test]
    fn frame_histogram_computes_percentiles_and_one_percent_low() {
        for _ in 0..99 {
            record_frame_time_ns(16_000_000); // 16.0 ms -> ~62.5 FPS
        }
        record_frame_time_ns(100_000_000); // 100.0 ms -> 1% slow outlier (10.0 FPS)
        let pct = frame_percentiles();
        assert!(pct.frames >= 100);
        assert!(pct.max_ms >= 99.9);
        assert!(pct.p50_ms > 0.0 && pct.p99_ms >= pct.p50_ms);
        assert!(pct.low_1pct_fps > 0.0 && pct.low_1pct_fps <= pct.avg_fps);
    }
}
