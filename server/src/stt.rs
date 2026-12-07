//! Speech-to-text HTTP client for the managed `whisper-server` sidecar.
//!
//! Recordings are forwarded strictly from memory and dropped immediately when
//! the request completes so no raw audio is ever persisted on disk.

use std::time::Duration;

use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use tracing::{error, warn};

use crate::config::{MAX_RECORDING_SECONDS, Settings};
use crate::errors::ApiError;
use crate::models::TranscriptionResponse;

#[derive(Debug)]
pub enum TranscriptionError {
    EmptyUpload,
    RecordingTooShort { duration: f64, minimum: f64 },
    RecordingTooLong { duration: f64, maximum: f64 },
    EmptyTranscript,
    UnreadableRecording,
    Unavailable,
    Timeout,
}

impl From<TranscriptionError> for ApiError {
    fn from(err: TranscriptionError) -> Self {
        match err {
            TranscriptionError::EmptyUpload => {
                ApiError::unprocessable("The uploaded recording was empty.")
            }
            TranscriptionError::RecordingTooShort { duration, minimum } => ApiError::unprocessable(
                format!("Recording is {duration:.2}s, below the {minimum:.2}s minimum."),
            ),
            TranscriptionError::RecordingTooLong { duration, maximum } => {
                ApiError::payload_too_large_with_message(format!(
                    "Recording is {duration:.2}s, above the {maximum:.0}s maximum."
                ))
            }
            TranscriptionError::EmptyTranscript => {
                ApiError::unprocessable("Recording produced an empty transcript.")
            }
            TranscriptionError::UnreadableRecording => {
                ApiError::unprocessable("Recording could not be decoded.")
            }
            TranscriptionError::Unavailable => ApiError::transcription_unavailable(),
            TranscriptionError::Timeout => ApiError::transcription_timeout(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct WhisperSegment {
    #[serde(default)]
    end: Option<f64>,
    #[serde(default)]
    t1: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct WhisperInferenceResponse {
    #[serde(default)]
    text: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    segments: Vec<WhisperSegment>,
}

/// Forward an in-memory Recording to `whisper-server` and immediately drop the recording bytes.
pub async fn transcribe_recording(
    client: &reqwest::Client,
    settings: &Settings,
    recording_bytes: Vec<u8>,
    filename: Option<&str>,
    content_type: Option<&str>,
) -> Result<TranscriptionResponse, TranscriptionError> {
    if recording_bytes.is_empty() {
        return Err(TranscriptionError::EmptyUpload);
    }

    let wav_duration_fallback = parse_wav_duration_seconds(&recording_bytes);
    let safe_name = sanitize_recording_filename(filename);

    let safe_mime = content_type
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.contains('/'))
        .unwrap_or("application/octet-stream");

    let file_part = Part::bytes(recording_bytes)
        .file_name(safe_name)
        .mime_str(safe_mime)
        .map_err(|_| TranscriptionError::UnreadableRecording)?;

    let mut form = Form::new()
        .part("file", file_part)
        .text("response_format", "verbose_json");

    if !settings.whisper_language.trim().is_empty() {
        form = form.text("language", settings.whisper_language.trim().to_string());
    }

    let url = format!(
        "{}/inference",
        settings.whisper_server_url.trim_end_matches('/')
    );
    let timeout = Duration::from_millis(settings.whisper_timeout_ms);

    let response = client
        .post(&url)
        .multipart(form)
        .timeout(timeout)
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                warn!("whisper-server request timed out at {url}");
                TranscriptionError::Timeout
            } else {
                warn!("whisper-server unreachable at {url}: {err}");
                TranscriptionError::Unavailable
            }
        })?;

    let status = response.status();
    if status.is_client_error() {
        warn!("whisper-server rejected recording with HTTP {status}");
        return Err(TranscriptionError::UnreadableRecording);
    }
    if !status.is_success() {
        error!("whisper-server returned HTTP {status}");
        return Err(TranscriptionError::Unavailable);
    }

    let parsed: WhisperInferenceResponse = response.json().await.map_err(|err| {
        if err.is_timeout() {
            warn!("whisper-server response body timed out at {url}");
            TranscriptionError::Timeout
        } else {
            error!("Failed to parse whisper-server response JSON: {err}");
            TranscriptionError::UnreadableRecording
        }
    })?;

    let duration = extract_duration(&parsed)
        .or(wav_duration_fallback)
        .ok_or(TranscriptionError::UnreadableRecording)?;

    if !duration.is_finite() || duration < settings.min_recording_seconds {
        return Err(TranscriptionError::RecordingTooShort {
            duration: if duration.is_finite() { duration } else { 0.0 },
            minimum: settings.min_recording_seconds,
        });
    }
    if duration > MAX_RECORDING_SECONDS {
        return Err(TranscriptionError::RecordingTooLong {
            duration,
            maximum: MAX_RECORDING_SECONDS,
        });
    }

    let transcript = parsed.text.trim().to_string();
    if transcript.is_empty() {
        return Err(TranscriptionError::EmptyTranscript);
    }

    Ok(TranscriptionResponse {
        transcript,
        audio_duration_seconds: duration,
    })
}

fn extract_duration(resp: &WhisperInferenceResponse) -> Option<f64> {
    if let Some(d) = resp.duration
        && d.is_finite()
        && d > 0.0
    {
        return Some(d);
    }
    let max_end = resp
        .segments
        .iter()
        .filter_map(|s| s.end.or_else(|| s.t1.map(|cs| cs / 100.0)))
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    if max_end > 0.0 {
        Some(max_end)
    } else {
        None
    }
}

fn sanitize_recording_filename(filename: Option<&str>) -> String {
    let ext = filename
        .and_then(|f| f.rsplit_once('.').map(|(_, ext)| ext))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.len() <= 10 && s.chars().all(|c| c.is_ascii_alphanumeric()));

    match ext {
        Some(e) => format!("recording.{e}"),
        None => "recording.webm".to_string(),
    }
}

/// Parse PCM WAV duration from RIFF header if bytes are a valid WAV file.
fn parse_wav_duration_seconds(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut offset = 12usize;
    let mut byte_rate: Option<u32> = None;
    let mut data_size: Option<u32> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?);
        let body_start = offset + 8;
        if chunk_id == b"fmt " && chunk_size >= 16 && body_start + 12 <= bytes.len() {
            byte_rate = Some(u32::from_le_bytes(
                bytes[body_start + 8..body_start + 12].try_into().ok()?,
            ));
        } else if chunk_id == b"data" {
            data_size = Some(chunk_size);
        }
        let step = (chunk_size as usize).saturating_add(chunk_size as usize & 1);
        offset = body_start.checked_add(step)?;
        if byte_rate.is_some() && data_size.is_some() {
            break;
        }
    }

    let rate = byte_rate.filter(|&r| r > 0)? as f64;
    let size = data_size? as f64;
    Some(size / rate)
}
