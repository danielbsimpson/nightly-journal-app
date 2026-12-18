//! Consistent, Author-safe error responses matching the Voice Journal API contract.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

impl FieldError {
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    code: String,
    message: String,
    retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<Vec<FieldError>>,
}

#[derive(Debug, Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
    detail: String,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
    pub fields: Option<Vec<FieldError>>,
}

impl ApiError {
    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "NOT_FOUND",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn validation(fields: Vec<FieldError>) -> Self {
        let message = summarize_validation_errors(&fields);
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message,
            retryable: false,
            fields: Some(fields),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "INTERNAL_ERROR",
            message: message.into(),
            retryable: true,
            fields: None,
        }
    }

    pub fn payload_too_large() -> Self {
        Self::payload_too_large_with_message(
            "The request payload exceeds the maximum allowed size.",
        )
    }

    pub fn payload_too_large_with_message(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "PAYLOAD_TOO_LARGE",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn unprocessable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "VALIDATION_ERROR",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn transcription_unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "TRANSCRIPTION_UNAVAILABLE",
            message: "Transcription is unavailable. Start whisper-server and try again."
                .to_string(),
            retryable: true,
            fields: None,
        }
    }

    pub fn transcription_timeout() -> Self {
        Self {
            status: StatusCode::GATEWAY_TIMEOUT,
            code: "TRANSCRIPTION_TIMEOUT",
            message: "Transcription timed out. Please try again.".to_string(),
            retryable: true,
            fields: None,
        }
    }

    pub fn llm_unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "LLM_UNAVAILABLE",
            message: "The LLM server is unavailable. Start llama-server and try again.".to_string(),
            retryable: true,
            fields: None,
        }
    }

    pub fn processing_failed() -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "PROCESSING_FAILED",
            message: "The model could not produce a valid draft. Try again.".to_string(),
            retryable: true,
            fields: None,
        }
    }

    pub fn processing_timeout() -> Self {
        Self {
            status: StatusCode::GATEWAY_TIMEOUT,
            code: "PROCESSING_TIMEOUT",
            message: "Processing took longer than 120 seconds. Try again.".to_string(),
            retryable: true,
            fields: None,
        }
    }

    pub fn weekly_reviews_disabled() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "WEEKLY_REVIEWS_DISABLED",
            message: "Weekly Reviews are currently disabled.".to_string(),
            retryable: false,
            fields: None,
        }
    }

    pub fn confirmation_required(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "CONFIRMATION_REQUIRED",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn no_source_entries(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "NO_SOURCE_ENTRIES",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "DEVICE_UNAUTHORIZED",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn invalid_pairing_token(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "INVALID_PAIRING_TOKEN",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn localhost_only(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "LOCALHOST_ONLY",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn locked(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::LOCKED,
            code: "JOURNAL_LOCKED",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn invalid_passphrase(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "INVALID_PASSPHRASE",
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
            retryable: false,
            fields: None,
        }
    }
}

fn summarize_validation_errors(fields: &[FieldError]) -> String {
    match fields {
        [] => "The request could not be validated.".to_string(),
        [single] if single.field == "request" => single.message.clone(),
        [single] => format!("Invalid {}: {}", single.field, single.message),
        _ => "One or more request fields are invalid.".to_string(),
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let envelope = ErrorEnvelope {
            detail: self.message.clone(),
            error: ErrorBody {
                code: self.code.to_string(),
                message: self.message,
                retryable: self.retryable,
                fields: self.fields,
            },
        };
        (self.status, Json(envelope)).into_response()
    }
}
