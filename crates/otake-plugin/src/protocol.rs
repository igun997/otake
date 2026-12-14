//! The messages between Otake and a plugin, shared with the SDK, and how their failures
//! become Otake's errors and back.

use otake_core::Error;
pub use otake_plugin_sdk::protocol::{
    Agent, Answer, Call, Describe, Entry, Failure, Link, RemoteFolder, Stored, Tool, Upload, View,
};
use serde_json::Value;

/// An error of Otake as a plugin sees it.
pub fn failure(error: &Error) -> Failure {
    let message = error.to_string();
    match error {
        Error::NotFound(_) => Failure::not_found(message),
        Error::Invalid(_) => Failure::invalid(message),
        Error::Conflict(_) => Failure::conflict(message),
        Error::Unavailable(_) => Failure::unavailable(message),
        Error::Internal(_) | Error::Io(_) => Failure::internal(message),
    }
}

/// A plugin's failure as an error of Otake.
pub fn error(failure: Failure) -> Error {
    match failure.code.as_str() {
        "not_found" => Error::NotFound(failure.message),
        "invalid" => Error::Invalid(failure.message),
        "conflict" => Error::Conflict(failure.message),
        // The outside service turned the sign-in away, or cannot answer: not the caller's
        // mistake, and worth another try once that is mended.
        "unauthorized" | "unavailable" => Error::Unavailable(failure.message),
        _ => Error::Internal(failure.message),
    }
}

pub fn answer(result: Result<Value, Error>) -> Answer {
    Answer::from(result.map_err(|e| failure(&e)))
}

pub fn result(answer: Answer) -> Result<Value, Error> {
    answer.into_result().map_err(error)
}
