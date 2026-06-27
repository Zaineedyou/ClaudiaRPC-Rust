# ── Stage 1: Builder ──────────────────────────────────────────────────────────
FROM rust:1.82-slim-bookworm AS builder

# Install dependencies for native-tls (OpenSSL) and reqwest
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Cache dependencies first — copy manifests only
COPY Cargo.toml Cargo.lock* ./

# Create a dummy main.rs so cargo can fetch + compile deps without our source
RUN mkdir src && echo "fn main() {}" > src/main.rs
RUN cargo build --release
RUN rm -rf src

# Now copy real source and build
COPY src ./src
# Touch main.rs so cargo knows it changed
RUN touch src/main.rs
RUN cargo build --release

# ── Stage 2: Runtime ──────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

# Only need OpenSSL runtime libs + CA certs (for TLS to Discord)
RUN apt-get update && apt-get install -y \
    libssl3 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Copy binary from builder
COPY --from=builder /app/target/release/claudia-rpc ./claudia-rpc

# Copy static files
COPY static ./static

# Profiles and last_profile are persisted here
# Mount a volume to /app if you want persistence across container restarts
VOLUME ["/app"]

EXPOSE 8080

ENV RUST_LOG=claudia_rpc=info,tower_http=info

CMD ["./claudia-rpc"]
