//! The few Language Server Protocol messages we use.
//!
//! URIs stay plain strings, so that one unusual URI cannot make a whole reply
//! unreadable.

use std::borrow::Cow;

use plat_model::LineCol;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

pub(crate) const CONTENT_MODIFIED: i64 = -32801;
pub(crate) const SERVER_CANCELLED: i64 = -32802;
/// `ty` answers this when its queue is full.
pub(crate) const REQUEST_FAILED: i64 = -32803;
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// Any message from the server: a reply, a request or a notification.
#[derive(Deserialize)]
pub(crate) struct Incoming<'a> {
    #[serde(borrow, default)]
    pub(crate) id: Option<&'a RawValue>,
    #[serde(borrow, default)]
    pub(crate) method: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    pub(crate) params: Option<&'a RawValue>,
    #[serde(borrow, default)]
    pub(crate) result: Option<&'a RawValue>,
    #[serde(default)]
    pub(crate) error: Option<ResponseError>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) struct ResponseError {
    pub(crate) code: i64,
    pub(crate) message: String,
}

#[derive(Serialize)]
pub(crate) struct Request<P> {
    pub(crate) jsonrpc: &'static str,
    pub(crate) id: i64,
    pub(crate) method: &'static str,
    pub(crate) params: P,
}

#[derive(Serialize)]
pub(crate) struct Notification<P> {
    pub(crate) jsonrpc: &'static str,
    pub(crate) method: &'static str,
    pub(crate) params: P,
}

#[derive(Serialize)]
pub(crate) struct Response<'a> {
    pub(crate) jsonrpc: &'static str,
    pub(crate) id: &'a RawValue,
    #[serde(flatten)]
    pub(crate) outcome: Outcome,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Outcome {
    Result(serde_json::Value),
    Error(ResponseError),
}

/// Columns count UTF-16 units.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Position {
    line: u32,
    character: u32,
}

impl From<LineCol> for Position {
    fn from(at: LineCol) -> Self {
        Position { line: at.line, character: at.col }
    }
}

impl From<Position> for LineCol {
    fn from(at: Position) -> Self {
        LineCol { line: at.line, col: at.character }
    }
}

#[derive(Deserialize)]
pub(crate) struct Range {
    pub(crate) start: Position,
    pub(crate) end: Position,
}

#[derive(Serialize)]
pub(crate) struct TextDocument<'a> {
    pub(crate) uri: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DefinitionParams<'a> {
    pub(crate) text_document: TextDocument<'a>,
    pub(crate) position: Position,
}

/// Servers may answer with one location, a list, or a list of links.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Definitions {
    Many(Vec<Definition>),
    One(Definition),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Definition {
    Location {
        uri: String,
        range: Range,
    },
    #[serde(rename_all = "camelCase")]
    Link {
        target_uri: String,
        target_selection_range: Range,
    },
}

#[derive(Deserialize)]
pub(crate) struct LogMessage {
    pub(crate) message: String,
}

/// A rust-analyzer extension. Without it there is no way to tell "no
/// definition" from "not loaded yet".
#[derive(Deserialize)]
pub(crate) struct ServerStatus {
    pub(crate) health: String,
    pub(crate) quiescent: bool,
    #[serde(default)]
    pub(crate) message: Option<String>,
}
