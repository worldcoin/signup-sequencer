use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use thiserror::Error;
use tracing::log::error;

use super::data::ErrorResponse;
use crate::app::error::{VerifyProveKitProofError, VerifySemaphoreProofV2Error};

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Error)]
pub enum Error {
    #[error("bad request")]
    BadRequest(ErrorResponse),
    #[error("internal server error")]
    InternalServerError(ErrorResponse),
    #[error("service unavailable")]
    ServiceUnavailable(ErrorResponse),
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, error_response) = match self {
            Self::BadRequest(error_response) => (StatusCode::BAD_REQUEST, error_response),
            Self::InternalServerError(error_response) => {
                (StatusCode::INTERNAL_SERVER_ERROR, error_response)
            }
            Self::ServiceUnavailable(error_response) => {
                (StatusCode::SERVICE_UNAVAILABLE, error_response)
            }
        };
        (status, Json(error_response)).into_response()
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

impl From<VerifyProveKitProofError> for Error {
    fn from(err: VerifyProveKitProofError) -> Self {
        error!("ProveKit verification failed: {err}");
        let error_id = match err {
            VerifyProveKitProofError::UnsupportedTreeDepth(_) => "unsupported_tree_depth",
            VerifyProveKitProofError::Verifier(_) | VerifyProveKitProofError::Panicked(_) => {
                "prover_error"
            }
        };
        Self::InternalServerError(ErrorResponse::new(error_id, &err.to_string()))
    }
}
