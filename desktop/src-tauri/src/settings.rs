//! Settings commands: Whisper model inventory/download and Ollama readiness.
//!
//! The Settings screen reads these; nothing here touches meeting content.

use biscotti_ai::ollama::{OllamaClient, OllamaReadiness, DEFAULT_MODEL};
use biscotti_transcription::models::{
    DownloadProgress, HttpDownloadSource, ModelStore, WhisperModel,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::commands::ShellStore;

/// Event carrying download progress to the UI.
pub const PROGRESS_EVENT: &str = "models://progress";

/// One Whisper model row.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelDto {
    pub id: String,
    pub display_name: String,
    pub approx_bytes: u64,
    pub downloaded: bool,
}

/// One locally installed Ollama model.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelDto {
    pub name: String,
    pub size: u64,
    pub display: String,
}

/// The summary settings card's state.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OllamaDto {
    pub server_available: bool,
    pub models: Vec<OllamaModelDto>,
    pub error: Option<String>,
    pub message: String,
    pub selected: String,
}

/// Download progress payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressDto {
    pub id: String,
    pub fraction: f64,
    pub phase: String,
}

/// Builds a model row.
pub fn model_view(model: WhisperModel, downloaded: bool) -> ModelDto {
    ModelDto {
        id: model.id.to_string(),
        display_name: model.display_name.to_string(),
        approx_bytes: model.approx_bytes,
        downloaded,
    }
}

/// Builds the Ollama card from a readiness check.
pub fn ollama_view(readiness: &OllamaReadiness, selected: &str) -> OllamaDto {
    OllamaDto {
        server_available: readiness.server_available,
        models: readiness
            .models
            .iter()
            .map(|model| OllamaModelDto {
                name: model.name.clone(),
                size: model.size,
                display: model.display(),
            })
            .collect(),
        error: readiness.error.clone(),
        message: readiness.describe(Some(selected)),
        selected: selected.to_string(),
    }
}

/// Every supported Whisper model and whether it is on disk.
#[tauri::command]
pub fn list_models(_shell: State<ShellStore>) -> Vec<ModelDto> {
    let store = ModelStore::app_data_default();
    WhisperModel::all()
        .iter()
        .map(|model| model_view(*model, store.is_downloaded(*model)))
        .collect()
}

/// Downloads (or resumes) one Whisper model, emitting progress events.
#[tauri::command]
pub async fn download_model(app: AppHandle, id: String) -> Result<ModelDto, String> {
    let model = WhisperModel::by_id(id.trim()).ok_or_else(|| "Unknown model.".to_string())?;
    let store = ModelStore::app_data_default();
    if store.is_downloaded(model) {
        return Ok(model_view(model, true));
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.ensure_downloaded(
            model,
            &HttpDownloadSource::new(),
            |progress: DownloadProgress| {
                let _ = handle.emit(
                    PROGRESS_EVENT,
                    ProgressDto {
                        id: model.id.to_string(),
                        fraction: progress.fraction,
                        phase: progress.phase,
                    },
                );
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    Ok(model_view(model, true))
}

/// The local Ollama server's readiness for the selected model.
#[tauri::command(async)]
pub fn check_ollama(shell: State<ShellStore>) -> OllamaDto {
    let settings = shell.store.load_settings();
    let selected = settings
        .ollama_model
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let readiness = OllamaClient::new(&selected).check_readiness();
    ollama_view(&readiness, &selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_ai::ollama::LocalSummaryModel;

    #[test]
    fn model_rows_keep_the_catalog_shape() {
        let row = model_view(WhisperModel::SMALL, false);
        assert_eq!(row.id, "small");
        assert!(!row.downloaded);
        assert!(row.display_name.contains("Small"));
        assert_eq!(row.approx_bytes, WhisperModel::SMALL.approx_bytes);
    }

    #[test]
    fn ollama_view_lists_models_and_the_selected_message() {
        let readiness = OllamaReadiness {
            server_available: true,
            models: vec![LocalSummaryModel {
                name: "gemma3:4b".into(),
                size: 3_000_000_000,
            }],
            error: None,
        };
        let view = ollama_view(&readiness, "gemma3:4b");
        assert!(view.server_available);
        assert_eq!(view.models.len(), 1);
        assert_eq!(view.models[0].display, "gemma3:4b (3.0 GB)");
        assert!(view.message.contains("ready"));
        assert_eq!(view.selected, "gemma3:4b");
    }

    #[test]
    fn an_unavailable_server_is_described_not_hidden() {
        let readiness = OllamaReadiness {
            server_available: false,
            models: Vec::new(),
            error: Some("connection refused".into()),
        };
        let view = ollama_view(&readiness, "gemma3:4b");
        assert!(!view.server_available);
        assert!(view.message.contains("unavailable"));
        assert_eq!(view.error.as_deref(), Some("connection refused"));
    }
}
