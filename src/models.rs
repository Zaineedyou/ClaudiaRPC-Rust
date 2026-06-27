use std::collections::HashMap;
use serde::{Deserialize, Serialize};

// ─── RPCData — matches gateway.RPCData in Go ─────────────────────────────────
// Field names match exactly what app.js sends via getFormData()

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RpcData {
    #[serde(default)] pub token:        String,
    #[serde(default)] pub app_name:     String,
    #[serde(default)] pub client_id:    String,
    #[serde(rename = "type", default)] pub activity_type: i32,
    #[serde(default)] pub details:      String,
    #[serde(default)] pub state:        String,
    #[serde(default)] pub large_image:  String,
    #[serde(default)] pub large_text:   String,
    #[serde(default)] pub small_image:  String,
    #[serde(default)] pub small_text:   String,
    #[serde(default)] pub timestamp_start: String,
    #[serde(default)] pub timestamp_end:   String,
    #[serde(default)] pub button1_label: String,
    #[serde(default)] pub button1_url:   String,
    #[serde(default)] pub button2_label: String,
    #[serde(default)] pub button2_url:   String,
}

// ─── Profile store — map[string]RPCData ──────────────────────────────────────

pub type Profiles = HashMap<String, RpcData>;

// ─── Request bodies ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct StopRequest {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct SaveProfileRequest {
    pub name: String,
    pub data: RpcData,
}

#[derive(Debug, Deserialize)]
pub struct SetLastProfileRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct ImageUploadRequest {
    pub url: String,
}
