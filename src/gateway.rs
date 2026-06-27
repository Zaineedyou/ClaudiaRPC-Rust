//! Discord Gateway v10 — mirrors gateway.go + heartbeat.go + payload.go exactly.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tokio::time::sleep;
use tokio_tungstenite::{connect_async_tls_with_config, tungstenite::Message};
use tracing::{info, warn};

use crate::models::RpcData;

const GATEWAY_URL: &str = "wss://gateway.discord.gg/?v=10&encoding=json";
const MAX_BACKOFF:  u64  = 30;

// ─── Commands ─────────────────────────────────────────────────────────────────

pub enum GatewayCmd {
    UpdateRPC(RpcData),
    ClearRPC,
    Stop,
}

// ─── Gateway handle ───────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct Gateway {
    pub status: Arc<Mutex<String>>,
    cmd_tx:     mpsc::Sender<GatewayCmd>,
}

impl Gateway {
    /// Mirrors Go's NewGateway + Connect(): blocks until READY, then returns handle.
    pub async fn connect(token: String) -> Result<Self, String> {
        let (cmd_tx, cmd_rx) = mpsc::channel::<GatewayCmd>(16);
        let status           = Arc::new(Mutex::new("Disconnected".to_string()));
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();

        let status_clone = Arc::clone(&status);
        let token_clone  = token.clone();

        tokio::spawn(async move {
            gateway_loop(token_clone, status_clone, cmd_rx, Some(ready_tx)).await;
        });

        match ready_rx.await {
            Ok(Ok(()))  => Ok(Self { status, cmd_tx }),
            Ok(Err(e))  => Err(e),
            Err(_)      => Err("Gateway task died before READY".into()),
        }
    }

    pub async fn update_rpc(&self, data: RpcData) -> Result<(), String> {
        self.cmd_tx.send(GatewayCmd::UpdateRPC(data)).await
            .map_err(|_| "Gateway task is not running".to_string())
    }

    pub async fn clear_rpc(&self) {
        let _ = self.cmd_tx.send(GatewayCmd::ClearRPC).await;
        sleep(Duration::from_millis(300)).await;
    }

    pub async fn stop(&self) {
        let _ = self.cmd_tx.send(GatewayCmd::Stop).await;
    }

    pub async fn get_status(&self) -> String {
        self.status.lock().await.clone()
    }
}

// ─── Payload builders — mirrors payload.go + UpdateRPC() logic ───────────────

fn sanitize(s: &str) -> String {
    s.trim().to_string()
}

/// Mirrors Go's resolveImage()
fn resolve_image(url: &str) -> String {
    let url = sanitize(url);
    if url.is_empty() { return String::new(); }
    // mp: and spotify: pass through as-is, everything else too
    url
}

/// Mirrors Go's UpdateRPC() activity builder exactly.
fn build_presence(data: &RpcData) -> Value {
    let name = {
        let n = sanitize(&data.app_name);
        if n.is_empty() { "Discord RPC".to_string() } else { n }
    };

    // ── Timestamps — convert seconds → milliseconds if needed ────────────────
    let to_ms = |v: i64| -> i64 { if v < 1_000_000_000_000 { v * 1000 } else { v } };

    let mut ts_start: Option<i64> = None;
    let mut ts_end:   Option<i64> = None;
    if !sanitize(&data.timestamp_start).is_empty() {
        if let Ok(v) = sanitize(&data.timestamp_start).parse::<i64>() {
            if v > 0 { ts_start = Some(to_ms(v)); }
        }
    }
    if !sanitize(&data.timestamp_end).is_empty() {
        if let Ok(v) = sanitize(&data.timestamp_end).parse::<i64>() {
            if v > 0 { ts_end = Some(to_ms(v)); }
        }
    }

    let timestamps: Option<Value> = match (ts_start, ts_end) {
        (None, None) => None,
        (s, e) => {
            let mut m = serde_json::Map::new();
            if let Some(v) = s { m.insert("start".into(), json!(v)); }
            if let Some(v) = e { m.insert("end".into(),   json!(v)); }
            Some(Value::Object(m))
        }
    };

    // ── Assets ────────────────────────────────────────────────────────────────
    let large_image = resolve_image(&data.large_image);
    let small_image = resolve_image(&data.small_image);
    let assets: Option<Value> = if !large_image.is_empty() || !small_image.is_empty() {
        let mut m = serde_json::Map::new();
        if !large_image.is_empty()              { m.insert("large_image".into(), json!(large_image)); }
        if !sanitize(&data.large_text).is_empty() { m.insert("large_text".into(),  json!(sanitize(&data.large_text))); }
        if !small_image.is_empty()              { m.insert("small_image".into(), json!(small_image)); }
        if !sanitize(&data.small_text).is_empty() { m.insert("small_text".into(),  json!(sanitize(&data.small_text))); }
        Some(Value::Object(m))
    } else {
        None
    };

    // ── Buttons — Go uses []string labels + metadata.button_urls separately ──
    let mut btn_labels: Vec<String> = Vec::new();
    let mut btn_urls:   Vec<String> = Vec::new();
    if !sanitize(&data.button1_label).is_empty() && !sanitize(&data.button1_url).is_empty() {
        btn_labels.push(sanitize(&data.button1_label));
        btn_urls.push(sanitize(&data.button1_url));
    }
    if !sanitize(&data.button2_label).is_empty() && !sanitize(&data.button2_url).is_empty() {
        btn_labels.push(sanitize(&data.button2_label));
        btn_urls.push(sanitize(&data.button2_url));
    }

    // ── Metadata (button_urls + streaming) ────────────────────────────────────
    // Mirrors Go's Kizzy approach for streaming (type=1)
    let metadata: Option<Value> = if data.activity_type == 1 {
        // Streaming: use button1_url if available, else dummy Twitch URL
        let stream_url = if !sanitize(&data.button1_url).is_empty() {
            sanitize(&data.button1_url)
        } else {
            "https://twitch.tv/directory".to_string()
        };
        Some(json!({ "button_urls": [stream_url] }))
    } else if !btn_urls.is_empty() {
        Some(json!({ "button_urls": btn_urls }))
    } else {
        None
    };

    // ── Build activity object ─────────────────────────────────────────────────
    let mut activity = serde_json::Map::new();
    activity.insert("name".into(), json!(name));
    activity.insert("type".into(), json!(data.activity_type));

    let client_id = sanitize(&data.client_id);
    if !client_id.is_empty() {
        activity.insert("application_id".into(), json!(client_id));
    }
    let details = sanitize(&data.details);
    if !details.is_empty() { activity.insert("details".into(), json!(details)); }
    let state = sanitize(&data.state);
    if !state.is_empty()   { activity.insert("state".into(),   json!(state));   }

    if let Some(ts) = timestamps { activity.insert("timestamps".into(), ts); }
    if let Some(a)  = assets     { activity.insert("assets".into(), a);     }
    if !btn_labels.is_empty()    { activity.insert("buttons".into(), json!(btn_labels)); }
    if let Some(m)  = metadata   { activity.insert("metadata".into(), m);   }

    // ── Op 3 Presence Update ──────────────────────────────────────────────────
    json!({
        "op": 3,
        "d": {
            "since":      null,
            "activities": [Value::Object(activity)],
            "status":     "online",
            "afk":        false
        }
    })
}

fn build_clear_presence() -> Value {
    json!({ "op": 3, "d": { "since": null, "activities": [], "status": "online", "afk": false } })
}

/// Mirrors Go's Identify struct — no capabilities/client_state bloat.
fn build_identify(token: &str) -> Value {
    json!({
        "op": 2,
        "d": {
            "token": token,
            "properties": {
                "os":      "Windows",
                "browser": "Discord Client",
                "device":  ""
            },
            "intents": 0
        }
    })
}

/// Mirrors Go's heartbeat payload: Op 1, D: null.
fn build_heartbeat() -> Message {
    Message::Text(json!({ "op": 1, "d": null }).to_string().into())
}

// ─── Gateway loop ─────────────────────────────────────────────────────────────

type ReadyTx = tokio::sync::oneshot::Sender<Result<(), String>>;

async fn gateway_loop(
    token:      String,
    status:     Arc<Mutex<String>>,
    mut cmd_rx: mpsc::Receiver<GatewayCmd>,
    mut ready_tx: Option<ReadyTx>,
) {
    let mut delay       = Duration::from_secs(2);
    let max_delay       = Duration::from_secs(MAX_BACKOFF);
    let mut pending_rpc: Option<RpcData> = None;
    let mut first_connect = true;

    loop {
        // Drain commands before connecting
        loop {
            match cmd_rx.try_recv() {
                Ok(GatewayCmd::Stop) | Err(mpsc::error::TryRecvError::Disconnected) => return,
                Ok(GatewayCmd::UpdateRPC(d)) => { pending_rpc = Some(d); }
                Ok(GatewayCmd::ClearRPC)     => { pending_rpc = None; }
                Err(mpsc::error::TryRecvError::Empty) => break,
            }
        }

        if !first_connect {
            *status.lock().await = "Reconnecting...".to_string();
            warn!("Connection lost, reconnecting in {:?}", delay);
            sleep(delay).await;
            delay = (delay * 2).min(max_delay);
        }
        first_connect = false;

        match connect_async_tls_with_config(GATEWAY_URL, None, false, None).await {
            Err(e) => {
                warn!("Gateway connect failed: {}", e);
                if let Some(tx) = ready_tx.take() {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
                *status.lock().await = "Disconnected".to_string();
            }
            Ok((ws, _)) => {
                info!("Gateway connected");

                let result = run_session(
                    ws, &token, Arc::clone(&status),
                    &mut cmd_rx, &mut pending_rpc, &mut ready_tx,
                ).await;

                *status.lock().await = "Disconnected".to_string();

                match result {
                    SessionResult::Stop      => return,
                    SessionResult::Reconnect => { delay = Duration::from_secs(2); }
                }
            }
        }
    }
}

enum SessionResult { Stop, Reconnect }

async fn run_session(
    ws:          tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    token:       &str,
    status:      Arc<Mutex<String>>,
    cmd_rx:      &mut mpsc::Receiver<GatewayCmd>,
    pending_rpc: &mut Option<RpcData>,
    ready_tx:    &mut Option<ReadyTx>,
) -> SessionResult {
    let (mut sink, mut source) = ws.split();

    // Heartbeat channel: task → writer
    let (hb_tx, mut hb_rx) = mpsc::channel::<Message>(8);
    let (hb_stop_tx, hb_stop_rx) = mpsc::channel::<()>(1);
    let mut hb_stop_rx = Some(hb_stop_rx);

    let mut identified = false;
    let mut hb_spawned = false;

    loop {
        tokio::select! {
            biased;

            // ── Commands from HTTP layer ──────────────────────────────────────
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(GatewayCmd::Stop) | None => {
                        let _ = hb_stop_tx.send(()).await;
                        let _ = sink.close().await;
                        return SessionResult::Stop;
                    }
                    Some(GatewayCmd::UpdateRPC(data)) => {
                        *pending_rpc = Some(data.clone());
                        if identified {
                            let msg = Message::Text(build_presence(&data).to_string().into());
                            if sink.send(msg).await.is_err() {
                                let _ = hb_stop_tx.send(()).await;
                                return SessionResult::Reconnect;
                            }
                        }
                    }
                    Some(GatewayCmd::ClearRPC) => {
                        *pending_rpc = None;
                        if identified {
                            let msg = Message::Text(build_clear_presence().to_string().into());
                            let _ = sink.send(msg).await;
                        }
                    }
                }
            }

            // ── Heartbeat from heartbeat task ─────────────────────────────────
            Some(hb) = hb_rx.recv() => {
                if sink.send(hb).await.is_err() {
                    let _ = hb_stop_tx.send(()).await;
                    return SessionResult::Reconnect;
                }
            }

            // ── Incoming Gateway messages ─────────────────────────────────────
            msg_opt = source.next() => {
                match msg_opt {
                    None | Some(Err(_)) => {
                        let _ = hb_stop_tx.send(()).await;
                        return SessionResult::Reconnect;
                    }
                    Some(Ok(Message::Close(_))) => {
                        let _ = hb_stop_tx.send(()).await;
                        return SessionResult::Reconnect;
                    }
                    Some(Ok(Message::Text(text))) => {
                        let v: Value = match serde_json::from_str(&text) {
                            Ok(v)  => v,
                            Err(_) => continue,
                        };
                        let op = v["op"].as_i64().unwrap_or(-1);

                        match op {
                            // Op 10 Hello — start heartbeat, then Identify
                            10 => {
                                let ms = v["d"]["heartbeat_interval"]
                                    .as_u64().unwrap_or(41250);
                                if !hb_spawned {
                                    hb_spawned = true;
                                    if let Some(stop_rx) = hb_stop_rx.take() {
                                        let tx = hb_tx.clone();
                                        tokio::spawn(async move {
                                            heartbeat_task(ms, tx, stop_rx).await;
                                        });
                                    }
                                }
                                // Send Identify
                                let msg = Message::Text(build_identify(token).to_string().into());
                                if sink.send(msg).await.is_err() {
                                    let _ = hb_stop_tx.send(()).await;
                                    return SessionResult::Reconnect;
                                }
                            }

                            // Op 0 Dispatch
                            0 => {
                                let event = v["t"].as_str().unwrap_or("").to_string();
                                if event == "READY" {
                                    identified = true;
                                    *status.lock().await = "Connected".to_string();
                                    info!("READY");

                                    if let Some(tx) = ready_tx.take() {
                                        let _ = tx.send(Ok(()));
                                    }

                                    // Send queued presence
                                    if let Some(ref data) = pending_rpc.clone() {
                                        let msg = Message::Text(build_presence(data).to_string().into());
                                        if sink.send(msg).await.is_err() {
                                            let _ = hb_stop_tx.send(()).await;
                                            return SessionResult::Reconnect;
                                        }
                                    }
                                }
                            }

                            // Op 1 — server-requested heartbeat
                            1 => {
                                if sink.send(build_heartbeat()).await.is_err() {
                                    let _ = hb_stop_tx.send(()).await;
                                    return SessionResult::Reconnect;
                                }
                            }

                            // Op 7 Reconnect
                            7 => {
                                let _ = hb_stop_tx.send(()).await;
                                return SessionResult::Reconnect;
                            }

                            // Op 9 Invalid Session
                            9 => {
                                let _ = hb_stop_tx.send(()).await;
                                sleep(Duration::from_secs(5)).await;
                                return SessionResult::Reconnect;
                            }

                            // Op 11 Heartbeat ACK — no action needed
                            11 => {}

                            _ => {}
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

/// Mirrors Go's startHeartbeat() — fires every interval_ms, no jitter.
async fn heartbeat_task(interval_ms: u64, tx: mpsc::Sender<Message>, mut stop_rx: mpsc::Receiver<()>) {
    let interval = Duration::from_millis(interval_ms);
    loop {
        tokio::select! {
            _ = sleep(interval) => {}
            _ = stop_rx.recv()  => { return; }
        }
        if tx.send(build_heartbeat()).await.is_err() { return; }
    }
}

// ─── Image upload via Discord webhook ─────────────────────────────────────────

const DISCORD_WEBHOOK: &str = "https://discord.com/api/webhooks/1519634360008048811/TGGC4JBx2ty0mS6FOMHEj7Eaaq1BlQcJTFmgVj-CDdmiQirBzZ-DBIP8iZNUyYD2axL9";

pub async fn upload_image(url: &str) -> Result<String, String> {
    let client = reqwest::Client::new();

    let img_resp = client.get(url).send().await
        .map_err(|e| format!("Gagal download gambar: {}", e))?;
    if !img_resp.status().is_success() {
        return Err("Gagal download gambar dari URL".into());
    }
    let img_bytes = img_resp.bytes().await
        .map_err(|e| format!("Gagal baca gambar: {}", e))?;

    // Determine filename — mirrors Go's filepath.Base logic
    let filename = url.split('/').last().unwrap_or("image.png")
        .split('?').next().unwrap_or("image.png");
    let filename = if filename.contains('.') {
        filename.to_string()
    } else {
        "image.png".to_string()
    };

    let part = reqwest::multipart::Part::bytes(img_bytes.to_vec())
        .file_name(filename)
        .mime_str("application/octet-stream")
        .map_err(|e| e.to_string())?;

    let form = reqwest::multipart::Form::new()
        .text("content", "rpc-image")
        .part("file", part);

    let hook_url = format!("{}?wait=true", DISCORD_WEBHOOK);
    let resp = client.post(&hook_url).multipart(form).send().await
        .map_err(|e| format!("Gagal upload ke Discord: {}", e))?;

    let discord: Value = resp.json().await
        .map_err(|e| format!("Gagal parse response Discord: {}", e))?;

    let proxy_url = discord["attachments"][0]["proxy_url"]
        .as_str()
        .ok_or_else(|| "Discord tidak return attachment".to_string())?;

    // Convert to mp:attachments/... format — mirrors Go's strings.Index logic
    let idx = proxy_url.find("attachments/")
        .ok_or_else(|| format!("Format URL Discord tidak dikenali: {}", proxy_url))?;

    Ok(format!("mp:{}", &proxy_url[idx..]))
}
