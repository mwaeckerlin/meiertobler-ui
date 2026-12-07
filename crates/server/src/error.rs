//! The one error type of the HTTP interface: a code the frontend translates, an English
//! message for the engineer and the parameters of the case.

use crate::device::DeviceError;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use catalogue::Refusal;
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub params: Value,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>, params: Value) -> ApiError {
        ApiError { status, code, message: message.into(), params }
    }

    pub fn no_session() -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, "no_session", "no valid session; log in", json!({}))
    }

    pub fn session_expired() -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, "session_expired", "the session expired; log in again", json!({}))
    }

    pub fn csrf() -> ApiError {
        ApiError::new(StatusCode::FORBIDDEN, "csrf", "the request lacks the token of its session", json!({}))
    }

    pub fn unknown_datapoint(unit: &str, id: u32) -> ApiError {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "unknown_datapoint",
            format!("the catalogue has no datapoint {id} for {unit}"),
            json!({ "unit": unit, "id": id }),
        )
    }

    pub fn unknown_unit(unit: &str) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "unknown_unit", format!("the catalogue has no unit {unit}"), json!({ "unit": unit }))
    }

    pub fn bad_request(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "bad_request", message, json!({}))
    }

    pub fn validation(refusal: Refusal) -> ApiError {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation",
            format!("the value is not sent: {refusal:?}"),
            serde_json::to_value(refusal).unwrap_or_default(),
        )
    }

    /// A device failure while logging in: a 401 means the login was refused.
    pub fn login(error: DeviceError) -> ApiError {
        match error {
            DeviceError::Unauthorized => {
                ApiError::new(StatusCode::UNAUTHORIZED, "login_refused", "the SmartGuard refused the username or password", json!({}))
            }
            other => ApiError::device(other),
        }
    }

    /// A device failure during a write: a refused status means the device refused the value.
    pub fn write(error: DeviceError) -> ApiError {
        match error {
            DeviceError::Rejected { status, body } => ApiError::new(
                StatusCode::CONFLICT,
                "value_refused",
                format!("the SmartGuard refused the value with status {status}"),
                json!({ "status": status, "body": body }),
            ),
            DeviceError::Forbidden => ApiError::new(
                StatusCode::CONFLICT,
                "value_refused",
                "the SmartGuard refused the value with status 403",
                json!({ "status": 403, "body": "" }),
            ),
            other => ApiError::device(other),
        }
    }

    pub fn device(error: DeviceError) -> ApiError {
        let gateway = StatusCode::BAD_GATEWAY;
        match error {
            DeviceError::OfflineWrite => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE, "device_unreachable",
                "the SmartGuard is offline; the setting was not sent", json!({}),
            ),
            DeviceError::Unreachable { detail } => ApiError::new(
                gateway,
                "device_unreachable",
                format!("the SmartGuard does not answer: {detail}"),
                json!({ "detail": detail }),
            ),
            DeviceError::Timeout { seconds } => ApiError::new(
                StatusCode::GATEWAY_TIMEOUT,
                "device_timeout",
                format!("the SmartGuard did not answer within {seconds}s"),
                json!({ "seconds": seconds }),
            ),
            DeviceError::Trust { detail } => ApiError::new(
                gateway,
                "tls_trust",
                format!("the certificate of the SmartGuard does not match the configured trust: {detail}"),
                json!({ "detail": detail }),
            ),
            DeviceError::Unauthorized => ApiError::new(
                StatusCode::UNAUTHORIZED,
                "device_login_refused",
                "the SmartGuard no longer accepts the login of this session",
                json!({}),
            ),
            DeviceError::Forbidden => {
                ApiError::new(gateway, "device_forbidden", "the SmartGuard refuses access to this address", json!({ "status": 403 }))
            }
            DeviceError::NotFound => {
                ApiError::new(gateway, "device_not_found", "the SmartGuard does not offer this address", json!({ "status": 404 }))
            }
            DeviceError::NotImplemented => ApiError::new(
                gateway,
                "device_not_implemented",
                "the SmartGuard does not implement this address",
                json!({ "status": 501 }),
            ),
            DeviceError::NotAvailable => ApiError::new(
                gateway,
                "device_not_available",
                "the SmartGuard does not support this datapoint on this installation (status 416)",
                json!({ "status": 416 }),
            ),
            DeviceError::Rejected { status, body } => ApiError::new(
                gateway,
                "device_rejected",
                format!("the SmartGuard rejected the request with status {status}"),
                json!({ "status": status, "body": body }),
            ),
            DeviceError::Status { status } => ApiError::new(
                gateway,
                "device_status",
                format!("the SmartGuard answered with status {status}"),
                json!({ "status": status }),
            ),
            DeviceError::InvalidResponse { detail } => ApiError::new(
                gateway,
                "invalid_response",
                format!("the SmartGuard sent an answer that cannot be read: {detail}"),
                json!({ "detail": detail }),
            ),
        }
    }

    pub fn internal(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message, json!({}))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.status.is_server_error() {
            tracing::warn!(code = self.code, message = %self.message, "request failed");
        }
        (self.status, Json(json!({ "code": self.code, "message": self.message, "params": self.params }))).into_response()
    }
}
