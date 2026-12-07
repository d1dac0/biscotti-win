//! The local Ollama client, model listing and readiness checks.
//!
//! Ported from `OllamaModels.cs` and the network half of `OllamaService.cs`.
//! Only `127.0.0.1:11434` is contacted by default; the base URL is
//! configurable for tests but never pointed at the internet by the app.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{AiError, Result};

/// Default local Ollama endpoint.
pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11434";
/// Model used when settings have none.
pub const DEFAULT_MODEL: &str = "gemma3:4b";
/// Timeout for availability checks.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout for one generation (long meetings are slow on local models).
pub const GENERATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// One locally installed summary model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSummaryModel {
    pub name: String,
    pub size: u64,
}

impl LocalSummaryModel {
    /// `name (1.2 GB)` for UI rows.
    pub fn display(&self) -> String {
        format!(
            "{} ({:.1} GB)",
            self.name,
            self.size as f64 / 1_000_000_000.0
        )
    }
}

impl std::fmt::Display for LocalSummaryModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display())
    }
}

/// What the settings UI needs to say about Ollama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaReadiness {
    pub server_available: bool,
    pub models: Vec<LocalSummaryModel>,
    pub error: Option<String>,
}

impl OllamaReadiness {
    pub fn has_model(&self, name: Option<&str>) -> bool {
        let Some(name) = name else { return false };
        self.models
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// One-line status for the selected model.
    pub fn describe(&self, selected: Option<&str>) -> String {
        let selected = selected.unwrap_or(DEFAULT_MODEL);
        if !self.server_available {
            return "Ollama is unavailable. Start Ollama on this PC, then retry. Transcription still works."
                .to_string();
        }
        if self.has_model(Some(selected)) {
            format!("Summaries ready: {selected}. Runs offline on this PC.")
        } else {
            format!(
                "Summary model {selected} is not installed locally. Choose an installed model in Settings. Transcription still works."
            )
        }
    }
}

#[derive(Debug, Deserialize)]
struct TagsResponse {
    models: Option<Vec<TagModel>>,
}

#[derive(Debug, Deserialize)]
struct TagModel {
    name: Option<String>,
    size: Option<u64>,
    details: Option<TagDetails>,
    remote_host: Option<String>,
    remote_model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TagDetails {
    format: Option<String>,
}

#[derive(Debug, Serialize)]
struct GenerateRequest<'a> {
    model: &'a str,
    prompt: &'a str,
    stream: bool,
}

#[derive(Debug, Deserialize)]
struct GenerateResponse {
    response: Option<String>,
}

/// A client for one local Ollama server and model.
#[derive(Debug, Clone)]
pub struct OllamaClient {
    base_url: String,
    model: String,
}

impl OllamaClient {
    /// Client for the default local endpoint and `model`.
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_ENDPOINT.to_string(),
            model: model.into(),
        }
    }

    /// Points the client at another server (tests, non-default ports).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(CHECK_TIMEOUT)
            .redirects(0)
            .build()
    }

    /// Lists the locally usable summary models.
    ///
    /// Cloud/remote models and non-GGUF entries are filtered out, exactly like
    /// the .NET implementation: a summary must run on this PC.
    pub fn list_models(&self) -> Result<Vec<LocalSummaryModel>> {
        let url = format!("{}/api/tags", self.base_url);
        let response = self
            .agent()
            .get(&url)
            .timeout(CHECK_TIMEOUT)
            .call()
            .map_err(|e| AiError::Http(e.to_string()))?;
        let tags: TagsResponse = response
            .into_json()
            .map_err(|e| AiError::Json(e.to_string()))?;
        let models = tags
            .models
            .ok_or_else(|| AiError::Json("Ollama returned an invalid model list.".to_string()))?;
        let mut local: Vec<LocalSummaryModel> = models
            .into_iter()
            .filter(|m| {
                let name = m.name.as_deref().unwrap_or("");
                !name.trim().is_empty()
                    && m.size.unwrap_or(0) > 0
                    && m.details.as_ref().and_then(|d| d.format.as_deref()) == Some("gguf")
                    && m.remote_host.as_deref().unwrap_or("").is_empty()
                    && m.remote_model.as_deref().unwrap_or("").is_empty()
                    && !name.to_ascii_lowercase().contains("cloud")
            })
            .map(|m| LocalSummaryModel {
                name: m.name.unwrap_or_default(),
                size: m.size.unwrap_or(0),
            })
            .collect();
        local.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(local)
    }

    /// Readiness without raising: an unreachable server is reported, not thrown.
    pub fn check_readiness(&self) -> OllamaReadiness {
        match self.list_models() {
            Ok(models) => OllamaReadiness {
                server_available: true,
                models,
                error: None,
            },
            Err(error) => OllamaReadiness {
                server_available: false,
                models: Vec::new(),
                error: Some(error.to_string()),
            },
        }
    }

    /// Whether the server runs and has the selected model.
    pub fn is_available(&self) -> bool {
        self.check_readiness().has_model(Some(&self.model))
    }

    /// Runs one non-streaming generation.
    ///
    /// Checks availability first, like the .NET service, so a missing model is
    /// a clear error instead of an opaque HTTP failure.
    pub fn generate(&self, prompt: &str) -> Result<String> {
        if !self.is_available() {
            return Err(AiError::ModelMissing(self.model.clone()));
        }
        let url = format!("{}/api/generate", self.base_url);
        let body = serde_json::to_string(&GenerateRequest {
            model: &self.model,
            prompt,
            stream: false,
        })
        .map_err(|e| AiError::Json(e.to_string()))?;
        let response = self
            .agent()
            .post(&url)
            .timeout(GENERATE_TIMEOUT)
            .set("Content-Type", "application/json")
            .send_string(&body)
            .map_err(|e| AiError::Http(e.to_string()))?;
        let parsed: GenerateResponse = response
            .into_json()
            .map_err(|e| AiError::Json(e.to_string()))?;
        Ok(parsed.response.unwrap_or_default().trim().to_string())
    }
}

impl crate::summary::LlmBackend for OllamaClient {
    fn generate(&mut self, prompt: &str) -> Result<String> {
        OllamaClient::generate(self, prompt)
    }
}
