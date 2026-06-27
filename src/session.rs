//! Mirrors Go's session.SessionManager exactly.
//! - token → Gateway map with RwLock
//! - Add() closes existing session before replacing

use std::collections::HashMap;
use tokio::sync::RwLock;
use crate::gateway::Gateway;

pub struct SessionManager {
    sessions: RwLock<HashMap<String, Gateway>>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self { sessions: RwLock::new(HashMap::new()) }
    }

    /// Mirrors Go's Get() — returns clone of handle if exists.
    pub async fn get(&self, token: &str) -> Option<Gateway> {
        self.sessions.read().await.get(token).cloned()
    }

    /// Mirrors Go's Add() — closes existing session first if token already exists.
    pub async fn add(&self, token: String, gw: Gateway) {
        let mut guard = self.sessions.write().await;
        if let Some(existing) = guard.get(&token) {
            existing.stop().await;
        }
        guard.insert(token, gw);
    }

    /// Mirrors Go's Remove() — calls Close() then removes from map.
    pub async fn remove(&self, token: &str) {
        let mut guard = self.sessions.write().await;
        if let Some(gw) = guard.remove(token) {
            gw.stop().await;
        }
    }
}
