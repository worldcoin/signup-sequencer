use std::thread::available_parallelism;

use once_cell::sync::Lazy;
use prometheus::{
    exponential_buckets, register_histogram, register_int_counter_vec, Histogram, IntCounterVec,
};
use semaphore_rs::provekit;
use semaphore_rs::Field;
use tokio::sync::Semaphore;

use crate::app::error::VerifyProveKitProofError;
use crate::app::App;

static VERIFICATION_PERMITS: Lazy<Semaphore> =
    Lazy::new(|| Semaphore::new(provekit_verification_slots()));

/// How many ProveKit verifications run at once: each takes tens of milliseconds of CPU, so half
/// the cores, which leaves the rest to identity processing.
pub fn provekit_verification_slots() -> usize {
    (available_parallelism().map_or(1, usize::from) / 2).max(1)
}

static VERIFICATIONS: Lazy<IntCounterVec> = Lazy::new(|| {
    register_int_counter_vec!(
        "provekit_proof_verifications",
        "ProveKit Semaphore proof verifications by result",
        &["result"]
    )
    .unwrap()
});

static VERIFICATION_TIME: Lazy<Histogram> = Lazy::new(|| {
    register_histogram!(
        "provekit_proof_verification_time",
        "The time to verify a ProveKit Semaphore proof in seconds, excluding the wait for a permit",
        exponential_buckets(0.005, 1.5, 15).unwrap()
    )
    .unwrap()
});

impl App {
    /// Verifies a ProveKit proof of the Semaphore statement. The caller checks the root.
    pub async fn verify_provekit_proof(
        &self,
        root: Field,
        signal_hash: Field,
        nullifier_hash: Field,
        external_nullifier_hash: Field,
        proof: provekit::Proof,
    ) -> Result<bool, VerifyProveKitProofError> {
        let tree_depth = self.config.tree.tree_depth;
        if tree_depth != provekit::TREE_DEPTH {
            return Err(VerifyProveKitProofError::UnsupportedTreeDepth(tree_depth));
        }

        let permit = VERIFICATION_PERMITS
            .acquire()
            .await
            .expect("the semaphore is never closed");
        // The permit moves into the task: a blocking task keeps running after its request is
        // dropped, so releasing the permit with the request would let verifications pile up.
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _timer = VERIFICATION_TIME.start_timer();
            provekit::verify_proof(
                root,
                nullifier_hash,
                signal_hash,
                external_nullifier_hash,
                &proof,
            )
        })
        .await;

        let result = match result {
            Ok(Ok(valid)) => Ok(valid),
            Ok(Err(err)) => Err(VerifyProveKitProofError::Verifier(err)),
            Err(err) => Err(VerifyProveKitProofError::Panicked(err.to_string())),
        };
        let label = match &result {
            Ok(true) => "valid",
            Ok(false) => "invalid",
            Err(_) => "error",
        };
        VERIFICATIONS.with_label_values(&[label]).inc();
        result
    }
}
