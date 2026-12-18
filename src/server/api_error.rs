use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::log::error;

use crate::app::error::VerifySemaphoreProofV2Error;

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Error)]
pub enum Error {
    #[error("bad request")]
    BadRequest(ErrorResponse),
    #[error("not found")]
    NotFound(ErrorResponse),
    #[error("conflict")]
    Conflict(ErrorResponse),
    #[error("gone")]
    Gone(ErrorResponse),
    #[error("internal server error")]
    InternalServerError(ErrorResponse),
    #[error("service unavailable")]
    ServiceUnavailable(ErrorResponse),
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Self::BadRequest(error_response) => {
                (StatusCode::BAD_REQUEST, Json(&error_response)).into_response()
            }
            Self::NotFound(error_response) => {
                (StatusCode::NOT_FOUND, Json(&error_response)).into_response()
            }
            Self::Conflict(error_response) => {
                (StatusCode::CONFLICT, Json(&error_response)).into_response()
            }
            Self::Gone(error_response) => (StatusCode::GONE, Json(&error_response)).into_response(),
            Self::InternalServerError(error_response) => {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(&error_response)).into_response()
            }
            Self::ServiceUnavailable(error_response) => {
                (StatusCode::SERVICE_UNAVAILABLE, Json(&error_response)).into_response()
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct ErrorResponse {
    error_id: String,
    error_message: String,
}

impl ErrorResponse {
    pub fn new<T: Into<String>>(error_id: T, error_message: T) -> Self {
        Self {
            error_id: error_id.into(),
            error_message: error_message.into(),
        }
    }
}

impl From<VerifySemaphoreProofV2Error> for Error {
    fn from(err: VerifySemaphoreProofV2Error) -> Self {
        match err {
            VerifySemaphoreProofV2Error::InvalidRoot => {
                Self::BadRequest(ErrorResponse::new("invalid_root", &err.to_string()))
            }
            VerifySemaphoreProofV2Error::RootTooOld => {
                Self::BadRequest(ErrorResponse::new("root_too_old", &err.to_string()))
            }
            VerifySemaphoreProofV2Error::DecompressingProofError => Self::BadRequest(
                ErrorResponse::new("decompressing_proof_error", &err.to_string()),
            ),
            VerifySemaphoreProofV2Error::ProverError => {
                Self::InternalServerError(ErrorResponse::new("prover_error", &err.to_string()))
            }
            VerifySemaphoreProofV2Error::RootAgeCheckingError(_) => Self::InternalServerError(
                ErrorResponse::new("root_age_checking_error", &err.to_string()),
            ),
            VerifySemaphoreProofV2Error::Database(_) => {
                error!("Database error: {}", err);
                Self::InternalServerError(ErrorResponse::new(
                    "internal_database_error",
                    &err.to_string(),
                ))
            }
        }
    }
}
