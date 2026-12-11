use crate::Sesh;
use rune::{FrameEncoded, FrameOutcome, Runtime};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct TraceConfig {
    output_path: PathBuf,
    exit_after_write: bool,
    origin_ns: Option<u128>,
    main_instant: Instant,
    exec_to_main_ms: Option<f64>,
}

#[derive(Default)]
struct TraceState {
    frames: Vec<Value>,
    on_ready_recorded: bool,
    content_drawn_recorded: bool,
    written: bool,
    sessions_count: usize,
    accounts_count: usize,
    theme: String,
}

static CONFIG: OnceLock<Option<TraceConfig>> = OnceLock::new();
static STATE: Mutex<TraceState> = Mutex::new(TraceState {
    frames: Vec::new(),
    on_ready_recorded: false,
    content_drawn_recorded: false,
    written: false,
    sessions_count: 0,
    accounts_count: 0,
    theme: String::new(),
});

pub fn init() {
    rune::marks::mark("sesh.main");
    let _ = CONFIG.get_or_init(|| {
        let output_path = std::env::var_os("AWSESH_LAUNCH_TRACE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)?;
        let main_instant = Instant::now();
        let origin_ns = std::env::var("AWSESH_LAUNCH_ORIGIN_NS")
            .ok()
            .and_then(|value| value.parse::<u128>().ok());
        let exec_to_main_ms = origin_ns.and_then(|origin| {
            let now_ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            let delta = now_ns.saturating_sub(origin);
            Some(delta as f64 / 1_000_000.0)
        });
        let exit_after_write = std::env::var_os("AWSESH_LAUNCH_TRACE_EXIT")
            .is_some_and(|value| value == "1" || value == "true");
        Some(TraceConfig {
            output_path,
            exit_after_write,
            origin_ns,
            main_instant,
            exec_to_main_ms,
        })
    });
}

pub fn enabled() -> bool {
    CONFIG.get().and_then(Option::as_ref).is_some()
}

pub fn mark(name: &'static str) {
    rune::marks::mark(name);
}

pub fn on_frame_encoded(frame: &FrameEncoded) {
    let Some(config) = CONFIG.get().and_then(Option::as_ref) else {
        return;
    };
    let mut state = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if state.written || state.frames.len() >= 32 {
        return;
    }
    let outcome = match frame.outcome() {
        FrameOutcome::Drawn => "drawn",
        FrameOutcome::Unchanged => "unchanged",
        FrameOutcome::Skipped => "skipped",
        _ => "other",
    };
    let ms_from_main = frame
        .at()
        .saturating_duration_since(config.main_instant)
        .as_secs_f64()
        * 1000.0;
    state.frames.push(json!({
        "seq": frame.seq(),
        "outcome": outcome,
        "msFromMain": round3(ms_from_main),
        "msFromOrigin": config.exec_to_main_ms.map(|base| round3(base + ms_from_main)),
        "updateMs": frame.update_ms().map(round3),
        "encodeMs": frame.encode_ms().map(round3),
        "refreshHz": frame.refresh_hz(),
    }));
}

pub fn on_frame_drawn(runtime: &Runtime<Sesh>) -> bool {
    if !enabled() {
        return false;
    }
    if runtime.state.initialized {
        mark("sesh.content.drawn");
        let mut state = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        if !state.content_drawn_recorded {
            state.content_drawn_recorded = true;
            state.sessions_count = runtime.state.data.sessions.len();
            state.accounts_count = runtime.state.data.accounts.len();
            state.theme = runtime.state.appearance.theme.clone();
            return maybe_flush(&mut state);
        }
    }
    false
}

pub fn on_ready() -> bool {
    mark("sesh.on_ready");
    if !enabled() {
        return false;
    }
    let mut state = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    state.on_ready_recorded = true;
    maybe_flush(&mut state)
}

fn maybe_flush(state: &mut TraceState) -> bool {
    if state.written || !state.on_ready_recorded || !state.content_drawn_recorded {
        return false;
    }
    let Some(config) = CONFIG.get().and_then(Option::as_ref) else {
        return false;
    };
    state.written = true;

    let raw_marks = rune::marks::marks();
    let base = raw_marks
        .iter()
        .find(|(name, _)| *name == "sesh.main")
        .map(|(_, instant)| *instant)
        .unwrap_or(config.main_instant);

    let mut marks_list = Vec::with_capacity(raw_marks.len());
    let mut marks_by_name = Map::new();
    for (name, instant) in &raw_marks {
        let ms_from_main = if *instant >= base {
            instant.duration_since(base).as_secs_f64() * 1000.0
        } else {
            -(base.duration_since(*instant).as_secs_f64() * 1000.0)
        };
        let ms_from_origin = config
            .exec_to_main_ms
            .map(|offset| round3(offset + ms_from_main));
        marks_list.push(json!({
            "name": name,
            "msFromMain": round3(ms_from_main),
            "msFromOrigin": ms_from_origin,
        }));
        marks_by_name.insert(
            (*name).to_owned(),
            json!({
                "msFromMain": round3(ms_from_main),
                "msFromOrigin": ms_from_origin,
            }),
        );
    }

    let mut metrics = Map::new();
    for (name, value) in rune::marks::metrics() {
        metrics.insert(name.to_owned(), json!(value));
    }
    let mut notes = Map::new();
    for (key, value) in rune::marks::notes() {
        notes.insert(key.to_owned(), json!(value));
    }

    let report = json!({
        "pid": std::process::id(),
        "originNs": config.origin_ns.map(|value| value.to_string()),
        "execToMainMs": config.exec_to_main_ms.map(round3),
        "marks": marks_list,
        "marksByName": marks_by_name,
        "metrics": metrics,
        "notes": notes,
        "frames": state.frames,
        "sessionsCount": state.sessions_count,
        "accountsCount": state.accounts_count,
        "theme": state.theme,
    });

    if let Some(parent) = config.output_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
        let temporary = config.output_path.with_extension("json.tmp");
        if std::fs::write(&temporary, bytes).is_ok() {
            let _ = std::fs::rename(&temporary, &config.output_path);
        }
    }
    config.exit_after_write
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}
