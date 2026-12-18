use semaphore_rs::Field;
use serde::{Deserialize, Serialize};

/// Requires the ProveKit proof of the statement next to the Groth16 one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct VerifySemaphoreProofRequest {
    pub root: Field,
    pub signal_hash: Field,
    pub nullifier_hash: Field,
    pub external_nullifier_hash: Field,
    pub proof: semaphore_rs::protocol::Proof,
    pub provekit_proof: semaphore_rs::provekit::Proof,
    pub max_root_age_seconds: Option<i64>,
}

#[derive(Serialize)]
pub struct VerifySemaphoreProofResponse {
    pub valid: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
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
