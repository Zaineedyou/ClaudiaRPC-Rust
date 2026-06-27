//! ClaudiaRPC — Rust backend.
//! Mirrors handler.go exactly:
//!   POST   /api/rpc/start
//!   POST   /api/rpc/stop
//!   GET    /api/rpc/status?token=...
//!   POST   /api/image
//!   GET    /api/profiles
//!   POST   /api/profiles          (save)
//!   DELETE /api/profiles/:name
//!   GET    /api/profiles/last
//!   POST   /api/profiles/last

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    extract::{Json, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Router,
};
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tower_http::{cors::CorsLayer, services::ServeDir, trace::TraceLayer};
use tracing::info;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

mod error;
mod gateway;
mod models;
mod session;

use models::{ImageUploadRequest, RpcData, SaveProfileRequest, SetLastProfileRequest, StopRequest};
use session::SessionManager;

// ─── App state ────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct AppState {
    sm:           Arc<SessionManager>,
    /// Mirrors Go's h.profiles map[string]RPCData + file persistence
    profiles:     Arc<RwLock<HashMap<String, RpcData>>>,
    /// Mirrors Go's last_profile.txt
    last_profile: Arc<RwLock<String>>,
}

const PROFILES_FILE:     &str = "data/profiles.json";
const LAST_PROFILE_FILE: &str = "data/last_profile.txt";

// ─── Helper ───────────────────────────────────────────────────────────────────

fn json_resp(status: StatusCode, body: Value) -> Response {
    (status, axum::Json(body)).into_response()
}

// ─── Persistence helpers — mirrors Go's loadProfiles/saveProfiles ─────────────

async fn load_profiles() -> HashMap<String, RpcData> {
    match tokio::fs::read(PROFILES_FILE).await {
        Ok(data) => serde_json::from_slice(&data).unwrap_or_default(),
        Err(_)   => HashMap::new(),
    }
}

async fn save_profiles(profiles: &HashMap<String, RpcData>) {
    if let Ok(data) = serde_json::to_vec_pretty(profiles) {
        let _ = tokio::fs::write(PROFILES_FILE, data).await;
    }
}

async fn load_last_profile() -> String {
    tokio::fs::read_to_string(LAST_PROFILE_FILE).await
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

async fn save_last_profile(name: &str) {
    let _ = tokio::fs::write(LAST_PROFILE_FILE, name).await;
}

// ─── Main ─────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "claudia_rpc=info,tower_http=info".into()))
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Ensure data directory exists
    let _ = tokio::fs::create_dir_all("data").await;

    // Load persisted data on startup — mirrors Go's h.loadProfiles()
    let profiles     = Arc::new(RwLock::new(load_profiles().await));
    let last_profile = Arc::new(RwLock::new(load_last_profile().await));

    let state = AppState {
        sm: Arc::new(SessionManager::new()),
        profiles,
        last_profile,
    };

    let app = Router::new()
        .route("/api/rpc/start",      post(start_rpc))
        .route("/api/rpc/stop",       post(stop_rpc))
        .route("/api/rpc/status",     get(get_status))
        .route("/api/image",          post(upload_image))
        .route("/api/proxy-image",    get(proxy_image))
        .route("/api/profiles",       get(get_profiles).post(save_profile))
        .route("/api/profiles/last",  get(get_last_profile).post(set_last_profile))
        .route("/api/profiles/:name", delete(delete_profile))
        .with_state(state)
        .fallback_service(ServeDir::new("static").append_index_html_on_directories(true))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    let port: u16 = std::env::var("PORT").ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    info!("ClaudiaRPC listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app)
        .with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; })
        .await
        .unwrap();
}

// ─── POST /api/rpc/start — mirrors handler.go StartRPC() ─────────────────────

async fn start_rpc(State(s): State<AppState>, Json(req): Json<RpcData>) -> Response {
    if req.token.trim().is_empty() {
        return json_resp(StatusCode::BAD_REQUEST, json!({ "error": "Token is required" }));
    }

    // Reuse existing session if token already connected
    if let Some(gw) = s.sm.get(&req.token).await {
        return match gw.update_rpc(req).await {
            Ok(_)  => json_resp(StatusCode::OK, json!({ "status": "ok" })),
            Err(e) => json_resp(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e })),
        };
    }

    // New session — mirrors Go: NewGateway → Connect() → Add() → UpdateRPC()
    let token = req.token.clone();
    match gateway::Gateway::connect(token.clone()).await {
        Err(e) => json_resp(StatusCode::BAD_GATEWAY, json!({ "error": e })),
        Ok(gw) => {
            match gw.update_rpc(req).await {
                Err(e) => json_resp(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e })),
                Ok(_)  => {
                    s.sm.add(token, gw).await;
                    json_resp(StatusCode::OK, json!({ "status": "ok" }))
                }
            }
        }
    }
}

// ─── POST /api/rpc/stop — mirrors handler.go StopRPC() ───────────────────────

async fn stop_rpc(State(s): State<AppState>, Json(req): Json<StopRequest>) -> Response {
    // ClearRPC first, then Remove — mirrors Go exactly
    if let Some(gw) = s.sm.get(&req.token).await {
        gw.clear_rpc().await;
    }
    s.sm.remove(&req.token).await;
    json_resp(StatusCode::OK, json!({ "status": "ok" }))
}

// ─── GET /api/rpc/status?token=... — mirrors handler.go GetStatus() ──────────

async fn get_status(
    State(s): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let token = params.get("token").cloned().unwrap_or_default();
    match s.sm.get(&token).await {
        None     => json_resp(StatusCode::OK, json!({ "active": false, "status": "Disconnected" })),
        Some(gw) => {
            let status = gw.get_status().await;
            json_resp(StatusCode::OK, json!({ "active": true, "status": status }))
        }
    }
}

// ─── POST /api/image — mirrors handler.go UploadImage() ──────────────────────

async fn upload_image(State(_s): State<AppState>, Json(req): Json<ImageUploadRequest>) -> Response {
    if req.url.trim().is_empty() {
        return json_resp(StatusCode::BAD_REQUEST, json!({ "error": "URL tidak valid" }));
    }
    match gateway::upload_image(&req.url).await {
        Ok(url) => json_resp(StatusCode::OK, json!({ "url": url })),
        Err(e)  => json_resp(StatusCode::OK, json!({ "error": e })),
    }
}

// ─── GET /api/profiles — mirrors handler.go GetProfiles() ────────────────────

async fn get_profiles(State(s): State<AppState>) -> Response {
    let profiles = s.profiles.read().await.clone();
    json_resp(StatusCode::OK, serde_json::to_value(&profiles).unwrap_or(json!({})))
}

// ─── POST /api/profiles — mirrors handler.go SaveProfile() ───────────────────

async fn save_profile(State(s): State<AppState>, Json(req): Json<SaveProfileRequest>) -> Response {
    if req.name.trim().is_empty() {
        return json_resp(StatusCode::BAD_REQUEST, json!({ "error": "Name is required" }));
    }
    {
        let mut guard = s.profiles.write().await;
        guard.insert(req.name.clone(), req.data);
        save_profiles(&guard).await;
    }
    json_resp(StatusCode::OK, json!({ "status": "ok" }))
}

// ─── DELETE /api/profiles/:name — mirrors handler.go DeleteProfile() ─────────

async fn delete_profile(State(s): State<AppState>, Path(name): Path<String>) -> Response {
    {
        let mut guard = s.profiles.write().await;
        guard.remove(&name);
        save_profiles(&guard).await;
    }
    json_resp(StatusCode::OK, json!({ "status": "ok" }))
}

// ─── GET /api/profiles/last — mirrors handler.go GetLastProfile() ─────────────

async fn get_last_profile(State(s): State<AppState>) -> Response {
    let name = s.last_profile.read().await.clone();
    json_resp(StatusCode::OK, json!({ "name": name }))
}

// ─── POST /api/profiles/last — mirrors handler.go SetLastProfile() ────────────

async fn set_last_profile(
    State(s): State<AppState>,
    Json(req): Json<SetLastProfileRequest>,
) -> Response {
    save_last_profile(&req.name).await;
    *s.last_profile.write().await = req.name;
    json_resp(StatusCode::OK, json!({ "status": "ok" }))
}

// ─── GET /api/proxy-image?url=... — mirrors handler.go ProxyImage() ──────────
// Proxies Discord CDN images to avoid CORS issues in the frontend.

async fn proxy_image(Query(params): Query<HashMap<String, String>>) -> Response {
    let url = match params.get("url") {
        Some(u) if !u.is_empty() => u.clone(),
        _ => return json_resp(StatusCode::BAD_REQUEST, json!({ "error": "url param required" })),
    };

    // Only allow Discord CDN domains — mirrors Go's domain check
    if !url.starts_with("https://cdn.discordapp.com/") &&
       !url.starts_with("https://media.discordapp.net/") {
        return json_resp(StatusCode::FORBIDDEN, json!({ "error": "domain not allowed" }));
    }

    let client = reqwest::Client::new();
    let resp = match client.get(&url).header("User-Agent", "Mozilla/5.0").send().await {
        Ok(r) if r.status().is_success() => r,
        _ => return json_resp(StatusCode::BAD_GATEWAY, json!({ "error": "fetch failed" })),
    };

    let content_type = resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();

    let bytes = match resp.bytes().await {
        Ok(b)  => b,
        Err(_) => return json_resp(StatusCode::BAD_GATEWAY, json!({ "error": "fetch failed" })),
    };

    (
        StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "public, max-age=3600".to_string()),
        ],
        bytes,
    ).into_response()
}
