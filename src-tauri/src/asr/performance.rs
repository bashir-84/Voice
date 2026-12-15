use super::{AsrEngine, VocalModeConfig};
use crate::storage::SettingsRepository;
use serde::{Serialize, Deserialize};
use std::sync::Arc;
use tauri::State;

const KEY: &str = "performance_v1";
fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}
fn limit() -> usize { cpus().min(16) }

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Performance {
    mode: String,
    manual: usize,
    threshold: f32,
    seconds: f32,
    stop: bool,
    pub warm: bool,
    pub priority: bool,
}
impl Default for Performance {
    fn default() -> Self {
        Self { mode: "balanced".into(), manual: limit().min(4), threshold: 0.5,
            seconds: 3.0, stop: false, warm: true, priority: true }
    }
}
impl Performance {
    pub fn threads(&self) -> usize {
        match self.mode.as_str() {
            "eco" => cpus().div_ceil(4).min(2),
            "fast" => limit(),
            "manual" => self.manual.clamp(1, limit()),
            _ => limit().min(4),
        }
    }
    fn valid(&self) -> bool {
        matches!(self.mode.as_str(), "eco"|"balanced"|"fast"|"manual")
            && (1..=limit()).contains(&self.manual) && (0.2..=0.8).contains(&self.threshold)
            && (1.0..=10.0).contains(&self.seconds)
    }
    pub fn restore(engine: &AsrEngine, repo: &SettingsRepository) -> Result<(),String> {
        let cfg = repo.get("vocal_mode_config")?.map(|raw| VocalModeConfig::from_persisted_json(&raw)).unwrap_or_default();
        engine.update_vocal_mode_config(cfg);
        let cfg = engine.vocal_mode_config();
        let old = engine.settings();
        let mut p = Self { manual: old.threads.clamp(1,limit()), threshold: cfg.vad_threshold,
            seconds: cfg.silence_timeout, stop: cfg.auto_stop_on_silence, ..Self::default() };
        if !old.auto_threads || old.threads != p.threads() { p.mode = "manual".into(); }
        if let Some(raw) = repo.get(KEY)? {
            if let Ok(mut saved) = serde_json::from_str::<Self>(&raw) {
                saved.manual = saved.manual.clamp(1,limit());
                if saved.valid() { p = saved; }
            }
        }
        *engine.performance.write() = p;
        Ok(())
    }
    pub fn vocal(&self, mut base: VocalModeConfig) -> VocalModeConfig {
        base.vad_threshold = self.threshold;
        base.silence_timeout = self.seconds;
        base.auto_stop_on_silence = self.stop;
        base
    }
}

#[tauri::command]
pub async fn performance_settings(engine: State<'_, Arc<AsrEngine>>, repo: State<'_, Arc<SettingsRepository>>,
    patch: Option<serde_json::Value>, reset: Option<bool>) -> Result<serde_json::Value,String> {
    let engine = Arc::clone(&engine);
    let repo = Arc::clone(&repo);
    tauri::async_runtime::spawn_blocking(move || {
        let mut current = engine.performance.write();
        if reset == Some(true) || patch.is_some() {
            let next = if reset == Some(true) { Performance::default() } else {
                let mut value = serde_json::to_value(&*current).map_err(|e| e.to_string())?;
                let fields = patch.as_ref().and_then(|p| p.as_object()).ok_or("Invalid performance patch")?;
                for (key, v) in fields { value[key.as_str()] = v.clone(); }
                serde_json::from_value(value).map_err(|_| "Invalid performance settings")?
            };
            if !next.valid() { return Err("Invalid performance range".to_string()); }
            if next.warm && (!current.warm || patch.as_ref().is_some_and(|v| v.get("warm").is_some())) {
                engine.model_manager.acquire(current.threads())?;
            }
            repo.set(KEY, &serde_json::to_string(&next).map_err(|e| e.to_string())?)?;
            *current = next;
        }
        Ok(serde_json::json!({"settings": &*current, "max": limit(), "threads": current.threads(),
            "loadFailed": engine.model_manager.load_failed.load(std::sync::atomic::Ordering::Acquire),
            "loaded": engine.model_manager.current_threads()}))
    }).await.map_err(|e| e.to_string())?
}
#[test]
fn profiles_respect_backend_limits_and_reject_bad_settings() {
    let mut p = Performance::default();
    for mode in ["eco", "balanced", "fast", "manual"] {
        p.mode = mode.into();
        assert!(p.valid() && (1..=limit()).contains(&p.threads()));
    }
    p.manual = 0;
    assert!(!p.valid());
    p.manual = 1;
    p.threshold = 0.81;
    assert!(!p.valid());
}
