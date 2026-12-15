use crate::{
    asr::AsrEngine,
    audio::meeting::Meeting,
    commands::offline_audio_file::OfflineJob,
    shortcuts::{manager::ShortcutManager, state_machine::PttState},
};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use tauri::{ipc::Channel, AppHandle, Manager, State};
use tauri_plugin_updater::UpdaterExt;

const RELEASES: &str = "https://github.com/bashir-84/Voice/releases";

#[derive(Default)]
pub struct InstallInProgress(AtomicBool);

#[derive(serde::Serialize)]
pub struct AvailableUpdate {
    version: String,
    notes: Option<String>,
}

#[tauri::command]
pub async fn check_stable_update(app: AppHandle) -> Result<Option<AvailableUpdate>, String> {
    let update = app.updater().map_err(|error| error.to_string())?
        .check().await.map_err(|error| error.to_string())?;
    Ok(update.map(|update| AvailableUpdate { version: update.version, notes: update.body }))
}

fn require_idle(app: &AppHandle) -> Result<(), String> {
    if app.state::<Arc<AsrEngine>>().is_recording()
        || app.state::<Meeting>().active()
        || app.state::<Arc<OfflineJob>>().running.load(Ordering::Acquire)
        || app.state::<Arc<ShortcutManager>>().state() != PttState::Idle
    {
        return Err("Finish and save the current recording or transcription before installing.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn install_stable_update(
    app: AppHandle,
    installing: State<'_, InstallInProgress>,
    version: String,
    progress: Channel<Option<u8>>,
) -> Result<(), String> {
    if app.config().identifier == "com.voiceclip.preview" {
        return Err("The development preview does not install stable updates.".into());
    }
    require_idle(&app)?;
    if installing.0.swap(true, Ordering::AcqRel) {
        return Err("An update is already being downloaded.".into());
    }
    let result = async {
        let update = app.updater().map_err(|error| error.to_string())?
            .check().await.map_err(|error| error.to_string())?
            .filter(|update| update.version == version)
            .ok_or("The available version changed. Check for updates again.")?;
        let mut received = 0u64;
        let bytes = update.download(|chunk, total| {
            received += chunk as u64;
            let percent = total.filter(|size| *size > 0)
                .map(|size| (received.saturating_mul(100) / size).min(100) as u8);
            let _ = progress.send(percent);
        }, || {}).await.map_err(|error| error.to_string())?;
        require_idle(&app)?;
        update.install(bytes).map_err(|error| error.to_string())?;
        Ok(())
    }.await;
    installing.0.store(false, Ordering::Release);
    result
}

#[tauri::command]
pub fn open_voiceclip_releases() -> Result<(), String> {
    std::process::Command::new("explorer.exe").arg(RELEASES).spawn()
        .map(|_| ()).map_err(|error| error.to_string())
}
