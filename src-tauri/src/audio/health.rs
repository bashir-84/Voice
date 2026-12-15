use std::{sync::{Arc, atomic::{AtomicU8, AtomicU64, Ordering}}, time::Instant};
use tauri::{AppHandle, Emitter};

const START_GRACE_MS: u64 = 2_000;
const STALL_MS: u64 = 2_000;
const QUIET_MS: u64 = 5_000;
const RECOVERY_MS: u64 = 500;

// Control writes are serialized. Callbacks only take atomic snapshots.
pub(super) struct MeetingClock {
    epoch: Instant,
    started: AtomicU64,
    accumulated: AtomicU64,
}

impl MeetingClock {
    pub fn new() -> Self {
        Self { epoch: Instant::now(), started: AtomicU64::new(0), accumulated: AtomicU64::new(0) }
    }

    fn now(&self) -> u64 { self.epoch.elapsed().as_micros() as u64 + 1 }

    pub fn set_paused(&self, paused: bool) {
        if paused {
            let start = self.started.swap(0, Ordering::AcqRel);
            if start != 0 { self.accumulated.fetch_add(self.now() - start, Ordering::AcqRel); }
        } else {
            let _ = self.started.compare_exchange(0, self.now(), Ordering::AcqRel, Ordering::Acquire);
        }
    }

    pub fn paused(&self) -> bool { self.started.load(Ordering::Acquire) == 0 }

    pub fn recorded_ms(&self) -> u64 {
        self.snapshot().map_or_else(|| self.accumulated.load(Ordering::Acquire), |(total, _)| total) / 1000
    }

    fn snapshot(&self) -> Option<(u64, u64)> {
        let start = self.started.load(Ordering::Acquire);
        if start == 0 { return None; }
        let elapsed = self.now().saturating_sub(start);
        let total = self.accumulated.load(Ordering::Acquire) + elapsed;
        (self.started.load(Ordering::Acquire) == start).then_some((total, elapsed))
    }
}

pub(super) struct InputHealth {
    gate: Option<Arc<MeetingClock>>,
    epoch: Instant,
    last_block: AtomicU64,
    level: AtomicU8,
    failed: AtomicU8,
}

impl InputHealth {
    pub fn new() -> Arc<Self> {
        Self::with_gate(None)
    }

    pub fn with_gate(gate: Option<Arc<MeetingClock>>) -> Arc<Self> {
        Arc::new(Self { gate, epoch: Instant::now(), last_block: AtomicU64::new(0),
            level: AtomicU8::new(0), failed: AtomicU8::new(0) })
    }

    fn elapsed(&self) -> u64 { self.epoch.elapsed().as_millis() as u64 }

    pub fn fail(&self) { self.failed.store(1, Ordering::Release); }
    pub fn failed(&self) -> bool { self.failed.load(Ordering::Acquire) != 0 }
}

struct SampleWindow {
    count: usize,
    energy: f64,
    peak: f64,
}

pub(super) struct Meter {
    state: Arc<InputHealth>,
    target: usize,
    window: SampleWindow,
}

impl Meter {
    pub fn new(state: Arc<InputHealth>, rate: u32, channels: usize) -> Self {
        Self { state, target: (rate as usize * channels / 10).max(1),
            window: SampleWindow { count: 0, energy: 0.0, peak: 0.0 } }
    }

    pub fn recording_window(&self, frames: usize, rate: u32) -> Option<(usize, u64)> {
        let Some(clock) = &self.state.gate else { return Some((0, 0)); };
        let (total, elapsed) = clock.snapshot()?;
        let keep = frames.min((elapsed * u64::from(rate) / 1_000_000) as usize);
        let start = total.saturating_sub(keep as u64 * 1_000_000 / u64::from(rate));
        Some((frames - keep, start))
    }

    pub fn observe(&mut self, samples: impl Iterator<Item = f64>) {
        let mut received = false;
        for value in samples {
            received = true;
            let value = if value.is_finite() { value } else { 0.0 };
            self.window.energy += value * value;
            self.window.peak = self.window.peak.max(value.abs());
            self.window.count += 1;
            if self.window.count == self.target {
                let rms = (self.window.energy / self.window.count as f64).sqrt();
                let level = if self.window.peak <= 0.00001 { 1 }
                    else if rms < 0.0003 && self.window.peak < 0.002 { 2 } else { 3 };
                self.state.level.store(level, Ordering::Release);
                self.window = SampleWindow { count: 0, energy: 0.0, peak: 0.0 };
            }
        }
        if received { self.state.last_block.store(self.state.elapsed().max(1), Ordering::Release); }
    }
}

pub(super) struct HealthReporter {
    state: Arc<InputHealth>,
    source: &'static str,
    candidate: u8,
    since: u64,
    published: &'static str,
}

impl HealthReporter {
    pub fn new(state: Arc<InputHealth>, source: &'static str) -> Self {
        Self { state, source, candidate: 0, since: 0, published: "healthy" }
    }

    pub fn suspend(&mut self, app: &AppHandle, session_id: &str) {
        self.since = self.state.elapsed();
        self.state.last_block.store(self.since, Ordering::Release);
        self.candidate = 0;
        if self.published != "healthy" {
            self.published = "healthy";
            let _ = app.emit("audio://health", serde_json::json!({
                "sessionId": session_id, "source": self.source, "code": "healthy", "severity": "none"
            }));
        }
    }

    pub fn poll(&mut self, app: &AppHandle, session_id: &str) {
        let now = self.state.elapsed();
        let last = self.state.last_block.load(Ordering::Acquire);
        let level = self.state.level.load(Ordering::Acquire);
        if self.candidate != level { self.candidate = level; self.since = now; }
        let stable = now.saturating_sub(self.since);
        let code = if self.state.failed() { "disconnected" }
            else if now >= START_GRACE_MS && now.saturating_sub(last) >= STALL_MS { "stalled" }
            else if level == 3 && stable >= RECOVERY_MS { "healthy" }
            else if self.source == "microphone" && stable >= QUIET_MS && level == 1 { "silent" }
            else if self.source == "microphone" && stable >= QUIET_MS && level == 2 { "weak" }
            else { self.published };
        if code == self.published { return; }
        self.published = code;
        let severity = match code { "healthy" => "none", "disconnected" => "error", _ => "warning" };
        let _ = app.emit("audio://health", serde_json::json!({
            "sessionId": session_id, "source": self.source, "code": code, "severity": severity,
        }));
    }
}

