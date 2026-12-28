use crate::model::{Capability, ClientSurface};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: &str = "1.0";

/// Manifest file placed at `~/.recall/providers/<name>/provider.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalProviderConfig {
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    pub id: String,
    pub display_name: String,
    #[serde(default = "default_provider_version")]
    pub version: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub surfaces: Vec<ClientSurface>,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

fn default_protocol_version() -> String {
    PROTOCOL_VERSION.to_string()
}

fn default_provider_version() -> String {
    "0.1.0".to_string()
}

/// JSON-RPC 2.0 request sent over stdio to an external provider process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

/// JSON-RPC 2.0 error payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<Value>,
}

/// JSON-RPC 2.0 response received from an external provider process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}
