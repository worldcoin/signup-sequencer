use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{middleware, Json, Router};
use once_cell::sync::Lazy;
use prometheus::{register_int_counter, IntCounter};
use tokio::sync::Semaphore;
use tracing::log::error;

use crate::app::error::VerifyProveKitProofError;
use crate::app::{provekit_verification_slots, App};
use crate::server::api_error::{Error, ErrorResponse};
use crate::server::middlewares::{self, MAX_REQUEST_BODY_SIZE};

mod data;

use self::data::{VerifySemaphoreProofRequest, VerifySemaphoreProofResponse};

static REQUESTS_SHED: Lazy<IntCounter> = Lazy::new(|| {
    register_int_counter!(
        "semaphore_proof_v4_requests_shed",
        "/v4/semaphore-proof/verify requests rejected with 503 because too many were in flight"
    )
    .unwrap()
});

/// Like `/v3/semaphore-proof/verify`, but the ProveKit proof is required and must verify too.
async fn verify_semaphore_proof(
    State(app): State<Arc<App>>,
    Json(request): Json<VerifySemaphoreProofRequest>,
) -> Result<(StatusCode, Json<VerifySemaphoreProofResponse>), Error> {
    // The verifiers reject these too, but as an internal error rather than the client's.
    for (name, value) in [
        ("root", request.root),
        ("signalHash", request.signal_hash),
        ("nullifierHash", request.nullifier_hash),
        ("externalNullifierHash", request.external_nullifier_hash),
    ] {
        if !app.identity_validator.is_reduced(value) {
            return Err(Error::BadRequest(ErrorResponse::new(
                "unreduced_field_element",
                &format!("{name} is not an element of the BN254 scalar field"),
            )));
        }
    }

    // Groth16 and the root check are cheap, so they gate the CPU-heavy ProveKit verification.
    let groth16_valid = app
        .verify_semaphore_proof_v2(
            request.root,
            request.signal_hash,
            request.nullifier_hash,
            request.external_nullifier_hash,
            request.proof,
            request.max_root_age_seconds,
        )
        .await?;
    if !groth16_valid {
        return Ok((
            StatusCode::OK,
            Json(VerifySemaphoreProofResponse { valid: false }),
        ));
    }

    let valid = app
        .verify_provekit_proof(
            request.root,
            request.signal_hash,
            request.nullifier_hash,
            request.external_nullifier_hash,
            request.provekit_proof,
        )
        .await
        .map_err(|err| {
            error!("ProveKit verification failed: {err}");
            let error_id = match err {
                VerifyProveKitProofError::UnsupportedTreeDepth(_) => "unsupported_tree_depth",
                VerifyProveKitProofError::Verifier(_) | VerifyProveKitProofError::Panicked(_) => {
                    "prover_error"
                }
            };
            Error::InternalServerError(ErrorResponse::new(error_id, &err.to_string()))
        })?;
    Ok((StatusCode::OK, Json(VerifySemaphoreProofResponse { valid })))
}

/// Rejects a request with 503 once `admissions` are all taken, before its body is read, so
/// requests waiting for a verification slot can't pile up decoded proofs in memory.
async fn admission_layer(
    State(admissions): State<Arc<Semaphore>>,
    request: Request,
    next: Next,
) -> Response {
    let Ok(_permit) = admissions.try_acquire() else {
        REQUESTS_SHED.inc();
        return Error::ServiceUnavailable(ErrorResponse::new(
            "overloaded",
            "too many proofs are being verified, retry later",
        ))
        .into_response();
    };
    next.run(request).await
}

pub fn api_v4_router(app: Arc<App>, serve_timeout: Duration) -> Router {
    api_v4_routes(
        serve_timeout,
        Arc::new(Semaphore::new(4 * provekit_verification_slots())),
    )
    .with_state(app)
}

fn api_v4_routes(serve_timeout: Duration, admissions: Arc<Semaphore>) -> Router<Arc<App>> {
    Router::new()
        .route(
            "/v4/semaphore-proof/verify",
            post(verify_semaphore_proof)
                .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_SIZE))
                .route_layer(middleware::from_fn_with_state(admissions, admission_layer)),
        )
        .route_layer(middleware::from_fn(
            middlewares::remove_auth_layer::middleware,
        ))
        .route_layer(middleware::from_fn_with_state(
            serve_timeout,
            middlewares::timeout_layer::middleware,
        ))
        .route_layer(middleware::from_fn(
            middlewares::logging_layer::metadata_only,
        ))
}

#[cfg(test)]
mod test {
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use axum::body::{to_bytes, Body, Bytes};
    use axum::http::{header, Request, StatusCode};
    use axum_test::TestServer;
    use futures::stream;
    use semaphore_rs::identity::Identity;
    use semaphore_rs::poseidon_tree::LazyPoseidonTree;
    use semaphore_rs::protocol::generate_proof;
    use semaphore_rs::{hash_to_field, Field};
    use semaphore_rs_poseidon::poseidon;
    use serde_json::json;
    use testcontainers::clients::Cli;
    use tokio::sync::Semaphore;
    use tokio::time::sleep;
    use tower::ServiceExt;

    use super::{api_v4_router, api_v4_routes};
    use crate::server::middlewares::MAX_REQUEST_BODY_SIZE;
    use crate::server::test_utils::{add_identity, pending_identity, setup_app};

    #[tokio::test]
    async fn verify_semaphore_proof_v4_requires_both_proofs() -> anyhow::Result<()> {
        let docker = Cli::default();
        let (app, _db_container, _temp_dir) = setup_app(&docker).await?;
        let server = TestServer::new(api_v4_router(app.clone(), Duration::from_secs(300)))?;

        let mut bytes: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 2];
        let identity = Identity::from_secret(&mut bytes, None);
        let signal_hash = hash_to_field(b"signal_hash_v4");
        let external_nullifier_hash = hash_to_field(b"external_hash_v4");
        let nullifier_hash = poseidon::hash2(external_nullifier_hash, identity.nullifier);
        let commitment = identity.commitment();
        add_identity(app.clone(), &commitment.to_string()).await?;
        let (root, inclusion_proof) =
            pending_identity(app.clone(), &commitment.to_string()).await?;

        // An inclusion proof for the same identity in a tree the sequencer does not know.
        let foreign_inclusion_proof =
            LazyPoseidonTree::new(semaphore_rs::provekit::TREE_DEPTH, Field::from(0))
                .derived()
                .update(1, &commitment)
                .proof(1);
        let groth16_for = |inclusion_proof| {
            generate_proof(
                &identity,
                inclusion_proof,
                external_nullifier_hash,
                signal_hash,
            )
        };
        let provekit_for = |inclusion_proof, signal_hash| {
            semaphore_rs::provekit::generate_proof(
                &identity,
                inclusion_proof,
                external_nullifier_hash,
                signal_hash,
            )
        };
        let groth16 = groth16_for(&inclusion_proof)?;
        let provekit = provekit_for(&inclusion_proof, signal_hash)?;

        let request = |root: Field,
                       groth16: &semaphore_rs::protocol::Proof,
                       provekit: &semaphore_rs::provekit::Proof| {
            json!({
                "root": root.to_string(),
                "signalHash": signal_hash.to_string(),
                "nullifierHash": nullifier_hash.to_string(),
                "externalNullifierHash": external_nullifier_hash.to_string(),
                "proof": groth16,
                "provekitProof": provekit,
            })
        };
        let verify = async |body: &serde_json::Value| {
            server.post("/v4/semaphore-proof/verify").json(body).await
        };
        let assert_valid = async |body: &serde_json::Value, valid: bool| {
            let res = verify(body).await;
            res.assert_status(StatusCode::OK);
            res.assert_json(&json!({ "valid": valid }));
        };

        assert_valid(&request(root, &groth16, &provekit), true).await;

        let other_signal_provekit =
            provekit_for(&inclusion_proof, hash_to_field(b"another signal"))?;
        assert_valid(&request(root, &groth16, &other_signal_provekit), false).await;

        let foreign_root_provekit = provekit_for(&foreign_inclusion_proof, signal_hash)?;
        assert_valid(&request(root, &groth16, &foreign_root_provekit), false).await;

        let foreign_root_groth16 = groth16_for(&foreign_inclusion_proof)?;
        assert_valid(&request(root, &foreign_root_groth16, &provekit), false).await;

        let mut body = request(root, &groth16, &provekit);
        body["signalHash"] = json!(hash_to_field(b"another signal").to_string());
        assert_valid(&body, false).await;

        let mut body = request(root, &groth16, &provekit);
        assert!(body["provekitProof"].is_string());
        body["provekitProof"] = json!("not a proof");
        verify(&body)
            .await
            .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        body.as_object_mut().unwrap().remove("provekitProof");
        verify(&body)
            .await
            .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

        let res = verify(&request(root + Field::from(1), &groth16, &provekit)).await;
        res.assert_status(StatusCode::BAD_REQUEST);
        res.assert_json(&json!({
            "errorId": "invalid_root",
            "errorMessage": "provided root is invalid",
        }));

        for name in [
            "root",
            "signalHash",
            "nullifierHash",
            "externalNullifierHash",
        ] {
            let mut body = request(root, &groth16, &provekit);
            body[name] = json!(crate::identity::validator::MODULUS.to_string());
            let res = verify(&body).await;
            res.assert_status(StatusCode::BAD_REQUEST);
            res.assert_json(&json!({
                "errorId": "unreduced_field_element",
                "errorMessage": format!("{name} is not an element of the BN254 scalar field"),
            }));
        }

        Ok(())
    }

    #[tokio::test]
    async fn v4_enforces_admission_timeout_and_body_limit() -> anyhow::Result<()> {
        let docker = Cli::default();
        let (app, _db_container, _temp_dir) = setup_app(&docker).await?;
        let admissions = Arc::new(Semaphore::new(1));
        let router: axum::Router =
            api_v4_routes(Duration::from_millis(100), admissions.clone()).with_state(app);

        let send = |body| {
            let router = router.clone();
            async move {
                let request = Request::post("/v4/semaphore-proof/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body)?;
                let response = router.oneshot(request).await?;
                Ok::<_, anyhow::Error>(response)
            }
        };

        let permit = admissions.try_acquire()?;
        let body_polled = Arc::new(AtomicBool::new(false));
        let poll_flag = body_polled.clone();
        let body = Body::from_stream(stream::once(async move {
            poll_flag.store(true, Ordering::Relaxed);
            Ok::<_, Infallible>(Bytes::from_static(b"{}"))
        }));
        let response = send(body).await?;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(!body_polled.load(Ordering::Relaxed));
        let response_body = to_bytes(response.into_body(), 1024).await?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&response_body)?,
            json!({
                "errorId": "overloaded",
                "errorMessage": "too many proofs are being verified, retry later",
            })
        );
        drop(permit);

        let body = Body::from_stream(stream::once(async {
            sleep(Duration::from_secs(1)).await;
            Ok::<_, Infallible>(Bytes::from_static(b"{}"))
        }));
        assert_eq!(send(body).await?.status(), StatusCode::REQUEST_TIMEOUT);
        assert_eq!(admissions.available_permits(), 1);

        let body = Body::from(vec![b' '; MAX_REQUEST_BODY_SIZE + 1]);
        assert_eq!(send(body).await?.status(), StatusCode::PAYLOAD_TOO_LARGE);
        Ok(())
    }
}
