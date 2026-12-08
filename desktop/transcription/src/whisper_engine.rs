//! whisper.cpp-backed transcription via `whisper-rs`.
//!
//! This is the Rust counterpart of `WhisperTranscriber.cs`. The model is
//! loaded once; each transcription pass creates a fresh state, so windows can
//! be processed serially without sharing decoder state.

use std::path::Path;

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperError,
};

use crate::engine::{TranscribeOptions, Transcriber};
use crate::error::{Result, TranscriptionError};
use crate::runtime::WhisperRuntime;
use crate::transcript::{TranscriptLine, TranscriptWord};
use crate::wav;

/// Number of worker threads whisper.cpp may use per pass.
pub const DEFAULT_THREADS: usize = 4;

/// A loaded Whisper model.
pub struct WhisperEngine {
    context: WhisperContext,
    threads: usize,
}

impl WhisperEngine {
    /// Loads a GGML model file with whisper.cpp's default device choice.
    pub fn load(model_path: &Path) -> Result<Self> {
        Self::load_with_runtime(model_path, WhisperRuntime::Auto)
    }

    /// Loads a GGML model file for the requested runtime.
    ///
    /// A GPU load that fails retries on the CPU, matching the .NET app's
    /// silent fallback.
    pub fn load_with_runtime(model_path: &Path, runtime: WhisperRuntime) -> Result<Self> {
        match Self::try_load(model_path, runtime) {
            Err(error) if runtime == WhisperRuntime::Gpu => {
                eprintln!("Biscotti: GPU transcription unavailable ({error}); using the CPU.");
                Self::try_load(model_path, WhisperRuntime::Cpu)
            }
            other => other,
        }
    }

    fn try_load(model_path: &Path, runtime: WhisperRuntime) -> Result<Self> {
        if !model_path.exists() {
            return Err(TranscriptionError::Model(format!(
                "model file not found: {}",
                model_path.display()
            )));
        }
        let mut parameters = WhisperContextParameters::default();
        if let Some(use_gpu) = runtime.use_gpu() {
            parameters.use_gpu(use_gpu);
        }
        let context = WhisperContext::new_with_params(model_path, parameters)
            .map_err(|e| TranscriptionError::Model(format!("could not load model: {e}")))?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(DEFAULT_THREADS))
            .unwrap_or(1);
        Ok(Self { context, threads })
    }

    /// Overrides the inference thread count.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = threads.max(1);
        self
    }

    pub fn threads(&self) -> usize {
        self.threads
    }
}

fn inference_error(error: WhisperError) -> TranscriptionError {
    TranscriptionError::Inference(error.to_string())
}

impl Transcriber for WhisperEngine {
    fn transcribe(
        &mut self,
        wav_bytes: &[u8],
        options: &TranscribeOptions,
    ) -> Result<Vec<TranscriptLine>> {
        let samples = wav::read_pcm16_mono(wav_bytes)?;
        if samples.is_empty() {
            return Ok(Vec::new());
        }

        let mut state = self.context.create_state().map_err(inference_error)?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(options.language.as_deref());
        params.set_no_context(true);
        params.set_n_threads(self.threads as i32);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_token_timestamps(options.word_timestamps);
        if options.translate {
            params.set_translate(true);
        }
        if let Some(prompt) = &options.initial_prompt {
            params.set_initial_prompt(prompt);
        }

        state.full(params, &samples).map_err(inference_error)?;

        let mut lines = Vec::new();
        for segment in state.as_iter() {
            let text = segment.to_str_lossy().map_err(inference_error)?;
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let start = options.offset_seconds + segment.start_timestamp() as f64 / 100.0;
            let end = options.offset_seconds + segment.end_timestamp() as f64 / 100.0;

            let mut words = Vec::new();
            if options.word_timestamps {
                for index in 0..segment.n_tokens() {
                    let Some(token) = segment.get_token(index) else {
                        continue;
                    };
                    let Ok(token_text) = token.to_str_lossy() else {
                        continue;
                    };
                    let data = token.token_data();
                    let from = data.t0 as f64 / 100.0;
                    let to = data.t1 as f64 / 100.0;
                    if to <= from {
                        continue;
                    }
                    words.push(TranscriptWord {
                        text: token_text.trim().to_string(),
                        start_seconds: options.offset_seconds + from,
                        end_seconds: options.offset_seconds + to,
                    });
                }
            }

            lines.push(TranscriptLine {
                speaker: options.speaker.clone(),
                text: text.to_string(),
                start_seconds: start,
                end_seconds: end,
                words,
                speaker_key: None,
            });
        }
        Ok(lines)
    }
}

