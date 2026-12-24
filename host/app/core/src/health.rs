//! Health checks with one-click fixes (requirements §2.4 item 7).
//!
//! The pure checks live here; `Host::health` gathers inputs from the engine and the
//! platform and runs them.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Ok,
    Warn,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fix {
    pub label: String,
    /// The exact command the fix runs, shown before the user clicks.
    pub command: Option<String>,
    /// When set, the UI asks this question before running the fix.
    pub confirm: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthCheck {
    pub id: String,
    pub title: String,
    pub state: CheckState,
    pub detail: String,
    /// The raw cause behind `detail` (an OS or engine message), shown on its own muted line
    /// under the sentence, never inside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub fix: Option<Fix>,
    /// Puts back what an earlier fix changed (Settings shows it; its id is the check's id
    /// with `_undo` after it). GNOME and KDE session settings only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<Fix>,
    /// Set when this check failing means no device can stream: the Host says Not ready.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blocks_all: bool,
    /// Set while the engine is still finding this out: the window asks again soon.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

impl HealthCheck {
    pub fn new(id: &str, title: &str, state: CheckState, detail: impl Into<String>) -> Self {
        HealthCheck {
            id: id.into(),
            title: title.into(),
            state,
            detail: detail.into(),
            reason: None,
            fix: None,
            undo: None,
            blocks_all: false,
            pending: false,
        }
    }

    /// No device can stream while this check fails.
    pub fn with_blocks_all(mut self) -> Self {
        self.blocks_all = true;
        self
    }

    /// The engine has no result for this check yet.
    pub fn with_pending(mut self) -> Self {
        self.pending = true;
        self
    }

    /// Keep a raw cause beside the sentence (`None` keeps none).
    pub fn with_reason(mut self, reason: Option<String>) -> Self {
        self.reason = reason.filter(|r| !r.trim().is_empty());
        self
    }

    pub fn with_fix(mut self, label: &str, command: Option<String>) -> Self {
        self.fix = Some(Fix {
            label: label.into(),
            command,
            confirm: None,
        });
        self
    }

    /// Offer to put back what the fix changed, asking `question` first.
    pub fn with_undo(mut self, label: &str, question: impl Into<String>) -> Self {
        self.undo = Some(Fix {
            label: label.into(),
            command: None,
            confirm: Some(question.into()),
        });
        self
    }

    /// Ask before running the fix (it changes something the user may rely on).
    pub fn with_confirm(mut self, question: impl Into<String>) -> Self {
        if let Some(f) = &mut self.fix {
            f.confirm = Some(question.into());
        }
        self
    }
}

pub const NO_CUDA_LINE: &str = "NVENC without CUDA support";

/// The engine's line when no hardware encoder passed its probe (patch 0196): it has no
/// software encoder, so only PyroWave can still stream.
pub const NO_HW_ENCODER_LINE: &str = "Pyrovision: no hardware video encoder works on this PC";
/// The engine's line when `encoder = nvenc` is pinned and native NVENC fails (patch 0196): it
/// refuses every other encoder then, so only PyroWave can still stream.
pub const NVENC_PINNED_LINE: &str =
    "Pyrovision: encoder = nvenc is set and native NVENC doesn't work";
/// The engine's line on Windows when an AMD encoder is pinned (`encoder = amdvce` and the like)
/// and fails (patch 0198): it refuses every other encoder then, so only PyroWave can stream.
pub const AMF_PINNED_LINE: &str = "Pyrovision: an AMD encoder is set (encoder = ";
/// The engine's line when its probe gave up without a display to probe with, so it tested no
/// encoder (patch 0242, not on Windows: no capture yet, e.g. the portal awaits its permission).
pub const NO_CAPTURE_PROBE_LINE: &str =
    "Pyrovision: no video encoder was tested because the engine couldn't capture the screen";
/// Upstream's line when the engine starts without a working capture (no screen to probe with).
const CAPTURE_INIT_FAILED_LINE: &str = "Unable to initialize capture method";

/// Engine guard (§2.1): an NVIDIA build without CUDA adds about 11 ms of latency.
/// `encoder` is the encoder the engine chose, as `/api/session` reports it (`None` or empty
/// when the API has no answer). Without it, the log's "Found <codec> encoder: <name>
/// [<encoder>]" lines name the chosen one. A mention of nvenc says nothing about the GPU:
/// upstream logs "Trying encoder [nvenc]" for every probe, NVENC first, on AMD and Intel too.
/// The CUDA verdict needs a log that covers an encoder probe; the engine logs `config:`
/// lines at start, so a log without them can't tell.
pub fn engine_build_check(log: Option<&str>, encoder: Option<&str>) -> HealthCheck {
    const ID: &str = "engine_build";
    const TITLE: &str = "Engine build (CUDA)";
    // An engine built without CUDA and replaced since leaves its warning earlier in the log
    let log = log.map(last_engine_run);
    // The probe gave up after the last encoder it found (or found none): no H.264/HEVC/AV1.
    // The API names no encoder then, and the log's earlier "Found" lines are stale.
    let gave_up = log.and_then(probe_gave_up);
    if let Some(line) = gave_up.filter(|_| encoder.is_none_or(|e| e.trim().is_empty())) {
        // Every encoder probe needs a captured frame: without the screen it says nothing
        // about the graphics card (seen headless, 2026-11-22)
        if line == NO_CAPTURE_PROBE_LINE
            || log.is_some_and(|l| l.contains(CAPTURE_INIT_FAILED_LINE))
        {
            return HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                "The engine couldn't capture the screen, so it couldn't test the graphics \
                 card encoder. See Capture backend, then restart the engine while you're \
                 signed in to the desktop.",
            );
        }
        let failed = if line == NVENC_PINNED_LINE {
            // An install seeded before 0196 may still pin native NVENC on an AMD or Intel PC
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Fail,
                "NVIDIA's encoder is set but doesn't work on this PC, so H.264, HEVC and AV1 \
                 can't stream. Remove encoder = nvenc, then restart the engine.",
            )
        } else if line == AMF_PINNED_LINE {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Fail,
                "AMD's encoder is set but doesn't work on this PC, so H.264, HEVC and AV1 \
                 can't stream. Remove the encoder line from engine.conf, then restart the engine.",
            )
        } else {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Fail,
                "No graphics card encoder works, so H.264, HEVC and AV1 can't stream. \
                 Update the graphics driver, then restart the engine.",
            )
        };
        return if log.is_some_and(|l| pyrowave_after(l, line)) {
            failed
        } else {
            failed.with_blocks_all()
        };
    }
    let encoder = encoder
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .or_else(|| log.and_then(chosen_encoder_in_log));
    // Only NVENC has a CUDA path; any other encoder settles the check on its own.
    if let Some(e) = encoder.as_deref().filter(|e| !is_nvenc(e)) {
        return if e == "software" {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                "Software encoding: no hardware encoder passed the engine's check, so the \
                 processor encodes every frame. Check the graphics driver, then restart the engine.",
            )
        } else {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Ok,
                format!("{} (no CUDA needed)", encoder_label(e)),
            )
        };
    }
    let Some(log) = log else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine log isn't available. Start the engine and check again.",
        );
    };
    if log.contains(NO_CUDA_LINE) {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Fail,
            "This engine build has no CUDA, so every frame takes a CPU detour (about 11 ms). \
             Install Pyrovision, which has it.",
        );
    }
    let started = log
        .lines()
        .any(|l| l.contains("config:") || l.contains("config: '"));
    if !started {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The log doesn't cover an engine start yet.",
        );
    }
    HealthCheck::new(
        ID,
        TITLE,
        CheckState::Ok,
        if encoder.is_some() {
            "NVENC with CUDA"
        } else {
            "No CUDA warning in the log"
        },
    )
}

/// NVIDIA's encoders: native NVENC, and FFmpeg's NVENC (`nvenc_legacy`, Linux).
fn is_nvenc(encoder: &str) -> bool {
    encoder.starts_with("nvenc")
}

/// A readable name for one of the engine's encoders (Vibepollo's `encoder_t` names).
fn encoder_label(encoder: &str) -> String {
    match encoder {
        e if is_nvenc(e) => "NVIDIA NVENC",
        "amdvce_experimental" => "AMD AMF",
        "amdvce_ffmpeg" | "amdvce" => "AMD AMF (through FFmpeg)",
        "quicksync" => "Intel Quick Sync",
        "vaapi" => "VA-API (AMD or Intel)",
        "vulkan" => "Vulkan Video",
        "mediafoundation" => "Media Foundation",
        "videotoolbox" => "VideoToolbox",
        "software" => "Software (processor)",
        other => return format!("Encoder {other}"),
    }
    .to_string()
}

/// The encoder the engine chose, from its last "Found <codec> encoder: <name> [<encoder>]"
/// line: the engine logs those only for the encoder it settled on, unlike "Trying encoder".
fn chosen_encoder_in_log(log: &str) -> Option<String> {
    log.lines().rev().find_map(|l| {
        let rest = ["H.264", "HEVC", "AV1"].iter().find_map(|c| {
            let key = format!("Found {c} encoder: ");
            l.find(&key).map(|i| &l[i + key.len()..])
        })?;
        let (_, b) = rest.split_once('[')?;
        let (name, _) = b.split_once(']')?;
        Some(name.trim().to_string()).filter(|n| !n.is_empty())
    })
}

/// The engine's last line that its probe gave up (no hardware encoder, a pinned native
/// NVENC or AMD encoder that failed, or no display to probe with), when it comes after its last "Found <codec> encoder" line (a later
/// probe that found one settles it).
fn probe_gave_up(log: &str) -> Option<&'static str> {
    let (failed, line) = [
        NO_HW_ENCODER_LINE,
        NVENC_PINNED_LINE,
        AMF_PINNED_LINE,
        NO_CAPTURE_PROBE_LINE,
    ]
    .into_iter()
    .filter_map(|line| log.rfind(line).map(|at| (at, line)))
    .max()?;
    let found = ["H.264", "HEVC", "AV1"]
        .iter()
        .filter_map(|c| log.rfind(&format!("Found {c} encoder: ")))
        .max();
    found.is_none_or(|f| f < failed).then_some(line)
}

/// Whether PyroWave still streams after the probe gave up with `line`. The engine tries it right
/// after that line and offers it when it works (patch 0028), and the TV app's Auto then picks it
/// for programs and games on Ethernet (CodecPlanner.plan), so no setting has to change.
fn pyrowave_after(log: &str, line: &str) -> bool {
    log.rfind(line)
        .is_some_and(|at| log[at..].contains("Found PyroWave encoder"))
}

/// The log from the engine's last start on. The log covers every engine run of this boot,
/// and the engine logs "<name> version: <version> commit: <commit>" once as it starts (its
/// `config:` lines come again before every stream). The whole log when it has no start
/// line (cut off, or a log file that holds one run).
fn last_engine_run(log: &str) -> &str {
    last_engine_start(log).unwrap_or(log)
}

/// [`last_engine_run`], `None` when the log has no start line.
fn last_engine_start(log: &str) -> Option<&str> {
    let start = log.rmatch_indices(" version: ").find_map(|(i, _)| {
        let from = log[..i].rfind('\n').map_or(0, |n| n + 1);
        let to = log[i..].find('\n').map_or(log.len(), |n| i + n);
        log[from..to].contains(" commit: ").then_some(from)
    });
    start.map(|s| &log[s..])
}

/// Whether the engine's encoder probe still runs: it started in this log, and no encoder was
/// found and no line ended the probe since it last went on. "Couldn't find any working encoder"
/// ends nothing, because the engine then tries the other encoders, and Windows retries a failed
/// probe. A failed probe ends with PyroWave's own result (engine video.cpp, fail_probe). A log
/// that lost the engine's start can't tell, so it doesn't count as running.
fn probe_running(log: &str) -> bool {
    let Some(run) = last_engine_start(log) else {
        return false;
    };
    let found = run
        .rfind("Found H.264 encoder: ")
        .max(run.rfind("Found HEVC encoder: "))
        .max(run.rfind("Found AV1 encoder: "));
    if found.is_some() {
        return false;
    }
    let went_on = run
        .rfind("Trying encoder [")
        .max(run.rfind("Couldn't find any working encoder"))
        .max(run.rfind("Startup encoder probe failed; retrying"));
    let ended = run
        .rfind("Found PyroWave encoder")
        .max(run.rfind("PyroWave is unavailable"))
        .max(run.rfind("PyroWave is disabled by configuration"))
        .max(run.rfind("GPU memory check: refusing the PyroWave probe"))
        .max(run.rfind("Failed to probe encoders"))
        .max(run.rfind("reached its terminal retry limit"));
    ended.is_none_or(|e| went_on.is_some_and(|w| w > e))
}

/// Which encoders the engine's start-up probe found (optimization plan H-4).
pub fn encoders_check(log: Option<&str>) -> HealthCheck {
    let mut check = encoders_found(log);
    if log.is_some_and(probe_running) {
        // One that failed so far isn't the probe's result
        if check.state != CheckState::Warn {
            check.state = CheckState::Unknown;
            check.detail = "The engine is still probing its encoders.".into();
            check.blocks_all = false;
        }
        check.pending = true;
    }
    check
}

fn encoders_found(log: Option<&str>) -> HealthCheck {
    const ID: &str = "encoders";
    const TITLE: &str = "Encoders";
    let Some(log) = log else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine log isn't available.",
        );
    };
    let log = last_engine_run(log);
    // "Found HEVC encoder: hevc_nvenc [nvenc_legacy]" -> "HEVC (nvenc_legacy)"
    let found = |codec: &str| {
        let key = format!("Found {codec} encoder: ");
        log.lines().rev().find_map(|l| {
            let rest = &l[l.find(&key)? + key.len()..];
            let backend = rest
                .split_once('[')
                .and_then(|(_, b)| b.split_once(']'))
                .map(|(b, _)| b.to_string());
            Some(match backend {
                Some(b) => format!("{codec} ({b})"),
                None => codec.to_string(),
            })
        })
    };
    let mut list: Vec<String> = ["HEVC", "H.264", "AV1"]
        .iter()
        .filter_map(|c| found(c))
        .collect();
    if log.contains("Found PyroWave encoder") {
        list.push("PyroWave".into());
    }
    if list.is_empty() {
        let started = log.lines().any(|l| l.contains("config: '"));
        // The probe's end, when nothing worked (video.cpp, main.cpp): until one of these, a
        // "Creating encoder" line is a probe still running, not a failed one (P1.10: the Host
        // window's first health at the engine's start showed this Fail for a few seconds)
        let probe_failed = log.contains("Couldn't find any working encoder")
            || log.contains("Unable to initialize a working video encoder")
            || log.contains("no hardware video encoder works")
            || log.contains("Startup encoder probe failed")
            || log.contains("Failed to probe encoders");
        // The engine names the graphics card's encoders as the cause. Without a usable card on
        // Windows no "Creating encoder" comes before that
        let no_hardware = probe_gave_up(log).is_some_and(|l| l != NO_CAPTURE_PROBE_LINE)
            && !log.contains(CAPTURE_INIT_FAILED_LINE);
        if started && log.contains("Creating encoder") && !probe_failed {
            return HealthCheck::new(
                ID,
                TITLE,
                CheckState::Unknown,
                "The engine is still probing its encoders.",
            );
        }
        return if started && probe_failed && (no_hardware || log.contains("Creating encoder")) {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Fail,
                "The engine found no working video encoder. Check the graphics driver, then restart the engine.",
            )
            .with_blocks_all()
        } else if started && probe_failed {
            // The probe gave up before it reached an encoder: nothing to capture (P1.10
            // review L3: GNOME without screen sharing)
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Unknown,
                "The engine tested no encoder at its last start. See Capture backend.",
            )
        } else {
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Unknown,
                "The engine hasn't probed its encoders yet.",
            )
        };
    }
    let state = if list.iter().any(|c| c.starts_with("HEVC")) {
        CheckState::Ok
    } else {
        CheckState::Warn
    };
    let mut detail = list.join(", ");
    if state == CheckState::Warn {
        detail.push_str(". No HEVC, so the TV falls back to H.264 (more bandwidth).");
    }
    HealthCheck::new(ID, TITLE, state, detail)
}

/// The engine's line naming the chip it encodes on (engine patch 0200, `describe()`):
/// `render device: /dev/dri/renderD129 (0000:03:00.0, 1002:7550; reason: compositor main
/// device)`, with PCI vendor:device ids, not a name (the Host names the chip from sysfs and
/// pci.ids). Read tolerantly: the parentheses, the address, the ids and the reason may each be
/// missing, and a name in the ids' place is kept. A PC without a render node gets
/// `render device: none (this PC has no DRM render node)`.
pub const RENDER_DEVICE_KEY: &str = "render device: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderDevice {
    /// `/dev/dri/renderD129`, or a `/dev/dri/by-path/…` link
    pub node: String,
    /// `0000:03:00.0`
    pub pci: Option<String>,
    /// PCI vendor:device, `1002:7550`
    pub ids: Option<String>,
    pub name: Option<String>,
    pub reason: Option<String>,
}

/// What follows "render device: " on the last such line of the engine's last run.
fn render_device_line(log: &str) -> Option<&str> {
    let log = last_engine_run(log);
    let line = log.lines().rev().find(|l| l.contains(RENDER_DEVICE_KEY))?;
    Some(line[line.find(RENDER_DEVICE_KEY)? + RENDER_DEVICE_KEY.len()..].trim())
}

/// `1002:7550`: four hex digits, a colon, four hex digits.
fn is_pci_ids(s: &str) -> bool {
    let hex4 = |p: &str| p.len() == 4 && p.chars().all(|c| c.is_ascii_hexdigit());
    s.split_once(':').is_some_and(|(v, d)| hex4(v) && hex4(d))
}

/// The engine's last "render device: " line of its last run, if it has one with a node.
pub fn render_device_in_log(log: &str) -> Option<RenderDevice> {
    let rest = render_device_line(log)?;
    let (node, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if !node.starts_with('/') {
        return None;
    }
    let rest = rest.trim();
    // The outer parentheses only: a name may hold its own
    let inner = match rest.strip_prefix('(') {
        Some(r) => r.rfind(')').map_or(r, |e| &r[..e]),
        None => rest,
    };
    let (about, reason) = match inner.rsplit_once("reason:") {
        Some((a, r)) => (a.trim().trim_end_matches([';', ',']).trim(), Some(r.trim())),
        None => (inner.trim(), None),
    };
    let (pci, about) = match about.split_once(',') {
        Some((first, rest)) if crate::gpu::is_pci_address(first.trim()) => {
            (Some(first.trim()), rest.trim())
        }
        _ if crate::gpu::is_pci_address(about) => (Some(about), ""),
        _ => (None, about),
    };
    let (ids, name) = if is_pci_ids(about) {
        (Some(about.to_ascii_lowercase()), None)
    } else {
        (None, Some(about))
    };
    let some = |v: Option<&str>| v.filter(|v| !v.is_empty()).map(str::to_string);
    Some(RenderDevice {
        node: node.to_string(),
        pci: pci.and_then(crate::gpu::full_pci_address),
        ids,
        name: some(name),
        reason: some(reason),
    })
}

/// The chip behind the engine's render node: by its address, else by the by-path link's
/// address, else by the render node or card name.
fn chip_of<'a>(dev: &RenderDevice, gpus: &'a [crate::gpu::Gpu]) -> Option<&'a crate::gpu::Gpu> {
    let by_pci = |pci: &str| gpus.iter().find(|g| g.pci.as_deref() == Some(pci));
    if let Some(g) = dev.pci.as_deref().and_then(by_pci) {
        return Some(g);
    }
    let file = dev.node.rsplit('/').next().unwrap_or("");
    let linked = file
        .strip_prefix("pci-")
        .and_then(|f| {
            f.strip_suffix("-render")
                .or_else(|| f.strip_suffix("-card"))
        })
        .and_then(crate::gpu::full_pci_address);
    if let Some(g) = linked.as_deref().and_then(by_pci) {
        return Some(g);
    }
    gpus.iter().find(|g| {
        g.card == file || g.render_node.as_deref().and_then(|r| r.rsplit('/').next()) == Some(file)
    })
}

/// Which graphics chip the engine encodes on, from its "render device" line, and whether
/// the desktop draws on another one (frames then cross between chips: slow, or no picture)
/// or on a chip that drives no monitor (the BIOS made it the primary display adapter).
/// `gpus` are this PC's chips and `desktop` the index of the one the Host guesses the
/// compositor draws on (`None` when unknown). When the engine says it followed the
/// compositor's main device, its chip is the desktop's and the Host's guess is not used.
pub fn gpu_check(
    log: Option<&str>,
    gpus: &[crate::gpu::Gpu],
    desktop: Option<usize>,
) -> HealthCheck {
    const ID: &str = "gpu";
    const TITLE: &str = "Graphics chip";
    let Some(log) = log else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine log isn't available.",
        );
    };
    let Some(dev) = render_device_in_log(log) else {
        if render_device_line(log).is_some_and(|l| l.starts_with("none")) {
            return HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                "No graphics chip for encoding was found.",
            );
        }
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine's log doesn't name its graphics chip.",
        );
    };
    let chip = chip_of(&dev, gpus);
    let label = |g: &crate::gpu::Gpu| g.name.clone().unwrap_or_else(|| g.card.clone());
    let engine = dev
        .name
        .clone()
        .or_else(|| chip.map(label))
        .or_else(|| dev.ids.clone())
        .unwrap_or_else(|| dev.node.clone());
    let node = &dev.node;
    let reason = dev.reason.as_ref().map(|r| format!("reason: {r}"));
    let followed = dev.reason.as_deref() == Some("compositor main device");
    let pinned = dev
        .reason
        .as_deref()
        .is_some_and(|r| r.contains("adapter_name"));
    let ok = || {
        HealthCheck::new(
            ID,
            TITLE,
            CheckState::Ok,
            format!("Encoding on {engine} ({node})"),
        )
        .with_reason(reason.clone())
    };
    let warn = |detail: String| {
        HealthCheck::new(ID, TITLE, CheckState::Warn, detail).with_reason(reason.clone())
    };
    let desktop = if followed {
        chip
    } else {
        desktop.and_then(|i| gpus.get(i))
    };
    let Some(d) = desktop else {
        return ok();
    };
    let desktop = label(d);
    // Whole sentences, one per case (translation-ready)
    // The desktop on a chip without monitors while another has them: the BIOS made it the
    // primary display adapter. Never point the engine at it, wherever it encodes now
    if d.outputs.is_empty() {
        if let Some(m) = gpus
            .iter()
            .find(|g| g.card != d.card && !g.outputs.is_empty())
        {
            let monitors = label(m);
            return warn(format!(
                "The desktop draws on {desktop}, but the \
                 monitors are on {monitors}. Make {monitors} the primary display adapter in \
                 the BIOS, then restart the PC."
            ));
        }
    }
    if followed {
        return ok();
    }
    let engine_pci = dev.pci.clone().or_else(|| chip.and_then(|g| g.pci.clone()));
    let (Some(e), Some(p)) = (engine_pci, d.pci.as_deref()) else {
        return ok();
    };
    if e == p {
        return ok();
    }
    let lead = format!("Encoding on {engine} ({node}), but the desktop draws on {desktop}.");
    let engine_outputs = chip.is_some_and(|g| !g.outputs.is_empty());
    let detail = if engine_outputs && !d.outputs.is_empty() {
        format!(
            "{lead} Plug every monitor into one graphics chip, make it the primary display \
             adapter in the BIOS, then restart the PC."
        )
    } else if d.outputs.is_empty() {
        // No chip shows a connected monitor: no chip to point the engine at
        if pinned {
            format!("{lead} Remove adapter_name from engine.conf, then restart the engine.")
        } else {
            lead
        }
    } else if pinned {
        format!(
            "{lead} Point adapter_name in engine.conf at /dev/dri/by-path/pci-{p}-render, or \
             remove it."
        )
    } else {
        format!(
            "{lead} Point adapter_name in engine.conf at /dev/dri/by-path/pci-{p}-render, then \
             restart the engine."
        )
    };
    warn(detail)
}

/// Thread priority for capture and encode (H-4): the engine raises it through RTKit or
/// CAP_SYS_NICE and logs a warning when it can't. Only a stream start shows it.
pub fn priority_check(log: Option<&str>) -> HealthCheck {
    const ID: &str = "priority";
    const TITLE: &str = "Stream thread priority";
    let Some(log) = log else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine log isn't available.",
        );
    };
    // Only lines since the last stream start count (the log covers the engine's whole run)
    let Some(start) = log.rfind("CLIENT CONNECTED") else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "Shows after the first stream since the engine started.",
        );
    };
    if log[start..].contains("Cannot raise thread priority") {
        HealthCheck::new(
            ID,
            TITLE,
            CheckState::Warn,
            "The engine runs at normal priority, so a busy PC can add latency. Install rtkit \
             (sudo pacman -S rtkit on Arch), then restart the engine.",
        )
    } else {
        HealthCheck::new(ID, TITLE, CheckState::Ok, "Raised for the last stream")
    }
}

/// Windows: the engine's own virtual display driver, from `/api/metadata`
/// (`virtual_display_driver.status`), which makes each device's screen. The engine reports a
/// driver that isn't there as failed, so `installed` (Windows' own device list; `None`: it
/// didn't say) tells off from broken. Off is a choice, not a problem.
pub fn virtual_display_check(
    metadata: Option<&serde_json::Value>,
    installed: Option<bool>,
) -> HealthCheck {
    const ID: &str = "virtual_display";
    const TITLE: &str = "Device displays";
    let Some(m) = metadata else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine doesn't answer, so its display driver can't be checked.",
        );
    };
    let gpu = m["gpus"]
        .as_array()
        .filter(|g| g.len() > 1)
        .and_then(|g| {
            g.iter()
                .max_by_key(|g| g["dedicated_video_memory"].as_u64().unwrap_or(0))
        })
        .and_then(|g| g["description"].as_str())
        .map(|d| format!(" Displays render on {d}."))
        .unwrap_or_default();
    let driver = &m["virtual_display_driver"];
    match driver["status"].as_str() {
        Some("ready") => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Ok,
            format!("Each device gets a display at its own size.{gpu}"),
        ),
        // Name Settings' Turn on here once `win_driver::switch_ready` lets its row show
        Some(_) if installed == Some(false) => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Ok,
            "Off. Devices show one of this PC's monitors, so one has to be connected.",
        ),
        // The engine checks again when a stream starts
        Some("unknown") => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine hasn't checked its display driver yet. It does when a stream starts.",
        ),
        // A restart changes nothing here
        Some("version_incompatible") => HealthCheck::new(
            ID,
            TITLE,
            if installed == Some(true) {
                CheckState::Fail
            } else {
                CheckState::Warn
            },
            "The display driver's version doesn't match the engine's, so devices see a PC \
             monitor instead of a display at their own size.",
        ),
        Some(s) => HealthCheck::new(
            ID,
            TITLE,
            if installed == Some(true) {
                CheckState::Fail
            } else {
                CheckState::Warn
            },
            format!(
                "The engine's display driver is {}: devices see a PC monitor instead of a \
                 display at their own size. Restart Windows, then check again.",
                s.replace('_', " ")
            ),
        ),
        None => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "This engine doesn't report its display driver.",
        ),
    }
}

/// Screens the engine can capture (H-4): it warns when an output has no mode (a monitor
/// asleep or unplugged), which leaves nothing to stream from that output.
pub fn outputs_check(log: Option<&str>) -> HealthCheck {
    const ID: &str = "outputs";
    const TITLE: &str = "Displays";
    let Some(log) = log else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "The engine log isn't available.",
        );
    };
    // The newest of: an output without a mode, or a capture that found its monitor
    let bad = log.rfind("has no mode (");
    let good = log
        .rfind("Selected monitor")
        .max(log.rfind("[wayland] Name:"));
    match (bad, good) {
        (Some(b), g) if g.is_none_or(|g| b > g) => {
            // "[wlgrab] Output DP-1 has no mode (0x0); waiting for it (3 refusals so far)"
            let name = log[..b]
                .rsplit_once("Output ")
                .map(|(_, n)| n.trim())
                .filter(|n| !n.is_empty() && !n.contains('\n'))
                .unwrap_or("a monitor");
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "The engine last saw {name} without a picture mode, usually a monitor \
                     asleep or switched off. Wake it before streaming that monitor."
                ),
            )
        }
        (_, Some(_)) => HealthCheck::new(ID, TITLE, CheckState::Ok, "Capture found its display"),
        _ => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Unknown,
            "Shows after the first stream.",
        ),
    }
}

/// The Linux desktop the capture and session checks judge by (GNOME/KDE plan §4.7 item 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxDesktop {
    /// Hyprland or Sway: the wlroots export protocol (`capture = wlr`).
    Wlroots,
    Gnome,
    Kde,
    X11,
    Gamescope,
    /// A desktop the Host doesn't know: its capture is judged as wlroots' (as before).
    Other,
}

/// The engine config's `capture` line after the capture fix on this desktop: `wlr` on
/// wlroots and where the desktop isn't known (judged as before, [`judged_as_wlroots`]),
/// else none, so the engine picks (patch 0230: wlr and kwin first, then the portal). `""`
/// removes the line (`PATCH /api/config`).
pub fn capture_fix_value(desktop: Option<LinuxDesktop>) -> &'static str {
    match desktop {
        Some(d) if !judged_as_wlroots(d) => "",
        _ => "wlr",
    }
}

/// wlroots, and a desktop the Host doesn't know: capture is judged as on every Linux before
/// GNOME and KDE support (wlr or a Fail). Diagnostics over ssh on Hyprland see no desktop
/// unless its socket folder is found (P1.10 review M1): never more lenient there.
fn judged_as_wlroots(desktop: LinuxDesktop) -> bool {
    matches!(desktop, LinuxDesktop::Wlroots | LinuxDesktop::Other)
}

/// The three session settings a PC needs to stream with nobody at it (GNOME/KDE plan §4.4),
/// as `platform::linux::session` reads them. `None`: the Host couldn't read it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionSettings {
    /// The login screen signs this user in by itself.
    pub autologin: Option<bool>,
    /// The session locks by itself (when idle, or at resume).
    pub auto_lock: Option<bool>,
    /// The PC sleeps by itself when idle on AC power.
    pub suspend_on_ac: Option<bool>,
}

/// What the GNOME screen-sharing check reads besides the engine log (GNOME/KDE plan §4.2,
/// §4.7 item 6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenShare {
    /// The engine's saved permission (its `portal_token` file) is there.
    pub token_saved: bool,
    /// How GNOME's window names the monitor to tick (Mutter's display name, with where it
    /// is when two share a name). `None`: several monitors and none chosen, or unread.
    pub monitor: Option<String>,
    /// More than one monitor is connected.
    pub several: bool,
    /// The connector of the monitor chosen in Settings › Streaming; `None`: none chosen.
    pub chosen: Option<String>,
}

/// How GNOME's screen-sharing window names the monitor on `connector`: its display name in
/// curly quotes (a name may end in an inch mark, `Dell 27"`), and where it is when another connected monitor has the same name (left to right;
/// top to bottom when they are stacked). `monitors`: each connected monitor's connector,
/// display name and top-left corner. `None`: not listed.
pub fn monitor_to_tick(connector: &str, monitors: &[(String, String, i32, i32)]) -> Option<String> {
    let (_, name, x, y) = monitors.iter().find(|(c, ..)| c == connector)?;
    let mut twins: Vec<(i32, i32)> = monitors
        .iter()
        .filter(|(_, n, ..)| n == name)
        .map(|(_, _, x, y)| (*x, *y))
        .collect();
    if twins.len() < 2 {
        return Some(format!("“{name}”"));
    }
    let stacked = twins.iter().all(|(tx, _)| tx == x);
    let (first, last, from) = if stacked {
        twins.sort_by_key(|&(x, y)| (y, x));
        ("the top one", "the bottom one", "the top")
    } else {
        twins.sort();
        ("the one on the left", "the one on the right", "the left")
    };
    let at = twins.iter().position(|t| *t == (*x, *y)).unwrap_or(0);
    let place = match (at, twins.len()) {
        (0, _) => first.to_string(),
        (i, n) if i + 1 == n => last.to_string(),
        (i, _) => format!("number {} from {from}", i + 1),
    };
    Some(format!("“{name}” ({place})"))
}

/// The engine asks for GNOME's permission (its screen-sharing window shows): 0231's first
/// ask, 0235's ask after a token GNOME no longer knows, and a probe GNOME left unanswered
/// (its window was up) on an engine without 0235.
const PORTAL_ASK_LINES: [&str; 4] = [
    "[portalgrab] No saved portal permission: asking for it",
    "[portalgrab] The saved portal permission was not restored: asking for it again",
    "[portalgrab] The portal gave no stream for the saved restore token",
    "[portalgrab] No answer from the portal for ",
];
/// The user said yes (0231), or the engine kept a token.
const PORTAL_GRANTED_LINES: [&str; 3] = [
    "[portalgrab] Portal permission granted",
    "[portalgrab] Saved portal restore token",
    "Screencasting with XDG portal",
];
/// The user closed GNOME's window or clicked Cancel (0231).
const PORTAL_REFUSED_LINE: &str = "[portalgrab] Portal permission was not granted";
/// One monitor GNOME shares (the engine lists them when it reads the portal's streams),
/// then its connector and `'`.
const PORTAL_STREAM_LINE: &str = "[portalgrab] Found stream for display id/name: '";

/// GNOME's screen sharing (GNOME/KDE plan §4.2, §4.7 item 6, task P1.11): GNOME asks once,
/// at this PC, which monitors devices may see; the engine keeps the answer as a restore
/// token. It asks again when a monitor changes, or when the engine ended while GNOME was
/// asking (xdg-desktop-portal drops the saved answer when a request starts and saves it
/// again only when it succeeds). A lock ends every capture until someone unlocks at the PC.
/// GNOME only, and only while the engine captures through the portal (`capture` unset or
/// `portal`). `log`: the engine log; its last run says whether GNOME is asking now.
pub fn screen_share_check(
    desktop: Option<LinuxDesktop>,
    capture: Option<&str>,
    log: Option<&str>,
    s: &ScreenShare,
) -> Option<HealthCheck> {
    const ID: &str = "screen_share";
    const TITLE: &str = "Screen sharing";
    const ALLOW: &str = "Allow screen sharing";
    if desktop? != LinuxDesktop::Gnome {
        return None;
    }
    if !matches!(capture.map(str::trim), None | Some("") | Some("portal")) {
        return None;
    }
    let tick = match (&s.monitor, s.several) {
        (Some(m), _) => format!("tick {m} and click Share"),
        (None, true) => "tick the one monitor devices should see and click Share".to_string(),
        (None, false) => "tick the monitor and click Share".to_string(),
    };
    let run = log.map(last_engine_run).unwrap_or("");
    let last = |lines: &[&str]| lines.iter().filter_map(|l| run.rfind(*l)).max();
    let asked = last(&PORTAL_ASK_LINES);
    let granted = last(&PORTAL_GRANTED_LINES);
    let refused = run.rfind(PORTAL_REFUSED_LINE);
    let after = |a: Option<usize>, b: Option<usize>| a.is_some() && a > b;
    if after(refused, granted) {
        return Some(
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "Screen sharing was refused in GNOME's window, so devices can't stream. \
                     Click Allow screen sharing at this PC, then {tick}."
                ),
            )
            .with_fix(ALLOW, None),
        );
    }
    if after(asked, granted) {
        let detail = if s.token_saved {
            format!(
                "GNOME asks again after a monitor change, or after the engine ended \
                 mid-question. Until you {tick}, devices can't stream."
            )
        } else {
            // The engine's first ask names no parent window: GNOME may draw its window over
            // the Host's and still leave the keys and clicks with the Host (P1.12 B8)
            format!(
                "At this PC, GNOME's window asks which monitor devices may see: {tick}. Minimize \
                 Pyrovision Host if it's behind, or click Ask again if it's gone."
            )
        };
        return Some(
            HealthCheck::new(ID, TITLE, CheckState::Warn, detail).with_fix("Ask again", None),
        );
    }
    if !s.token_saved {
        return Some(
            HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "GNOME asks once which monitor devices may see. Click Allow screen sharing \
                     at this PC, then {tick}."
                ),
            )
            .with_fix(ALLOW, None),
        );
    }
    // Another monitor chosen in Settings › Streaming than the ones GNOME shares (only those
    // ticked in its window): the engine can't stream it
    let shared: Vec<&str> = run
        .match_indices(PORTAL_STREAM_LINE)
        .filter_map(|(i, l)| run[i + l.len()..].split('\'').next())
        .collect();
    // Two monitors of the same model with no serial: GNOME gives the first one back for both
    // when it restores the answer (P1.9), so one listing (the engine's lines in a row) names
    // it twice. Listings repeat in a run, so only a repeat within one counts
    let mut twins = false;
    let mut listing: Vec<&str> = vec![];
    for line in run.lines() {
        match line.find(PORTAL_STREAM_LINE) {
            Some(i) => {
                let c = line[i + PORTAL_STREAM_LINE.len()..].split('\'').next();
                let c = c.unwrap_or_default();
                twins |= listing.contains(&c);
                listing.push(c);
            }
            None => listing.clear(),
        }
    }
    if s.chosen
        .as_deref()
        .is_some_and(|c| !shared.is_empty() && !shared.contains(&c))
    {
        let detail = if twins {
            // Ask again helps only until the engine restarts: say so, or the user loops
            format!(
                "GNOME can't tell same-model monitors apart and shares the first after a restart. \
                 Ask again each time, then {tick}."
            )
        } else {
            format!(
                "GNOME doesn't share the monitor chosen in Settings › Streaming. Click Ask \
                 again at this PC, then {tick}."
            )
        };
        let mut w =
            HealthCheck::new(ID, TITLE, CheckState::Warn, detail).with_fix("Ask again", None);
        if let Some(f) = w.fix.as_mut() {
            f.confirm = Some(format!(
                "GNOME's window opens on this PC: {tick}. A stream that runs now ends."
            ));
        }
        return Some(w);
    }
    let ok = HealthCheck::new(
        ID,
        TITLE,
        CheckState::Ok,
        "Allowed. Locking this PC ends a stream, and devices can't stream again until \
         someone unlocks it here.",
    );
    // Another monitor chosen later: GNOME shares only the ones ticked then
    Some(if s.several {
        let mut c = ok.with_fix("Ask again", None);
        if let Some(f) = c.fix.as_mut() {
            f.confirm = Some(format!(
                "GNOME's window opens on this PC: {tick}. A stream that runs now ends."
            ));
        }
        c
    } else {
        ok
    })
}

/// The engine's warning when the configured `capture` isn't there and it picks one itself
/// (patch 0230).
const CAPTURE_FALLBACK_LINE: &str = "] is not available; selecting a capture method automatically";

/// The capture method the engine last opened, from its "Screencasting with ..." lines
/// (`platform/linux/misc.cpp` display(): every capture and encoder probe logs one).
fn capture_in_log(log: &str) -> Option<&'static str> {
    [
        (log.rfind("Screencasting with Wayland's protocol"), "wlr"),
        (log.rfind("Screencasting with XDG portal"), "portal"),
        (log.rfind("Screencasting with KWin ScreenCast"), "kwin"),
        (log.rfind("] with KMS"), "kms"),
        (log.rfind("Screencasting with KMS"), "kms"),
        (log.rfind("Screencasting with X11"), "x11"),
        (log.rfind("Screencasting with NvFBC"), "nvfbc"),
    ]
    .into_iter()
    .filter_map(|(at, method)| at.map(|at| (at, method)))
    .max()
    .map(|(_, m)| m)
}

/// A capture method in words.
fn capture_label(method: &str) -> String {
    match method {
        "wlr" => "wlr (event-driven)".into(),
        "portal" => "portal (the desktop's screen sharing)".into(),
        "kwin" => "kwin (KWin's screen cast)".into(),
        "kms" => "kms (direct from the graphics card)".into(),
        "x11" => "x11".into(),
        other => other.into(),
    }
}

/// The capture methods that fit a desktop (`None`: the Host can't tell for this desktop).
fn fitting_capture(desktop: LinuxDesktop) -> Option<&'static str> {
    match desktop {
        LinuxDesktop::Wlroots | LinuxDesktop::Other => Some("wlr"),
        LinuxDesktop::Gnome => Some("portal"),
        LinuxDesktop::Kde => Some("kwin"),
        LinuxDesktop::X11 => Some("x11"),
        LinuxDesktop::Gamescope => None,
    }
}

/// The engine's capture method for this desktop (§2.2; GNOME/KDE plan §4.1, §4.7 item 5).
/// `capture`: the config's line (`None` or empty: the engine picks). `desktop`: `None` off
/// Linux. `log`: the engine log, which says what the engine opened at its last start and
/// whether the configured method was missing there (patch 0230 then picks one itself, and
/// the config still names the missing one).
pub fn capture_check(
    capture: Option<&str>,
    desktop: Option<LinuxDesktop>,
    log: Option<&str>,
) -> HealthCheck {
    const ID: &str = "capture";
    const TITLE: &str = "Capture backend";
    const SET_WLR: &str = "Set capture = wlr and restart the engine";
    const SET_AUTO: &str = "Let the engine choose and restart it";
    let Some(desktop) = desktop else {
        return HealthCheck::new(
            ID,
            TITLE,
            CheckState::Ok,
            "Desktop Duplication (engine default)",
        );
    };
    const RESTART: &str = "Restart the engine";
    let wlroots = judged_as_wlroots(desktop);
    let capture = capture.map(str::trim).filter(|c| !c.is_empty());
    // With no line to change off wlroots, the fix only restarts the engine
    let fix_label = match (wlroots, capture) {
        (true, _) => SET_WLR,
        (false, Some(_)) => SET_AUTO,
        (false, None) => RESTART,
    };
    let run = log.map(last_engine_run);
    let opened = run.and_then(capture_in_log);
    let fits = fitting_capture(desktop);
    // The configured method was missing at the last start: never Ok, whatever it then found
    if let (Some(c), Some(run)) = (capture, run) {
        if run.contains(&format!("[{c}{CAPTURE_FALLBACK_LINE}")) {
            let detail = match opened {
                Some(picked) => format!(
                    "capture = {c} didn't work at the engine's last start, so the engine \
                     picked one itself: {}.",
                    capture_label(picked)
                ),
                None => format!(
                    "capture = {c} didn't work at the engine's last start, and the engine \
                     found no other way to capture the screen."
                ),
            };
            return HealthCheck::new(ID, TITLE, CheckState::Warn, detail).with_fix(fix_label, None);
        }
    }
    // Nothing captured since the last start: no method worked at all (not signed in yet,
    // or the desktop's screen sharing is missing)
    if let Some(failed) = run.and_then(|r| r.rfind(CAPTURE_INIT_FAILED_LINE)) {
        let later = run.map(|r| &r[failed..]).and_then(capture_in_log).is_some();
        if !later {
            return HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                "The engine couldn't capture the screen at its last start.",
            )
            .with_fix(fix_label, None);
        }
    }
    match (capture, fits) {
        // Set and right for this desktop
        (Some(c), Some(f)) if c == f => {
            HealthCheck::new(ID, TITLE, CheckState::Ok, capture_label(c))
        }
        // Hyprland and Sway (and a desktop the Host doesn't know) need wlr for low latency
        // and the device's display
        (Some(c), _) if wlroots => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Fail,
            format!(
                "capture = {c}. Pyrovision needs wlr for low latency and the device's display."
            ),
        )
        .with_fix(SET_WLR, None),
        (Some(c), Some(f)) => HealthCheck::new(
            ID,
            TITLE,
            CheckState::Warn,
            format!(
                "capture = {c} doesn't fit this desktop, which uses {f}. Let the engine choose."
            ),
        )
        .with_fix(SET_AUTO, None),
        // Gamescope: the user's choice stands
        (Some(c), None) => HealthCheck::new(ID, TITLE, CheckState::Ok, capture_label(c)),
        // Not set: the engine picks (wlr on Hyprland, kwin on KDE, the portal on GNOME)
        (None, _) => match (opened, fits) {
            (Some(m), Some(f)) if wlroots && m != f => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Warn,
                format!(
                    "capture isn't set, and the engine picked {}. wlr has lower latency.",
                    capture_label(m)
                ),
            )
            .with_fix(SET_WLR, None),
            (Some(m), _) => HealthCheck::new(
                ID,
                TITLE,
                CheckState::Ok,
                format!("{}, chosen by the engine", capture_label(m)),
            ),
            (None, _) => HealthCheck::new(ID, TITLE, CheckState::Ok, "Chosen by the engine"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_driver_that_is_off_is_not_a_failure() {
        let check = |status: &str, installed| {
            let m = serde_json::json!({"virtual_display_driver": {"status": status}});
            let c = virtual_display_check(Some(&m), installed);
            assert!(c.fix.is_none());
            assert!(!c.detail.contains("installer"), "{}", c.detail);
            assert!(!c.detail.contains("Turn on"), "{}", c.detail);
            let restart = c.detail.contains("Restart Windows");
            assert!(!restart || status != "version_incompatible", "{}", c.detail);
            if installed == Some(false) && status != "ready" {
                assert!(c.detail.contains("has to be connected"), "{}", c.detail);
            }
            // A stream falls back to a PC monitor, so no state of the driver stops them all
            assert!(!c.blocks_all, "{status}");
            c.state
        };
        for status in ["failed", "unknown", "watchdog_failed"] {
            assert_eq!(check(status, Some(false)), CheckState::Ok, "{status}");
        }
        assert_eq!(check("ready", Some(false)), CheckState::Ok);
        for status in ["failed", "version_incompatible", "watchdog_failed"] {
            assert_eq!(check(status, Some(true)), CheckState::Fail, "{status}");
            // Windows didn't say whether it is there: no failure claimed
            assert_eq!(check(status, None), CheckState::Warn, "{status}");
        }
        assert_eq!(check("unknown", Some(true)), CheckState::Unknown);
        assert_eq!(
            virtual_display_check(None, Some(false)).state,
            CheckState::Unknown
        );
    }

    #[test]
    fn cuda_guard() {
        let bad = "[2026-10-19 10:00:00]: Info: config: 'capture' = wlr\n\
                   [2026-10-19 10:00:01]: Warning: NVENC without CUDA support. Reverting back to GPU -> RAM -> GPU";
        let c = engine_build_check(Some(bad), None);
        assert_eq!((c.state, c.blocks_all), (CheckState::Fail, false));
        assert_eq!(
            engine_build_check(Some(bad), Some("nvenc")).state,
            CheckState::Fail
        );
        let good = "[x]: Info: config: 'encoder' = nvenc\n[x]: Info: Found H.264 encoder: h264_nvenc [nvenc]";
        for api in [None, Some(""), Some("nvenc")] {
            let c = engine_build_check(Some(good), api);
            assert_eq!(
                (c.state, c.detail.as_str()),
                (CheckState::Ok, "NVENC with CUDA")
            );
        }
        let legacy = "[x]: Info: config: 'encoder' = nvenc_legacy\n\
                      [x]: Info: Trying encoder [nvenc]\n\
                      [x]: Info: Found HEVC encoder: hevc_nvenc [nvenc_legacy]";
        assert_eq!(
            engine_build_check(Some(legacy), None).detail,
            "NVENC with CUDA"
        );
        assert_eq!(
            engine_build_check(Some("hello"), None).state,
            CheckState::Unknown
        );
        assert_eq!(engine_build_check(None, None).state, CheckState::Unknown);
        assert_eq!(
            engine_build_check(None, Some("")).state,
            CheckState::Unknown
        );
        // NVENC's CUDA verdict needs the log.
        assert_eq!(
            engine_build_check(None, Some("nvenc")).state,
            CheckState::Unknown
        );
    }

    /// Upstream logs "Trying encoder [nvenc]" for every probe, so on an AMD or Intel host only
    /// the encoder the engine chose counts.
    #[test]
    fn engine_build_names_the_chosen_encoder() {
        let amd_windows = "[x]: Info: Pyrovision version: 2.0.2 commit: abc\n\
                           [x]: Info: config: 'encoder' = \n\
                           [x]: Info: Trying encoder [nvenc]\n\
                           [x]: Info: Encoder [nvenc] failed\n\
                           [x]: Info: Trying encoder [amdvce_experimental]\n\
                           [x]: Info: Found H.264 encoder: h264_amf [amdvce_experimental]\n\
                           [x]: Info: Found HEVC encoder: hevc_amf [amdvce_experimental]";
        let c = engine_build_check(Some(amd_windows), None);
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(c.detail, "AMD AMF (no CUDA needed)");
        // The API's answer comes first; the log is the fallback.
        let c = engine_build_check(Some(amd_windows), Some("amdvce_experimental"));
        assert_eq!(c.detail, "AMD AMF (no CUDA needed)");
        let nvenc_log =
            "[x]: Info: config: 'a' = b\n[x]: Info: Found HEVC encoder: hevc_nvenc [nvenc]";
        let c = engine_build_check(Some(nvenc_log), Some("amdvce_experimental"));
        assert_eq!(c.detail, "AMD AMF (no CUDA needed)");
        let c = engine_build_check(None, Some("amdvce_experimental"));
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            engine_build_check(None, Some("amdvce_ffmpeg")).detail,
            "AMD AMF (through FFmpeg) (no CUDA needed)"
        );

        let amd_linux = "[x]: Info: config: 'capture' = wlr\n\
                         [x]: Info: Trying encoder [nvenc]\n\
                         [x]: Info: Trying encoder [vaapi]\n\
                         [x]: Info: Found H.264 encoder: h264_vaapi [vaapi]\n\
                         [x]: Info: Found HEVC encoder: hevc_vaapi [vaapi]";
        let c = engine_build_check(Some(amd_linux), None);
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(c.detail, "VA-API (AMD or Intel) (no CUDA needed)");
        // No CUDA path off NVENC, so a CUDA warning (from a failed NVENC probe) doesn't fail it.
        let warned = format!("{amd_linux}\n[x]: Warning: {NO_CUDA_LINE}");
        assert_eq!(
            engine_build_check(Some(&warned), Some("vaapi")).state,
            CheckState::Ok
        );

        // No hardware encoder (0196): the engine's line after the last "Found" line fails it
        let none = format!(
            "[x]: Info: config: 'encoder' = \n[x]: Info: Trying encoder [nvenc]\n\
             [x]: Fatal: {NO_HW_ENCODER_LINE}, and the engine has no software encoder: \
             H.264, HEVC and AV1 streams can't start"
        );
        let c = engine_build_check(Some(&none), Some(""));
        assert_eq!(c.state, CheckState::Fail);
        assert!(
            c.detail.starts_with("No graphics card encoder works"),
            "{}",
            c.detail
        );
        let earlier = format!("{amd_linux}\n{none}");
        assert_eq!(
            engine_build_check(Some(&earlier), None).state,
            CheckState::Fail
        );
        // Capture failed first (headless, the 2026-11-22 smoke's lines): no verdict on the GPU
        let headless = format!(
            "[x]: Error: Unable to initialize capture method\n\
             [x]: Error: Platform failed to initialize\n\
             [x]: Info: Encoder [vaapi] failed\n{none}"
        );
        let c = engine_build_check(Some(&headless), None);
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.starts_with("The engine couldn't capture"),
            "{}",
            c.detail
        );
        // The probe opened no display (0242: the portal still waits for its permission): the
        // engine names the capture, and so does the check, with or without upstream's line
        let no_capture = format!(
            "[x]: Info: Trying encoder [vaapi]\n[x]: Info: Encoder [vaapi] failed\n\
             [x]: Fatal: {NO_CAPTURE_PROBE_LINE}: H.264, HEVC and AV1 streams can't start until it can"
        );
        let c = engine_build_check(Some(&no_capture), None);
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.starts_with("The engine couldn't capture"),
            "{}",
            c.detail
        );
        let later_found = format!("{no_capture}\n{amd_linux}");
        assert_eq!(
            engine_build_check(Some(&later_found), None).state,
            CheckState::Ok
        );
        // A later probe that found one settles it, as does the API naming one
        let later = format!("{none}\n{amd_linux}");
        assert_eq!(engine_build_check(Some(&later), None).state, CheckState::Ok);
        assert_eq!(
            engine_build_check(Some(&none), Some("vaapi")).state,
            CheckState::Ok
        );

        // encoder = nvenc pinned and native NVENC refused (0196): its own message, not "Ok"
        let pinned = format!(
            "[x]: Info: config: 'encoder' = nvenc\n[x]: Info: Trying encoder [nvenc]\n\
             [x]: Error: Native NVENC was explicitly selected; refusing automatic fallback\n\
             [x]: Fatal: {NVENC_PINNED_LINE} on this PC: H.264, HEVC and AV1 streams can't start"
        );
        let c = engine_build_check(Some(&pinned), None);
        assert_eq!(c.state, CheckState::Fail);
        assert!(
            c.detail.starts_with("NVIDIA's encoder is set"),
            "{}",
            c.detail
        );
        // ... unless capture failed first, or a later probe found one
        let headless_pinned = format!("[x]: Error: Unable to initialize capture method\n{pinned}");
        assert_eq!(
            engine_build_check(Some(&headless_pinned), None).state,
            CheckState::Warn
        );
        let fixed = format!("{pinned}\n{amd_linux}");
        assert_eq!(engine_build_check(Some(&fixed), None).state, CheckState::Ok);

        // An AMD encoder pinned on Windows and refused (0198): its own message
        let amd_pinned = format!(
            "[x]: Info: config: 'encoder' = amdvce\n[x]: Info: Trying encoder [amdvce_experimental]\n\
             [x]: Error: An AMD implementation was explicitly selected; refusing automatic fallback to another encoder\n\
             [x]: Fatal: {AMF_PINNED_LINE}amdvce) and doesn't work on this PC: H.264, HEVC and AV1 streams can't start"
        );
        let c = engine_build_check(Some(&amd_pinned), None);
        assert_eq!(c.state, CheckState::Fail);
        assert!(c.detail.starts_with("AMD's encoder is set"), "{}", c.detail);
        let fixed = format!("{amd_pinned}\n{amd_linux}");
        assert_eq!(engine_build_check(Some(&fixed), None).state, CheckState::Ok);

        // A probe that only tried nvenc names no encoder.
        let tried = "[x]: Info: config: 'capture' = wlr\n[x]: Info: Trying encoder [nvenc]";
        let c = engine_build_check(Some(tried), None);
        assert_eq!(
            (c.state, c.detail.as_str()),
            (CheckState::Ok, "No CUDA warning in the log")
        );

        let intel = "[x]: Info: config: 'encoder' = \n\
                     [x]: Info: Trying encoder [nvenc]\n\
                     [x]: Info: Found H.264 encoder: h264_qsv [quicksync]";
        assert_eq!(
            engine_build_check(Some(intel), None).detail,
            "Intel Quick Sync (no CUDA needed)"
        );

        let software = "[x]: Info: config: 'encoder' = \n\
                        [x]: Info: Trying encoder [nvenc]\n\
                        [x]: Info: Found H.264 encoder: libx264 [software]";
        let c = engine_build_check(Some(software), None);
        assert_eq!(c.state, CheckState::Warn);
        assert!(c.detail.starts_with("Software encoding"), "{}", c.detail);
        assert_eq!(
            engine_build_check(None, Some("software")).state,
            CheckState::Warn
        );
        assert_eq!(
            engine_build_check(None, Some("frobnicate")).detail,
            "Encoder frobnicate (no CUDA needed)"
        );
    }

    /// The engine's lines after a failed probe (video.cpp, fail_probe): PyroWave's own result.
    #[test]
    fn no_hardware_encoder_stops_every_device_only_without_pyrowave() {
        let found = "[x]: Info: Found PyroWave encoder [Vulkan] (probe took 235.51 ms)";
        let gone = "[x]: Info: PyroWave is unavailable: no Vulkan device";
        for line in [NO_HW_ENCODER_LINE, NVENC_PINNED_LINE, AMF_PINNED_LINE] {
            let failed = format!("[x]: Info: config: 'encoder' = \n[x]: Fatal: {line}");
            for (log, blocks) in [
                (format!("{failed}\n{found}"), false),
                (format!("{failed}\n{gone}"), true),
                (failed.clone(), true),
                // An earlier probe's PyroWave says nothing about this one
                (format!("{found}\n{failed}\n{gone}"), true),
                (format!("{failed}\n{found}\n{failed}\n{gone}"), true),
                (format!("{failed}\n{gone}\n{failed}\n{found}"), false),
            ] {
                let c = engine_build_check(Some(&log), None);
                assert_eq!((c.state, c.blocks_all), (CheckState::Fail, blocks), "{log}");
            }
        }
    }

    #[test]
    fn blocks_all_and_pending_are_sent_only_when_set() {
        let c = HealthCheck::new("x", "X", CheckState::Fail, "x");
        let json = |c: &HealthCheck| serde_json::to_value(c).unwrap();
        assert!(json(&c).get("blocks_all").is_none() && json(&c).get("pending").is_none());
        assert_eq!(json(&c.clone().with_blocks_all())["blocks_all"], true);
        assert_eq!(json(&c.with_pending())["pending"], true);
    }

    /// The probe's lines as the engine logs them (video.cpp, probe_encoders; main.cpp,
    /// startup_probe): the row is pending until the one that settles it.
    #[test]
    fn encoders_are_pending_until_the_probe_ends() {
        let start = "[x]: Info: Pyrovision Engine version: 2.0.2-pyrovision.9 commit: c7613d7";
        let row = |lines: &[&str]| {
            let c = encoders_check(Some(&format!("{start}\n{}", lines.join("\n"))));
            (c.state, c.blocks_all, c.pending)
        };
        let config = "[x]: Info: config: 'encoder' = nvenc_legacy";
        let trying = "[x]: Info: Trying encoder [nvenc]";
        let creating = "[x]: Info: Creating encoder [hevc_nvenc]";
        let next = "[x]: Error: Couldn't find any working encoder matching [nvenc_legacy]";
        let none = &*format!("[x]: Fatal: {NO_HW_ENCODER_LINE}, and the engine has no software");
        let gone = "[x]: Info: PyroWave is unavailable: no Vulkan device";
        let retry = "[x]: Warning: Startup encoder probe failed; retrying without waiting for \
                     desktop publication (attempt 2/3).";
        let hevc = "[x]: Info: Found HEVC encoder: hevc_vaapi [vaapi]";
        use CheckState::*;
        for (lines, want) in [
            (vec![], (Unknown, false, true)),
            (vec![config], (Unknown, false, true)),
            (vec![config, trying], (Unknown, false, true)),
            (vec![config, trying, creating], (Unknown, false, true)),
            // The other encoders come next, so this failure isn't settled
            (vec![config, trying, creating, next], (Unknown, false, true)),
            (
                vec![config, trying, creating, next, hevc],
                (Ok, false, false),
            ),
            // PyroWave's own probe comes next
            (vec![config, trying, creating, none], (Unknown, false, true)),
            (
                vec![config, trying, creating, none, gone],
                (Fail, true, false),
            ),
            // Windows tries again
            (
                vec![config, trying, creating, none, gone, retry],
                (Unknown, false, true),
            ),
            (
                vec![
                    config, trying, creating, none, gone, retry, trying, none, gone,
                ],
                (Fail, true, false),
            ),
        ] {
            assert_eq!(row(&lines), want, "{lines:?}");
        }
        // A stream that starts later opens an encoder too
        assert!(!row(&[config, trying, creating, hevc, config, creating]).2);
        // The start of the log is gone (it rolled over): nothing says a probe runs
        assert!(!encoders_check(Some(config)).pending);
        assert!(!encoders_check(None).pending);
    }

    /// Every line that ends the probe without an H.264, HEVC or AV1 encoder (video.cpp,
    /// main.cpp, the memory check): one the Host missed would keep the PC on Checking for ever.
    #[test]
    fn each_line_that_ends_the_probe_settles_it() {
        let went_on = format!(
            "[x]: Info: Pyrovision Engine version: 2.0.2-pyrovision.9 commit: c7613d7\n\
             [x]: Info: config: 'encoder' = \n\
             [x]: Info: Trying encoder [nvenc]\n\
             [x]: Info: Creating encoder [hevc_nvenc]\n\
             [x]: Fatal: {NO_HW_ENCODER_LINE}"
        );
        assert!(encoders_check(Some(&went_on)).pending);
        let still_pending: Vec<_> = [
            "Info: Found PyroWave encoder [Vulkan] (probe took 235.51 ms)",
            "Info: PyroWave is unavailable: no Vulkan device",
            "Info: PyroWave is disabled by configuration",
            "Warning: GPU memory check: refusing the PyroWave probe",
            "Error: Failed to probe encoders during startup.",
            "Error: Startup encoder probing reached its terminal retry limit without a \
             successful cache.",
        ]
        .into_iter()
        .filter(|end| encoders_check(Some(&format!("{went_on}\n[x]: {end}"))).pending)
        .collect();
        assert!(still_pending.is_empty(), "{still_pending:?}");
    }

    /// Windows without a usable graphics card: the probe's own display fails first, so no encoder
    /// is ever created (video.cpp, make_synthetic_probe_display).
    #[test]
    fn no_usable_graphics_card_stops_every_device() {
        let tried = "[x]: Info: config: 'encoder' = \n\
                     [x]: Info: Trying encoder [nvenc]\n\
                     [x]: Info: Encoder [nvenc] failed\n\
                     [x]: Fatal: Unable to initialize a working video encoder during startup.";
        let gone = "[x]: Info: PyroWave is unavailable: no Vulkan device";
        for line in [NO_HW_ENCODER_LINE, AMF_PINNED_LINE] {
            let c = encoders_check(Some(&format!("{tried}\n[x]: Fatal: {line}\n{gone}")));
            assert_eq!((c.state, c.blocks_all), (CheckState::Fail, true), "{line}");
        }
        // PyroWave passed: devices can stream with it
        let c = encoders_check(Some(&format!(
            "{tried}\n[x]: Fatal: {NO_HW_ENCODER_LINE}\n[x]: Info: Found PyroWave encoder [Vulkan]"
        )));
        assert_eq!((c.state, c.blocks_all), (CheckState::Warn, false));
        // Without the screen the probe says nothing about the card
        for log in [
            format!("{tried}\n[x]: Fatal: {NO_CAPTURE_PROBE_LINE}\n{gone}"),
            format!("[x]: Error: {CAPTURE_INIT_FAILED_LINE}\n{tried}\n[x]: Fatal: {NO_HW_ENCODER_LINE}\n{gone}"),
        ] {
            let c = encoders_check(Some(&log));
            assert_eq!((c.state, c.blocks_all), (CheckState::Unknown, false), "{log}");
        }
    }

    #[test]
    fn encoders() {
        let log = "[x]: Info: config: 'encoder' = nvenc_legacy\n\
                   [x]: Info: Creating encoder [hevc_nvenc]\n\
                   [x]: Info: Found H.264 encoder: h264_nvenc [nvenc_legacy]\n\
                   [x]: Info: Found HEVC encoder: hevc_nvenc [nvenc_legacy]\n\
                   [x]: Info: Found PyroWave encoder [Vulkan] (probe took 235.51 ms)";
        let c = encoders_check(Some(log));
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            c.detail,
            "HEVC (nvenc_legacy), H.264 (nvenc_legacy), PyroWave"
        );
        let h264 = encoders_check(Some("[x]: Found H.264 encoder: h264_nvenc [nvenc]"));
        assert_eq!(h264.state, CheckState::Warn);
        let probing =
            "[x]: Info: config: 'encoder' = nvenc\n[x]: Info: Creating encoder [hevc_nvenc]";
        assert_eq!(encoders_check(Some(probing)).state, CheckState::Unknown);
        for end in [
            "Error: Couldn't find any working encoder matching [nvenc]",
            "Fatal: Unable to initialize a working video encoder during startup.",
            "Fatal: Pyrovision: no hardware video encoder works on this PC, and the engine has \
             no software encoder: H.264, HEVC and AV1 streams can't start",
            "Warning: Startup encoder probe failed; retrying without waiting for desktop \
             publication (attempt 2/3).",
            "Error: Failed to probe encoders during startup.",
        ] {
            let none = format!("{probing}\n[x]: {end}");
            let c = encoders_check(Some(&none));
            assert_eq!((c.state, c.blocks_all), (CheckState::Fail, true), "{end}");
        }
        // No capture, so no encoder was ever created (fedora-workstation VM, 2026-11-30): the
        // probe's failure lines alone are not an encoder Fail; the row points at capture
        let no_capture = "[x]: Info: config: 'capture' = wlr\n\
                          [x]: Error: Unable to initialize capture method\n\
                          [x]: Info: Encoder [software] failed\n\
                          [x]: Fatal: Unable to initialize a working video encoder during startup.\n\
                          [x]: Error: Failed to probe encoders during startup.";
        let c = encoders_check(Some(no_capture));
        assert_eq!(c.state, CheckState::Unknown);
        assert!(c.detail.contains("See Capture backend"), "{}", c.detail);
        assert_eq!(
            encoders_check(Some("[x]: Info: config: 'a' = b")).state,
            CheckState::Unknown
        );
        assert_eq!(encoders_check(None).state, CheckState::Unknown);
    }

    #[test]
    fn encoders_from_the_last_engine_start_only() {
        let before = "Starting Pyrovision Engine (game stream host)...\n\
                      [x]: Info: Pyrovision Engine version: 2.0.2-pyrovision.9 commit: c7613d7\n\
                      [x]: Info: config: 'encoder' = nvenc\n\
                      [x]: Info: Found HEVC encoder: hevc_nvenc [nvenc]\n\
                      [x]: Info: Found PyroWave encoder [Vulkan] (probe took 811.666 ms)";
        // Restarted in the same boot (a driver update): no HEVC this time
        let after = "Starting Pyrovision Engine (game stream host)...\n\
                     [x]: Info: Pyrovision Engine version: 2.0.2-pyrovision.10 commit: 05bdb58\n\
                     [x]: Info: config: 'encoder' = nvenc\n\
                     [x]: Info: Creating encoder [hevc_nvenc]\n\
                     [x]: Info: Found H.264 encoder: h264_nvenc [nvenc]";
        let c = encoders_check(Some(&format!("{before}\n{after}")));
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.starts_with("H.264 (nvenc). No HEVC"),
            "{}",
            c.detail
        );
        // The config lines the engine logs again before each stream don't cut the probe off
        let streamed =
            format!("{before}\n[x]: Info: config: 'encoder' = nvenc\n[x]: Info: CLIENT CONNECTED");
        let c = encoders_check(Some(&streamed));
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(c.detail, "HEVC (nvenc), PyroWave");

        // A CUDA build replacing one without: the old run's warning no longer counts
        let no_cuda =
            format!("{before}\n[x]: Warning: {NO_CUDA_LINE}. Reverting back to GPU -> RAM -> GPU");
        assert_eq!(
            engine_build_check(Some(&no_cuda), None).state,
            CheckState::Fail
        );
        let replaced = format!("{no_cuda}\n{after}");
        assert_eq!(
            engine_build_check(Some(&replaced), None).state,
            CheckState::Ok
        );
    }

    #[test]
    fn priority() {
        let warned = "[x]: Info: CLIENT CONNECTED\n\
                      [x]: Warning: Cannot raise thread priority to nice -15 because CAP_SYS_NICE is not permitted";
        assert_eq!(priority_check(Some(warned)).state, CheckState::Warn);
        // a later stream without the warning (rtkit installed meanwhile) is fine
        let fixed =
            format!("{warned}\n[x]: Info: CLIENT DISCONNECTED\n[x]: Info: CLIENT CONNECTED");
        assert_eq!(priority_check(Some(&fixed)).state, CheckState::Ok);
        assert_eq!(
            priority_check(Some("[x]: Info: config: 'a' = b")).state,
            CheckState::Unknown
        );
    }

    #[test]
    fn outputs() {
        let asleep = "[x]: Info: [wayland] Name: DP-2\n\
                      [x]: Warning: [wlgrab] Output DP-1 has no mode (0x0); waiting for it (3 refusals so far)";
        let c = outputs_check(Some(asleep));
        assert_eq!(c.state, CheckState::Warn);
        assert!(c.detail.contains("DP-1"), "{}", c.detail);
        let woke = format!("{asleep}\n[x]: Info: [wlgrab] Selected monitor [] for streaming");
        assert_eq!(outputs_check(Some(&woke)).state, CheckState::Ok);
        assert_eq!(
            outputs_check(Some("[x]: Info: started")).state,
            CheckState::Unknown
        );
    }

    #[test]
    fn capture() {
        use LinuxDesktop::*;
        let hypr = Some(Wlroots);
        assert_eq!(capture_check(Some("wlr"), hypr, None).state, CheckState::Ok);
        let kms = capture_check(Some("kms"), hypr, None);
        assert_eq!(kms.state, CheckState::Fail);
        assert_eq!(
            kms.fix.unwrap().label,
            "Set capture = wlr and restart the engine"
        );
        // Windows
        assert_eq!(capture_check(None, None, None).state, CheckState::Ok);
        assert_eq!(capture_fix_value(None), "wlr");
        assert_eq!(capture_fix_value(hypr), "wlr");
        assert_eq!(capture_fix_value(Some(Gnome)), "");
        assert_eq!(capture_fix_value(Some(Kde)), "");
    }

    /// The engine log's lines for one start (`misc.cpp`, patch 0230).
    fn engine_start(config: Option<&str>, lines: &[&str]) -> String {
        let mut log = "[x]: Info: Pyrovision version: 0.2.4 commit: abc\n".to_string();
        if let Some(c) = config {
            log.push_str(&format!("[x]: Info: config: 'capture' = {c}\n"));
        }
        for l in lines {
            log.push_str(&format!("[x]: {l}\n"));
        }
        log
    }

    #[test]
    fn capture_per_desktop() {
        use LinuxDesktop::*;
        let ok = |c: Option<&str>, d, log: &str| {
            let r = capture_check(c, Some(d), Some(log));
            assert_eq!(r.state, CheckState::Ok, "{c:?} {d:?}: {}", r.detail);
            assert!(r.fix.is_none());
            r.detail
        };
        let portal = "Info: Screencasting with XDG portal";
        let kwin = "Info: Screencasting with KWin ScreenCast";
        let wlr = "Info: Screencasting with Wayland's protocol";
        // No capture line: no "often KMS" Warn on any desktop, before or after a probe
        for d in [Wlroots, Gnome, Kde, X11, Gamescope, Other] {
            assert_eq!(
                ok(None, d, &engine_start(None, &[])),
                "Chosen by the engine"
            );
            assert_eq!(capture_check(Some(""), Some(d), None).state, CheckState::Ok);
        }
        assert!(ok(None, Gnome, &engine_start(None, &[portal])).contains("portal"));
        assert!(ok(None, Kde, &engine_start(None, &[kwin])).contains("kwin"));
        assert!(ok(None, Wlroots, &engine_start(None, &[wlr])).contains("wlr"));
        // Set to the desktop's own method
        ok(
            Some("portal"),
            Gnome,
            &engine_start(Some("portal"), &[portal]),
        );
        ok(Some("kwin"), Kde, &engine_start(Some("kwin"), &[kwin]));
        ok(Some("x11"), X11, &engine_start(Some("x11"), &[]));
        // A desktop the Host doesn't know (Hyprland over ssh without its socket folder):
        // judged as wlroots, as before GNOME and KDE support (P1.10 review M1)
        let r = capture_check(
            Some("kms"),
            Some(Other),
            Some(&engine_start(Some("kms"), &[])),
        );
        assert_eq!((r.state, r.blocks_all), (CheckState::Fail, false));
        assert_eq!(
            r.fix.unwrap().label,
            "Set capture = wlr and restart the engine"
        );
        let picked_kms = engine_start(None, &["Info: Screencasting with KMS"]);
        assert_eq!(
            capture_check(None, Some(Other), Some(&picked_kms)).state,
            CheckState::Warn
        );
        assert_eq!(capture_fix_value(Some(Other)), "wlr");
        // Gamescope keeps the user's choice
        ok(Some("wlr"), Gamescope, &engine_start(Some("wlr"), &[]));
        // wlr outside wlroots: a Warn whose fix lets the engine choose, never a Fail
        for (d, own) in [(Gnome, "portal"), (Kde, "kwin"), (X11, "x11")] {
            let r = capture_check(Some("wlr"), Some(d), None);
            assert_eq!(r.state, CheckState::Warn, "{d:?}");
            assert!(r.detail.contains(own), "{}", r.detail);
            assert_eq!(r.fix.unwrap().label, "Let the engine choose and restart it");
        }
        // Portal on KDE works but asks: a Warn too
        assert_eq!(
            capture_check(Some("portal"), Some(Kde), None).state,
            CheckState::Warn
        );
        // Hyprland: the engine picked something slower than wlr by itself
        let r = capture_check(
            None,
            Some(Wlroots),
            Some(&engine_start(None, &["Info: Screencasting with KMS"])),
        );
        assert_eq!(r.state, CheckState::Warn);
        assert!(r.detail.contains("kms"), "{}", r.detail);
        assert_eq!(
            r.fix.unwrap().label,
            "Set capture = wlr and restart the engine"
        );
    }

    #[test]
    fn capture_after_the_engine_fell_back() {
        use LinuxDesktop::*;
        let fell_back = "Warning: Configured capture method [wlr] is not available; selecting \
                         a capture method automatically";
        // GNOME with an old capture = wlr (0230): it works through the portal, but not Ok
        let log = engine_start(
            Some("wlr"),
            &[
                "Error: [wlgrab] Missing Wayland wire for wlr-export-dmabuf",
                fell_back,
                "Info: Screencasting with XDG portal",
            ],
        );
        let r = capture_check(Some("wlr"), Some(Gnome), Some(&log));
        assert_eq!(r.state, CheckState::Warn);
        assert!(
            r.detail.contains("capture = wlr didn't work"),
            "{}",
            r.detail
        );
        assert!(r.detail.contains("portal"), "{}", r.detail);
        assert_eq!(r.fix.unwrap().label, "Let the engine choose and restart it");
        // Nothing else worked either (a VM's GNOME, 2026-11-30): said so, not "nothing so far"
        let none = engine_start(
            Some("wlr"),
            &[fell_back, "Error: Unable to initialize capture method"],
        );
        let r = capture_check(Some("wlr"), Some(Gnome), Some(&none));
        assert_eq!(r.state, CheckState::Warn);
        assert!(r.detail.contains("found no other way"), "{}", r.detail);
        assert_eq!(r.fix.unwrap().label, "Let the engine choose and restart it");
        // Hyprland: wlr itself missing at start (no Wayland yet): never Ok either
        let log = engine_start(Some("wlr"), &[fell_back, "Info: Screencasting with KMS"]);
        let r = capture_check(Some("wlr"), Some(Wlroots), Some(&log));
        assert_eq!(r.state, CheckState::Warn);
        assert_eq!(
            r.fix.unwrap().label,
            "Set capture = wlr and restart the engine"
        );
        // A later start without the fallback settles it
        let later = format!(
            "{log}{}",
            engine_start(
                Some("wlr"),
                &["Info: Screencasting with Wayland's protocol"]
            )
        );
        assert_eq!(
            capture_check(Some("wlr"), Some(Wlroots), Some(&later)).state,
            CheckState::Ok
        );
        // Another method's fallback line doesn't count against this one
        let other = engine_start(
            Some("portal"),
            &[
                &fell_back.replace("[wlr]", "[kms]"),
                "Info: Screencasting with XDG portal",
            ],
        );
        assert_eq!(
            capture_check(Some("portal"), Some(Gnome), Some(&other)).state,
            CheckState::Ok
        );
    }

    #[test]
    fn capture_that_found_nothing() {
        use LinuxDesktop::*;
        let failed = engine_start(None, &["Error: Unable to initialize capture method"]);
        for d in [Wlroots, Gnome, Kde, Other] {
            let r = capture_check(None, Some(d), Some(&failed));
            assert_eq!(r.state, CheckState::Warn, "{d:?}");
            assert!(r.fix.is_some());
        }
        // With no line to change, GNOME's and KDE's fix only restarts the engine
        for (d, label) in [
            (Gnome, "Restart the engine"),
            (Kde, "Restart the engine"),
            (Wlroots, "Set capture = wlr and restart the engine"),
        ] {
            let r = capture_check(None, Some(d), Some(&failed));
            assert_eq!(r.fix.unwrap().label, label, "{d:?}");
        }
        // A capture after it (a later stream) settles it
        let then = format!("{failed}[x]: Info: Screencasting with XDG portal\n");
        assert_eq!(
            capture_check(None, Some(Gnome), Some(&then)).state,
            CheckState::Ok
        );
    }

    #[test]
    fn monitor_to_tick_names_it_as_gnome_does() {
        let m = |c: &str, n: &str, x: i32| (c.to_string(), n.to_string(), x, 0);
        let one = [m("DP-1", "Dell 27\"", 0)];
        assert_eq!(monitor_to_tick("DP-1", &one).unwrap(), "“Dell 27\"”");
        assert_eq!(monitor_to_tick("DP-2", &one), None);
        let two = [m("DP-1", "LG 32\"", 0), m("HDMI-A-1", "Dell 27\"", 2560)];
        assert_eq!(monitor_to_tick("HDMI-A-1", &two).unwrap(), "“Dell 27\"”");
        // GNOME's name for a monitor with no model name, "<vendor> <size>"": the inch mark
        // and the closing quote must not read as two quote marks (P1.12 B6)
        let vm = [m("Virtual-1", "Red Hat, Inc. 15\"", 0)];
        let named = monitor_to_tick("Virtual-1", &vm).unwrap();
        assert_eq!(named, "“Red Hat, Inc. 15\"”");
        assert!(!named.contains("\"\""), "{named}");
        // Twins (same make and model): where it is tells them apart
        let twins = [
            m("Virtual-2", "Red Hat, Inc. 15\"", 1280),
            m("Virtual-1", "Red Hat, Inc. 15\"", 0),
        ];
        assert_eq!(
            monitor_to_tick("Virtual-2", &twins).unwrap(),
            "“Red Hat, Inc. 15\"” (the one on the right)"
        );
        assert_eq!(
            monitor_to_tick("Virtual-1", &twins).unwrap(),
            "“Red Hat, Inc. 15\"” (the one on the left)"
        );
        let three = [m("A", "X", 0), m("B", "X", 100), m("C", "X", 200)];
        assert_eq!(
            monitor_to_tick("B", &three).unwrap(),
            "“X” (number 2 from the left)"
        );
        // Stacked twins (same left edge): top to bottom
        let at = |c: &str, x: i32, y: i32| (c.to_string(), "X".to_string(), x, y);
        let stacked = [at("B", 0, 1080), at("A", 0, 0)];
        assert_eq!(monitor_to_tick("A", &stacked).unwrap(), "“X” (the top one)");
        assert_eq!(
            monitor_to_tick("B", &stacked).unwrap(),
            "“X” (the bottom one)"
        );
        let column = [at("A", 0, 0), at("B", 0, 1080), at("C", 0, 2160)];
        assert_eq!(
            monitor_to_tick("B", &column).unwrap(),
            "“X” (number 2 from the top)"
        );
        // Side by side at different heights: still left to right
        let offset = [at("A", 0, 300), at("B", 1920, 0)];
        assert_eq!(
            monitor_to_tick("A", &offset).unwrap(),
            "“X” (the one on the left)"
        );
    }

    #[test]
    fn screen_share_on_gnome() {
        use LinuxDesktop::*;
        let start = "[2026-12-01 10:00:00]: Info: Pyrovision version: 2.0.2 commit: abc\n";
        let line = |l: &str| format!("[2026-12-01 10:00:01]: Warning: {l}\n");
        let ask = line("[portalgrab] No saved portal permission: asking for it in the background (the screen-sharing dialog); the engine restarts once it is granted");
        let ask_again = line("[portalgrab] The saved portal permission was not restored: asking for it again in the background (the screen-sharing dialog); the engine restarts once it is granted");
        let no_answer = line("[portalgrab] No answer from the portal for /org/freedesktop/portal/desktop/request/1_2/x in 10 s");
        let granted = line("[portalgrab] Portal permission granted; restarting to capture with it");
        let refused = line("[portalgrab] Portal permission was not granted; portal capture stays off until the engine restarts");
        let captured = line("Screencasting with XDG portal");
        let new = ScreenShare {
            token_saved: false,
            monitor: Some("“Dell 27\"”".into()),
            several: false,
            chosen: None,
        };
        let saved = ScreenShare {
            token_saved: true,
            ..new.clone()
        };

        // GNOME only, and only while the engine captures through the portal
        for d in [None, Some(Kde), Some(Wlroots), Some(X11), Some(Other)] {
            assert!(screen_share_check(d, None, None, &new).is_none(), "{d:?}");
        }
        assert!(screen_share_check(Some(Gnome), Some("kms"), None, &new).is_none());
        assert!(screen_share_check(Some(Gnome), Some("portal"), None, &new).is_some());
        assert!(screen_share_check(Some(Gnome), Some(" "), None, &new).is_some());

        // A new user: one click, and the monitor to tick by its name in GNOME's window
        let c = screen_share_check(Some(Gnome), None, None, &new).unwrap();
        assert_eq!(c.state, CheckState::Warn);
        assert_eq!(c.fix.as_ref().unwrap().label, "Allow screen sharing");
        assert!(
            c.detail.contains("tick “Dell 27\"” and click Share"),
            "{}",
            c.detail
        );
        // Several monitors and none chosen: tick one
        let several = ScreenShare {
            monitor: None,
            several: true,
            ..new.clone()
        };
        let c = screen_share_check(Some(Gnome), None, None, &several).unwrap();
        assert!(
            c.detail.contains("tick the one monitor devices should see"),
            "{}",
            c.detail
        );

        // GNOME's window is up now: first ask, then a lost permission (a token on disk)
        for asking in [&ask, &ask_again, &no_answer] {
            let log = format!("{start}{asking}");
            let c = screen_share_check(Some(Gnome), None, Some(&log), &new).unwrap();
            assert_eq!(c.state, CheckState::Warn);
            assert_eq!(c.fix.as_ref().unwrap().label, "Ask again");
            assert!(
                c.detail.starts_with("At this PC, GNOME's window asks"),
                "{}",
                c.detail
            );
            let c = screen_share_check(Some(Gnome), None, Some(&log), &saved).unwrap();
            assert!(
                c.detail.contains("GNOME asks again after a monitor change"),
                "{}",
                c.detail
            );
            assert!(c.detail.contains("tick “Dell 27\"”"), "{}", c.detail);
            // GNOME may draw its window behind the Host's (P1.12 B8): say so at the first ask
            let c = screen_share_check(Some(Gnome), None, Some(&log), &new).unwrap();
            assert!(
                c.detail.contains("Minimize Pyrovision Host if it's behind"),
                "{}",
                c.detail
            );
        }
        // Cancel or a closed window
        let log = format!("{start}{ask}{refused}");
        let c = screen_share_check(Some(Gnome), None, Some(&log), &saved).unwrap();
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.starts_with("Screen sharing was refused"),
            "{}",
            c.detail
        );
        assert_eq!(c.fix.as_ref().unwrap().label, "Allow screen sharing");

        // Allowed, and the lock note
        for log in [
            format!("{start}{ask}{granted}"),
            format!("{start}{captured}"),
            String::new(),
        ] {
            let c = screen_share_check(Some(Gnome), None, Some(&log), &saved).unwrap();
            assert_eq!(c.state, CheckState::Ok, "{log}");
            assert!(c.fix.is_none());
            let several = ScreenShare {
                several: true,
                ..saved.clone()
            };
            let c = screen_share_check(Some(Gnome), None, Some(&log), &several).unwrap();
            assert_eq!(c.state, CheckState::Ok);
            let fix = c.fix.unwrap();
            assert_eq!(fix.label, "Ask again");
            assert!(fix.confirm.unwrap().contains("tick “Dell 27\"”"));
            assert!(
                c.detail.contains("Locking this PC ends a stream"),
                "{}",
                c.detail
            );
        }
        // Only the last engine run counts: an old ask is over
        let log = format!("{start}{ask}{start}{captured}");
        let c = screen_share_check(Some(Gnome), None, Some(&log), &saved).unwrap();
        assert_eq!(c.state, CheckState::Ok);
        // A refusal from an earlier run, then a new ask in this one: asking
        let log = format!("{start}{refused}{start}{ask_again}");
        let c = screen_share_check(Some(Gnome), None, Some(&log), &saved).unwrap();
        assert_eq!(c.fix.as_ref().unwrap().label, "Ask again");

        // A monitor chosen in Settings › Streaming that GNOME doesn't share (another one was
        // ticked in its window): Warn until it is asked again and the right one ticked
        let found = |c: &str| {
            format!("[2026-12-01 10:00:02]: Info: [portalgrab] Found stream for display id/name: '{c}' position: 0x0 resolution: 1280x800\n")
        };
        let picked = |c: &str| ScreenShare {
            several: true,
            chosen: Some(c.into()),
            ..saved.clone()
        };
        let left = found("Virtual-1");
        let log = format!("{start}{ask}{granted}{start}{left}{captured}");
        let c = screen_share_check(Some(Gnome), None, Some(&log), &picked("Virtual-2")).unwrap();
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail
                .starts_with("GNOME doesn't share the monitor chosen"),
            "{}",
            c.detail
        );
        assert!(c.detail.contains("tick “Dell 27\"”"), "{}", c.detail);
        let fix = c.fix.unwrap();
        assert_eq!(fix.label, "Ask again");
        assert!(fix.confirm.unwrap().contains("GNOME's window opens"));
        // The shared one, one of several shared, or nothing listed in this run: as before
        let both = format!("{start}{left}{}", found("Virtual-2"));
        let old = format!("{start}{left}{start}{captured}");
        for (log, c) in [
            (&log, "Virtual-1"),
            (&both, "Virtual-2"),
            (&old, "Virtual-2"),
        ] {
            let r = screen_share_check(Some(Gnome), None, Some(log), &picked(c)).unwrap();
            assert_eq!(r.state, CheckState::Ok, "{c} {log}");
        }
        // Twin monitors (P1.9): each listing names the first one twice, so Ask again can't
        // keep the second; the Warn says so. A listing repeated in the run is not twins
        let twin = |n: usize| format!("{left}{left}x\n").repeat(n);
        let log = format!("{start}{ask}{granted}{start}{}{captured}", twin(2));
        let c = screen_share_check(Some(Gnome), None, Some(&log), &picked("Virtual-2")).unwrap();
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.contains("can't tell same-model monitors apart"),
            "{}",
            c.detail
        );
        assert!(c.detail.contains("Ask again each time"), "{}", c.detail);
        assert!(c.detail.contains("tick “Dell 27\"”"), "{}", c.detail);
        assert_eq!(c.fix.unwrap().label, "Ask again");
        let again = format!("{start}{left}x\n{left}x\n{left}{captured}");
        let c = screen_share_check(Some(Gnome), None, Some(&again), &picked("Virtual-2")).unwrap();
        assert!(
            c.detail
                .starts_with("GNOME doesn't share the monitor chosen"),
            "{}",
            c.detail
        );
        // Asking or refused says so first
        let log = format!("{start}{left}{ask_again}");
        let c = screen_share_check(Some(Gnome), None, Some(&log), &picked("Virtual-2")).unwrap();
        assert!(c.detail.contains("GNOME asks again"), "{}", c.detail);
    }

    fn chip(card: &str, pci: &str, render: &str, name: Option<&str>) -> crate::gpu::Gpu {
        crate::gpu::Gpu {
            card: card.into(),
            pci: Some(pci.into()),
            vendor: Some("0x1002".into()),
            device: None,
            driver: Some("amdgpu".into()),
            boot_vga: Some(card == "card1"),
            render_node: Some(format!("/dev/dri/{render}")),
            outputs: vec![],
            name: name.map(str::to_string),
        }
    }

    fn with_outputs(mut g: crate::gpu::Gpu, list: &[&str]) -> crate::gpu::Gpu {
        g.outputs = list.iter().map(|o| o.to_string()).collect();
        g
    }

    /// The iGPU probed first (card0, renderD128); the RX 7900 XT is card1, the boot display
    /// and the desktop's, with the monitors (PLAN case A)
    fn two_amd() -> Vec<crate::gpu::Gpu> {
        vec![
            chip(
                "card0",
                "0000:7c:00.0",
                "renderD128",
                Some("AMD Raphael [Radeon 610M]"),
            ),
            with_outputs(
                chip(
                    "card1",
                    "0000:03:00.0",
                    "renderD129",
                    Some("AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]"),
                ),
                &["DP-1", "DP-2"],
            ),
        ]
    }

    /// PLAN case C: the BIOS made the iGPU the boot display, the monitors are on the card
    fn case_c() -> Vec<crate::gpu::Gpu> {
        let mut gpus = two_amd();
        gpus[0].boot_vga = Some(true);
        gpus[1].boot_vga = Some(false);
        gpus
    }

    const CARD: &str = "AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]";
    const IGPU: &str = "AMD Raphael [Radeon 610M]";

    #[test]
    fn render_device_lines() {
        // Engine patch 0200's describe(), verbatim from its test_render_device expectations
        let full = "[2026-11-23 12:00:00.000]: Info: render device: /dev/dri/renderD128 \
                    (0000:03:00.0, 1002:7550; reason: compositor main device)";
        assert_eq!(
            render_device_in_log(full),
            Some(RenderDevice {
                node: "/dev/dri/renderD128".into(),
                pci: Some("0000:03:00.0".into()),
                ids: Some("1002:7550".into()),
                name: None,
                reason: Some("compositor main device".into()),
            })
        );
        // describe()'s other shapes: no ids, no address, neither
        let no_ids = render_device_in_log(
            "render device: /dev/dri/renderD129 (0000:03:00.0; reason: output DP-1)",
        )
        .unwrap();
        assert_eq!(no_ids.pci.as_deref(), Some("0000:03:00.0"));
        assert_eq!((no_ids.ids, no_ids.name), (None, None));
        assert_eq!(no_ids.reason.as_deref(), Some("output DP-1"));
        let no_pci = render_device_in_log(
            "render device: /dev/dri/renderD129 (1002:7550; reason: boot display, no connected \
             output)",
        )
        .unwrap();
        assert_eq!(no_pci.pci, None);
        assert_eq!(no_pci.ids.as_deref(), Some("1002:7550"));
        assert_eq!(no_pci.name, None);
        assert_eq!(
            no_pci.reason.as_deref(),
            Some("boot display, no connected output")
        );
        let neither = render_device_in_log(
            "render device: /dev/dri/renderD129 (reason: compositor main device)",
        )
        .unwrap();
        assert_eq!((neither.pci, neither.ids, neither.name), (None, None, None));
        assert_eq!(neither.reason.as_deref(), Some("compositor main device"));
        // A name with its own parentheses and commas, a short address, no reason
        let odd = render_device_in_log(
            "Info: render device: /dev/dri/renderD128 (03:00.0, Advanced Micro Devices, Inc. \
             (rev c0))",
        )
        .unwrap();
        assert_eq!(odd.pci.as_deref(), Some("0000:03:00.0"));
        assert_eq!(
            odd.name.as_deref(),
            Some("Advanced Micro Devices, Inc. (rev c0)")
        );
        assert_eq!((odd.ids, odd.reason), (None, None));
        // Only the node; a by-path link
        let bare = render_device_in_log("render device: /dev/dri/renderD128").unwrap();
        assert_eq!((bare.pci, bare.name, bare.reason), (None, None, None));
        let linked = render_device_in_log(
            "render device: /dev/dri/by-path/pci-0000:03:00.0-render (reason: adapter_name)",
        )
        .unwrap();
        assert_eq!(linked.node, "/dev/dri/by-path/pci-0000:03:00.0-render");
        assert_eq!(linked.reason.as_deref(), Some("adapter_name"));
        assert_eq!((linked.pci, linked.name), (None, None));
        // The last line of the last run counts; no line, or not a path: none
        let two = format!("{full}\nInfo: render device: /dev/dri/renderD129");
        assert_eq!(
            render_device_in_log(&two).unwrap().node,
            "/dev/dri/renderD129"
        );
        assert_eq!(
            render_device_in_log("Info: Found HEVC encoder: x [vaapi]"),
            None
        );
        assert_eq!(render_device_in_log("render device: unknown"), None);
        // Engine patch 0204's advice names the line in quotes: never read as the line itself
        let advice = format!(
            "{full}\nWarning: the engine could not capture on the compositor's GPU (see the \
             \"render device:\" line); set adapter_name to /dev/dri/by-path/pci-0000:0e:00.0-render"
        );
        assert_eq!(
            render_device_in_log(&advice).unwrap().node,
            "/dev/dri/renderD128"
        );
        // A rotated log file (engine patch 0206 logs the line at every choice): no start
        // banner, the line still counts
        let rotated = "Info: Found HEVC encoder: x [vaapi]\nInfo: render device: \
                       /dev/dri/renderD128 (0000:03:00.0, 1002:7550; reason: compositor main \
                       device)";
        assert_eq!(
            render_device_in_log(rotated).unwrap().pci.as_deref(),
            Some("0000:03:00.0")
        );
        assert_eq!(
            render_device_in_log("render device: none (this PC has no DRM render node)"),
            None
        );
    }

    #[test]
    fn gpu_names_the_encoding_chip() {
        let gpus = two_amd();
        assert_eq!(gpu_check(None, &gpus, Some(1)).state, CheckState::Unknown);
        // An engine without the line (before the render-device patch): unknown, no guess
        let old = gpu_check(
            Some("[x]: Info: Found HEVC encoder: x [vaapi]"),
            &gpus,
            Some(1),
        );
        assert_eq!(old.state, CheckState::Unknown);
        assert_eq!(
            old.detail,
            "The engine's log doesn't name its graphics chip."
        );

        // 0200's line gives ids, not a name: the name comes from the chip (pci.ids)
        let same = "[x]: Info: render device: /dev/dri/renderD129 (0000:03:00.0, 1002:7550; \
                    reason: compositor main device)";
        let c = gpu_check(Some(same), &gpus, Some(1));
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            c.detail,
            format!("Encoding on {CARD} (/dev/dri/renderD129)")
        );
        assert_eq!(c.reason.as_deref(), Some("reason: compositor main device"));
        // No chip found for it: the ids, not a blank
        let c = gpu_check(Some(same), &[], None);
        assert_eq!(c.detail, "Encoding on 1002:7550 (/dev/dri/renderD129)");
        // Desktop unknown: no warning either way
        let c = gpu_check(Some("render device: /dev/dri/renderD128"), &gpus, None);
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            c.detail,
            format!("Encoding on {IGPU} (/dev/dri/renderD128)")
        );

        // An NVIDIA card beside an AMD iGPU
        let mut nvidia = two_amd();
        nvidia[1].pci = Some("0000:01:00.0".into());
        nvidia[1].vendor = Some("0x10de".into());
        nvidia[1].driver = Some("nvidia".into());
        nvidia[1].name = Some("NVIDIA AD102 [GeForce RTX 4090]".into());
        let line = "render device: /dev/dri/renderD129 (0000:01:00.0, 10de:2684; reason: output \
                    DP-1)";
        let c = gpu_check(Some(line), &nvidia, Some(1));
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            c.detail,
            "Encoding on NVIDIA AD102 [GeForce RTX 4090] (/dev/dri/renderD129)"
        );
    }

    #[test]
    fn gpu_without_a_render_node() {
        let none = "render device: none (this PC has no DRM render node)";
        let c = gpu_check(Some(none), &[], None);
        assert_eq!(c.state, CheckState::Warn);
        assert_eq!(c.detail, "No graphics chip for encoding was found.");
        // Only the last line counts
        let later = format!("{none}\nrender device: /dev/dri/renderD128 (0000:7c:00.0, 1002:164e; reason: output DP-1)");
        assert_eq!(gpu_check(Some(&later), &[], None).state, CheckState::Ok);
        let earlier = format!("render device: /dev/dri/renderD128\n{none}");
        assert_eq!(
            gpu_check(Some(&earlier), &[], None).detail,
            "No graphics chip for encoding was found."
        );
    }

    #[test]
    fn gpu_warns_when_the_desktop_draws_on_another_chip() {
        let gpus = two_amd();
        // A bare node, matched to the iGPU through its render node; the monitors on the card
        let c = gpu_check(Some("render device: /dev/dri/renderD128"), &gpus, Some(1));
        assert_eq!(c.state, CheckState::Warn);
        assert_eq!(
            c.detail,
            format!(
                "Encoding on {IGPU} (/dev/dri/renderD128), but the desktop draws on {CARD}. \
                 Point adapter_name in engine.conf at /dev/dri/by-path/pci-0000:03:00.0-render, \
                 then restart the engine."
            )
        );
        // Pinned by hand: the fix names the setting
        let pinned = "render device: /dev/dri/by-path/pci-0000:7c:00.0-render (0000:7c:00.0, \
                      1002:164e; reason: adapter_name)";
        let c = gpu_check(Some(pinned), &gpus, Some(1));
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.ends_with(
                "Point adapter_name in engine.conf at \
                 /dev/dri/by-path/pci-0000:03:00.0-render, or remove it."
            ),
            "{}",
            c.detail
        );
        // The same chip by address, though the node names differ: no warning
        let c = gpu_check(
            Some("render device: /dev/dri/by-path/pci-0000:03:00.0-render"),
            &gpus,
            Some(1),
        );
        assert_eq!(c.state, CheckState::Ok);
        assert_eq!(
            c.detail,
            format!("Encoding on {CARD} (/dev/dri/by-path/pci-0000:03:00.0-render)")
        );
        // Monitors on both chips, the engine on the iGPU's: one chip for all of them
        let mut split = two_amd();
        split[0].outputs = vec!["HDMI-A-1".into()];
        let line = "render device: /dev/dri/renderD128 (0000:7c:00.0, 1002:164e; reason: output \
                    HDMI-A-1)";
        let c = gpu_check(Some(line), &split, Some(1));
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail.ends_with(
                "Plug every monitor into one graphics chip, make it the primary display \
                 adapter in the BIOS, then restart the PC."
            ),
            "{}",
            c.detail
        );
        // No chip shows a monitor: never point the engine at one
        let mut dark = two_amd();
        dark[1].outputs.clear();
        let c = gpu_check(Some(pinned), &dark, Some(1));
        assert_eq!(c.state, CheckState::Warn);
        assert!(
            c.detail
                .ends_with("Remove adapter_name from engine.conf, then restart the engine."),
            "{}",
            c.detail
        );
        assert!(!c.detail.contains("by-path/pci-0000:03"), "{}", c.detail);
    }

    #[test]
    fn gpu_trusts_the_engine_when_it_followed_the_compositor() {
        // The Host guesses the iGPU (AQ_DRM_DEVICES only in Hyprland's environment), but the
        // engine followed the compositor onto the card: no warning
        let gpus = two_amd();
        let line = "render device: /dev/dri/renderD129 (0000:03:00.0, 1002:7550; reason: \
                    compositor main device)";
        let c = gpu_check(Some(line), &gpus, Some(0));
        assert_eq!(c.state, CheckState::Ok, "{}", c.detail);
    }

    #[test]
    fn gpu_case_c_names_the_bios_setting() {
        // The iGPU is the boot display, so Hyprland draws on it; the monitors are on the card
        let gpus = case_c();
        let desktop = crate::gpu::hyprland_gpu(&gpus, None);
        assert_eq!(desktop, Some(0));
        let bios = format!(
            "The desktop draws on {IGPU}, but the monitors are on {CARD}. Make {CARD} the \
             primary display adapter in the BIOS, then restart the PC."
        );
        // Pinned to the card: never told to pin the iGPU
        let pinned = "render device: /dev/dri/by-path/pci-0000:03:00.0-render (0000:03:00.0, \
                      1002:7550; reason: adapter_name)";
        // The engine (0200, auto) on the card that drives the streamed output
        let output = "render device: /dev/dri/renderD129 (0000:03:00.0, 1002:7550; reason: \
                      output DP-1)";
        for line in [pinned, output] {
            let c = gpu_check(Some(line), &gpus, desktop);
            assert_eq!(c.state, CheckState::Warn, "{line}");
            assert_eq!(c.detail, bios);
            assert!(!c.detail.contains("pci-0000:7c"), "{}", c.detail);
            assert!(!c.detail.contains("Point adapter_name"), "{}", c.detail);
        }
        // The engine followed the compositor onto the iGPU: both on 2 CUs, still a warning,
        // even when the Host can't guess the desktop
        let followed = "render device: /dev/dri/renderD128 (0000:7c:00.0, 1002:164e; reason: \
                        compositor main device)";
        for guess in [desktop, None] {
            let c = gpu_check(Some(followed), &gpus, guess);
            assert_eq!(c.state, CheckState::Warn);
            assert_eq!(c.detail, bios);
        }
    }
}
