pub(crate) mod auth_layer;
pub(crate) mod logging_layer;
pub(crate) mod remove_auth_layer;
pub(crate) mod timeout_layer;

pub(super) const MAX_REQUEST_BODY_SIZE: usize = 1024 * 1024;
