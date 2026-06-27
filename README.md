# ClaudiaRPC

> Custom Discord Rich Presence via Gateway — written in Rust.

ClaudiaRPC is a self-hosted web application that lets you set fully custom Discord Rich Presence on your account using the Discord Gateway v10 WebSocket protocol. It exposes a clean browser-based UI and a REST API backend built with [Axum](https://github.com/tokio-rs/axum) and [Tokio](https://tokio.rs/).

---

## Features

- **Real-time Rich Presence** — connects directly to the Discord Gateway (v10) as a user client
- **Full activity customization** — name, details, state, large/small images, timestamps, buttons
- **All activity types** — Playing, Streaming (Kizzy approach), Listening, Watching, Competing
- **Image hosting** — upload any image URL to Discord CDN via webhook, returns `mp:attachments/...` format
- **Profile management** — save, load, export, and import named profiles as JSON
- **Persistent storage** — profiles and last-used profile survive container restarts
- **Auto-reconnect** — exponential backoff reconnection on gateway disconnect
- **Live preview** — real-time Discord card preview in the browser UI

---

## Tech Stack

| Layer | Technology |
|---|---|
| Async runtime | Tokio (multi-threaded) |
| HTTP server | Axum 0.7 |
| WebSocket client | tokio-tungstenite + native-tls |
| Serialization | serde + serde_json |
| HTTP client | reqwest |
| Frontend | Vanilla JS + HTML + CSS (no framework) |

---

## Project Structure

```
claudia-rpc/
├── src/
│   ├── main.rs        # Axum router, HTTP handlers, app state
│   ├── gateway.rs     # Discord Gateway v10 WebSocket client + image upload
│   ├── session.rs     # Thread-safe session manager (token → Gateway)
│   ├── models.rs      # Request/response data types
│   └── error.rs       # Unified error type
├── static/
│   ├── index.html     # Frontend UI
│   ├── app.js         # Frontend logic
│   ├── style.css      # Styles
│   └── logo.svg       # Logo
├── Dockerfile
├── docker-compose.yml
└── Cargo.toml
```

---

## Requirements

### Native (Termux / Linux)

- Rust 1.75+ (`rustup` recommended)
- OpenSSL development libraries
- pkg-config

### Docker

- Docker 20.10+
- Docker Compose v2+

---

## Getting Started

### Option 1 — Native Build

```bash
# Install dependencies (Termux)
pkg install rust openssl pkg-config

# Install dependencies (Debian/Ubuntu)
sudo apt install build-essential pkg-config libssl-dev

# Clone and build
git clone https://github.com/Zaineedyou/ClaudiaRPC
cd ClaudiaRPC
cargo build --release

# Run
./target/release/claudia-rpc
```

Open [http://localhost:8080](http://localhost:8080) in your browser.

### Option 2 — Docker

```bash
# Build and run
docker build -t claudia-rpc .
docker run -p 8080:8080 -v $(pwd)/data:/app/data claudia-rpc
```

### Option 3 — Docker Compose (recommended)

```bash
docker compose up -d
```

Open [http://localhost:8080](http://localhost:8080) in your browser.

```bash
# View logs
docker compose logs -f

# Stop
docker compose down
```

---

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `PORT` | `8080` | HTTP server port |
| `RUST_LOG` | `claudia_rpc=info` | Log level (`debug`, `info`, `warn`, `error`) |

---

## API Reference

All endpoints return `application/json`.

### RPC

| Method | Endpoint | Description |
|---|---|---|
| `POST` | `/api/rpc/start` | Connect to Discord Gateway and set Rich Presence |
| `POST` | `/api/rpc/stop` | Clear presence and disconnect |
| `GET` | `/api/rpc/status?token=` | Poll connection status |

**POST `/api/rpc/start` — Request body:**
```json
{
  "token": "your_discord_token",
  "app_name": "My App",
  "client_id": "1234567890",
  "type": 0,
  "details": "Playing something",
  "state": "In a match",
  "large_image": "mp:attachments/...",
  "large_text": "Hover text",
  "small_image": "",
  "small_text": "",
  "timestamp_start": "1700000000",
  "timestamp_end": "",
  "button1_label": "Visit",
  "button1_url": "https://example.com",
  "button2_label": "",
  "button2_url": ""
}
```

**Activity types:** `0` Playing · `1` Streaming · `2` Listening · `3` Watching · `5` Competing

**GET `/api/rpc/status` — Response:**
```json
{ "active": true, "status": "Connected" }
```
Status values: `"Connected"` · `"Disconnected"` · `"Reconnecting..."`

---

### Image Upload

| Method | Endpoint | Description |
|---|---|---|
| `POST` | `/api/image` | Upload image URL to Discord CDN |
| `GET` | `/api/proxy-image?url=` | Proxy Discord CDN image (CORS bypass) |

**POST `/api/image` — Request body:**
```json
{ "url": "https://i.imgur.com/example.png" }
```

**Response:**
```json
{ "url": "mp:attachments/1234/5678/image.png" }
```

---

### Profiles

| Method | Endpoint | Description |
|---|---|---|
| `GET` | `/api/profiles` | List all saved profiles |
| `POST` | `/api/profiles` | Save a profile |
| `DELETE` | `/api/profiles/:name` | Delete a profile |
| `GET` | `/api/profiles/last` | Get last used profile name |
| `POST` | `/api/profiles/last` | Set last used profile name |

**GET `/api/profiles` — Response:**
```json
{
  "My Profile": { "app_name": "...", "details": "...", ... },
  "Another Profile": { ... }
}
```

**POST `/api/profiles` — Request body:**
```json
{
  "name": "My Profile",
  "data": { "app_name": "...", "details": "...", ... }
}
```

---

## Data Persistence

Profiles and the last-used profile are stored in the `data/` directory:

```
data/
├── profiles.json       # All saved profiles
└── last_profile.txt    # Last selected profile name
```

When running with Docker Compose, this directory is mounted as a volume so data persists across container restarts and rebuilds.

---

## Gateway Implementation Notes

- Connects to `wss://gateway.discord.gg/?v=10&encoding=json`
- Sends Op 2 Identify with user token on connection
- Maintains heartbeat loop (interval from Op 10 Hello)
- Sends Op 3 Presence Update immediately after READY event
- Buttons use Discord's internal format: `buttons: ["Label"]` + `metadata.button_urls: ["url"]`
- Streaming (type 1) uses the Kizzy approach for purple status indicator
- Timestamps are automatically converted from Unix seconds to milliseconds
- Reconnects with exponential backoff (2s → 4s → 8s ... max 30s)

---

## Security Notice

> **This application uses your Discord user token.** Your token is held in memory only for the duration of the session and is never written to disk. However, treat your token like a password — do not share it and do not expose this service to the public internet without authentication.

---

## License

MIT © [Claudia](https://github.com/Zaineedyou)
