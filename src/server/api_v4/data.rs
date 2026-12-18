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
