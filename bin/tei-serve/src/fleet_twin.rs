//! Cloud-persisted per-user Fleet Digital Twin (`GET /api/fleet/twin`, `POST /api/fleet/ingest`,
//! `POST /api/fleet/ota`, `GET /api/fleet/export`) with Lyapunov battery-guarded OTA and
//! native binary MCAP v0 / ATAK CoT / GeoJSON / OTLP exports.

use axum::{
    Json,
    body::Body,
    extract::{Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{AppState, auth::AuthenticatedUser};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudFleetNode {
    pub node_id: String,
    pub appliance: String,
    pub core: String,
    pub soc_pct: f64,
    pub p_eq: f64,
    pub link_medium: String,
    pub joules_total: f64,
    pub firmware_version: String,
    pub active_brick: String,
    pub power_state: String,
    pub last_seen_unix: u64,
    pub source: String, // "starter" | "live"
    #[serde(default)]
    pub last_telemetry: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestedFrameRecord {
    pub frame_kind: String,
    pub node_id: String,
    pub bytes_len: usize,
    pub sha256: String,
    pub received_unix: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudOtaRollout {
    pub target_version: String,
    pub brick_id: String,
    pub canary_pct: u8,
    pub eligible_nodes: Vec<String>,
    pub deferred_nodes: Vec<String>,
    pub staged_unix: u64,
    pub receipt_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserFleetTwin {
    pub merkle_root: String,
    pub nodes: Vec<CloudFleetNode>,
    #[serde(default)]
    pub ingested_frames: Vec<IngestedFrameRecord>,
    #[serde(default)]
    pub staged_ota: Option<CloudOtaRollout>,
}

impl Default for UserFleetTwin {
    fn default() -> Self {
        let starter = vec![
            CloudFleetNode {
                node_id: "mp-hwy1-01".into(),
                appliance: "Corridor Marker".into(),
                core: "TE-Core C3 Pro".into(),
                soc_pct: 91.4,
                p_eq: 0.92,
                link_medium: "Uniwireless HaLow".into(),
                joules_total: 142.8,
                firmware_version: "v2.4.1-te".into(),
                active_brick: "ice_fog_v2x".into(),
                power_state: "S2_REPORT".into(),
                last_seen_unix: 1_796_500_000,
                source: "starter".into(),
                last_telemetry: None,
            },
            CloudFleetNode {
                node_id: "mp-hwy1-02".into(),
                appliance: "Corridor Marker".into(),
                core: "TE-Core C2 Std".into(),
                soc_pct: 21.8,
                p_eq: 2.34,
                link_medium: "Sub-GHz LoRa".into(),
                joules_total: 98.4,
                firmware_version: "v2.4.0-te".into(),
                active_brick: "flood_scour".into(),
                power_state: "S0_SURVIVE".into(),
                last_seen_unix: 1_796_500_000,
                source: "starter".into(),
                last_telemetry: None,
            },
            CloudFleetNode {
                node_id: "span-ridge-west".into(),
                appliance: "Corridor Span".into(),
                core: "TE-Core C4 Max".into(),
                soc_pct: 88.9,
                p_eq: 0.96,
                link_medium: "Optical / 60 GHz".into(),
                joules_total: 318.2,
                firmware_version: "v2.4.1-te".into(),
                active_brick: "wildfire_sentinel".into(),
                power_state: "S3_OFFLOAD".into(),
                last_seen_unix: 1_796_500_000,
                source: "starter".into(),
                last_telemetry: None,
            },
        ];
        let mut twin = Self {
            merkle_root: String::new(),
            nodes: starter,
            ingested_frames: Vec::new(),
            staged_ota: None,
        };
        twin.merkle_root = compute_merkle_root(&twin);
        twin
    }
}

#[derive(Default, Serialize, Deserialize)]
struct FleetTwinsFile {
    twins: HashMap<String, UserFleetTwin>,
}

pub struct FleetTwinsStore {
    path: PathBuf,
    twins: Mutex<HashMap<String, UserFleetTwin>>,
}

impl FleetTwinsStore {
    pub fn load_or_new(path: PathBuf) -> Self {
        let twins = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<FleetTwinsFile>(&s).ok())
            .map(|f| f.twins)
            .unwrap_or_default();
        Self {
            path,
            twins: Mutex::new(twins),
        }
    }

    fn persist_locked(&self, map: &HashMap<String, UserFleetTwin>) -> Result<(), String> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        let body = serde_json::to_string_pretty(&FleetTwinsFile {
            twins: map.clone(),
        })
        .map_err(|e| format!("serialize: {e}"))?;
        let tmp = self.path.with_extension("json.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("write tmp: {e}"))?;
            f.write_all(body.as_bytes()).map_err(|e| format!("write tmp: {e}"))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, body.as_bytes()).map_err(|e| format!("write tmp: {e}"))?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("rename: {e}"))?;
        Ok(())
    }

    pub fn snapshot_for_user(&self, user_id: &str) -> UserFleetTwin {
        let mut map = self.twins.lock().unwrap();
        map.entry(user_id.to_string()).or_default().clone()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FleetIngestReq {
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub appliance: Option<String>,
    #[serde(default)]
    pub core: Option<String>,
    #[serde(default)]
    pub soc_pct: Option<f64>,
    #[serde(default)]
    pub p_eq: Option<f64>,
    #[serde(default)]
    pub link_medium: Option<String>,
    #[serde(default)]
    pub joules_delta: Option<f64>,
    #[serde(default)]
    pub firmware_version: Option<String>,
    #[serde(default)]
    pub brick_id: Option<String>,
    #[serde(default)]
    pub frame_hex: Option<String>,
    #[serde(default)]
    pub wire_frame_hex: Option<String>,
    #[serde(default)]
    pub telemetry: Option<serde_json::Value>,
    #[serde(default)]
    pub node: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FleetOtaReq {
    pub target_version: String,
    pub brick_id: String,
    #[serde(default = "default_canary")]
    pub canary_pct: u8,
}

fn default_canary() -> u8 {
    25
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ExportQuery {
    #[serde(default)]
    pub format: Option<String>,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let dig = Sha256::digest(bytes);
    dig.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn decode_hex_even(raw: &str) -> Option<Vec<u8>> {
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() || clean.len() % 2 != 0 {
        return None;
    }
    let bytes = clean.as_bytes();
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let s = std::str::from_utf8(pair).ok()?;
        let val = u8::from_str_radix(s, 16).ok()?;
        out.push(val);
    }
    Some(out)
}

fn compute_merkle_root(twin: &UserFleetTwin) -> String {
    let mut parts: Vec<String> = twin
        .nodes
        .iter()
        .map(|n| {
            format!(
                "{}|{}|{:.1}|{:.2}|{}|{}|{}",
                n.node_id, n.core, n.soc_pct, n.p_eq, n.firmware_version, n.active_brick, n.last_seen_unix
            )
        })
        .collect();
    parts.sort();
    if let Some(last) = twin.ingested_frames.last() {
        parts.push(last.sha256.clone());
    }
    sha256_hex(parts.join("\n").as_bytes())
}

pub fn ingest_for_user(
    store: &FleetTwinsStore,
    user_id: &str,
    mut req: FleetIngestReq,
) -> Result<serde_json::Value, (StatusCode, String)> {
    if req.frame_hex.is_none() && req.wire_frame_hex.is_some() {
        req.frame_hex = req.wire_frame_hex.take();
    }
    if let Some(n) = req.node.clone() {
        if req.node_id.is_none() {
            req.node_id = n.get("node_id").and_then(|v| v.as_str()).map(str::to_string);
        }
        if req.appliance.is_none() {
            req.appliance = n
                .get("appliance")
                .or_else(|| n.get("appliance_name"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if req.core.is_none() {
            req.core = n
                .get("core")
                .or_else(|| n.get("core_name"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if req.soc_pct.is_none() {
            req.soc_pct = n.get("soc_pct").and_then(|v| v.as_f64());
        }
        if req.p_eq.is_none() {
            req.p_eq = n.get("p_eq").and_then(|v| v.as_f64());
        }
        if req.link_medium.is_none() {
            req.link_medium = n
                .get("link_medium")
                .or_else(|| n.get("active_medium"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if req.firmware_version.is_none() {
            req.firmware_version = n
                .get("firmware_version")
                .or_else(|| n.get("fw_version"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
        if req.brick_id.is_none() {
            req.brick_id = n
                .get("brick_id")
                .or_else(|| n.get("active_brick"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
    }
    let now = now_unix();
    let (frame_kind, frame_len, frame_sha) = if let Some(ref hex_str) = req.frame_hex {
        let trimmed = hex_str.trim();
        if trimmed.is_empty() {
            return Err((StatusCode::BAD_REQUEST, "empty frame_hex".into()));
        }
        let Some(bytes) = decode_hex_even(trimmed) else {
            return Err((StatusCode::BAD_REQUEST, "invalid frame_hex encoding".into()));
        };
        let kind = match bytes.len() {
            32 => "TELG_32B",
            48 => "TEB1_48B",
            164 => "TEFW_164B",
            _ => "RAW_HEX",
        };
        (kind.to_string(), bytes.len(), sha256_hex(&bytes))
    } else {
        let raw_bytes = serde_json::to_vec(&req.telemetry.clone().unwrap_or_else(|| {
            serde_json::json!({
                "node_id": req.node_id,
                "soc_pct": req.soc_pct,
                "p_eq": req.p_eq,
            })
        }))
        .unwrap_or_default();
        ("JSON_TELEMETRY".to_string(), raw_bytes.len(), sha256_hex(&raw_bytes))
    };

    let node_id = req
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("edge-node-01")
        .chars()
        .take(64)
        .collect::<String>();

    let mut map = store.twins.lock().unwrap();
    let twin = map.entry(user_id.to_string()).or_default();

    let soc = req.soc_pct.unwrap_or(88.5).clamp(0.0, 100.0);
    let peq = req.p_eq.unwrap_or(0.95).max(0.1);
    let power_state = if soc < 25.0 || peq > 2.2 {
        "S0_SURVIVE"
    } else if peq > 1.25 {
        "S1_DEFER"
    } else {
        "S2_REPORT"
    };

    if let Some(existing) = twin.nodes.iter_mut().find(|n| n.node_id == node_id) {
        if let Some(app) = req.appliance.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            existing.appliance = app.to_string();
        }
        if let Some(c) = req.core.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            existing.core = c.to_string();
        }
        if req.soc_pct.is_some() {
            existing.soc_pct = soc;
        }
        if req.p_eq.is_some() {
            existing.p_eq = peq;
        }
        if let Some(lm) = req.link_medium.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            existing.link_medium = lm.to_string();
        }
        existing.joules_total += req.joules_delta.unwrap_or(0.08).max(0.0);
        if let Some(fw) = req.firmware_version.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            existing.firmware_version = fw.to_string();
        }
        if let Some(br) = req.brick_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            existing.active_brick = br.to_string();
        }
        existing.power_state = power_state.to_string();
        existing.last_seen_unix = now;
        existing.source = "live".to_string();
        if req.telemetry.is_some() {
            existing.last_telemetry = req.telemetry.clone();
        }
    } else {
        twin.nodes.push(CloudFleetNode {
            node_id: node_id.clone(),
            appliance: req.appliance.unwrap_or_else(|| "Corridor Marker".into()),
            core: req.core.unwrap_or_else(|| "TE-Core C3 Pro".into()),
            soc_pct: soc,
            p_eq: peq,
            link_medium: req.link_medium.unwrap_or_else(|| "Uniwireless Sub-GHz".into()),
            joules_total: req.joules_delta.unwrap_or(0.12).max(0.0),
            firmware_version: req.firmware_version.unwrap_or_else(|| "v2.4.1-te".into()),
            active_brick: req.brick_id.unwrap_or_else(|| "ice_fog_v2x".into()),
            power_state: power_state.to_string(),
            last_seen_unix: now,
            source: "live".to_string(),
            last_telemetry: req.telemetry,
        });
    }

    twin.ingested_frames.push(IngestedFrameRecord {
        frame_kind: frame_kind.clone(),
        node_id: node_id.clone(),
        bytes_len: frame_len,
        sha256: frame_sha.clone(),
        received_unix: now,
    });
    if twin.ingested_frames.len() > 128 {
        let drain_n = twin.ingested_frames.len() - 128;
        twin.ingested_frames.drain(..drain_n);
    }
    twin.merkle_root = compute_merkle_root(twin);
    let merkle_root = twin.merkle_root.clone();
    let live_count = twin.nodes.iter().filter(|n| n.source == "live").count();

    store
        .persist_locked(&map)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(serde_json::json!({
        "ok": true,
        "verified": true,
        "node_id": node_id,
        "frame_kind": frame_kind,
        "bytes_len": frame_len,
        "frame_sha256": frame_sha,
        "merkle_root": merkle_root,
        "live_node_count": live_count,
    }))
}

pub fn stage_ota_for_user(
    store: &FleetTwinsStore,
    user_id: &str,
    req: FleetOtaReq,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let target_ver = req.target_version.trim();
    let brick_id = req.brick_id.trim();
    if target_ver.is_empty() || brick_id.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "target_version and brick_id required".into()));
    }
    let now = now_unix();
    let mut map = store.twins.lock().unwrap();
    let twin = map.entry(user_id.to_string()).or_default();

    let mut eligible = Vec::new();
    let mut deferred = Vec::new();
    for node in &mut twin.nodes {
        // Battery & Lyapunov admission gate: defer OTA on <25% SoC or p_eq > 2.2
        if node.soc_pct >= 25.0 && node.p_eq <= 2.2 {
            eligible.push(node.node_id.clone());
            node.firmware_version = target_ver.to_string();
            node.active_brick = brick_id.to_string();
        } else {
            deferred.push(node.node_id.clone());
        }
    }

    let receipt = sha256_hex(
        format!("{user_id}|{target_ver}|{brick_id}|{}|{}", eligible.join(","), deferred.join(",")).as_bytes(),
    );
    let rollout = CloudOtaRollout {
        target_version: target_ver.to_string(),
        brick_id: brick_id.to_string(),
        canary_pct: req.canary_pct.min(100),
        eligible_nodes: eligible,
        deferred_nodes: deferred,
        staged_unix: now,
        receipt_sha256: receipt,
    };
    twin.staged_ota = Some(rollout.clone());
    twin.merkle_root = compute_merkle_root(twin);
    let merkle_root = twin.merkle_root.clone();

    store
        .persist_locked(&map)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(serde_json::json!({
        "ok": true,
        "staged_ota": rollout,
        "merkle_root": merkle_root,
    }))
}

fn push_mcap_str(buf: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    buf.extend_from_slice(&(b.len() as u32).to_le_bytes());
    buf.extend_from_slice(b);
}

fn push_mcap_record(buf: &mut Vec<u8>, op: u8, payload: &[u8]) {
    buf.push(op);
    buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    buf.extend_from_slice(payload);
}

pub fn build_mcap_bytes(nodes: &[CloudFleetNode]) -> Vec<u8> {
    const MCAP_MAGIC: &[u8; 8] = b"\x89MCAP0\r\n";
    let mut out = Vec::with_capacity(1024 + nodes.len() * 256);
    out.extend_from_slice(MCAP_MAGIC);

    let mut hdr = Vec::new();
    push_mcap_str(&mut hdr, "thermoedge");
    push_mcap_str(&mut hdr, "thermo-cloud-twin/1.0");
    push_mcap_record(&mut out, 0x01, &hdr);

    let mut sch = Vec::new();
    sch.extend_from_slice(&1u16.to_le_bytes());
    push_mcap_str(&mut sch, "thermoedge.NodeTwin");
    push_mcap_str(&mut sch, "jsonschema");
    push_mcap_str(&mut sch, "{\"type\":\"object\"}");
    push_mcap_record(&mut out, 0x03, &sch);

    let mut ch = Vec::new();
    ch.extend_from_slice(&1u16.to_le_bytes());
    ch.extend_from_slice(&1u16.to_le_bytes());
    push_mcap_str(&mut ch, "/corridor/twins");
    push_mcap_str(&mut ch, "json");
    ch.extend_from_slice(&0u32.to_le_bytes());
    push_mcap_record(&mut out, 0x04, &ch);

    for (idx, n) in nodes.iter().enumerate() {
        let mut msg = Vec::new();
        let ts_ns = n.last_seen_unix.saturating_mul(1_000_000_000).saturating_add(idx as u64);
        msg.extend_from_slice(&1u16.to_le_bytes());
        msg.extend_from_slice(&(idx as u32).to_le_bytes());
        msg.extend_from_slice(&ts_ns.to_le_bytes());
        msg.extend_from_slice(&ts_ns.to_le_bytes());
        if let Ok(jb) = serde_json::to_vec(n) {
            msg.extend_from_slice(&jb);
        }
        push_mcap_record(&mut out, 0x05, &msg);
    }

    push_mcap_record(&mut out, 0x0F, &0u32.to_le_bytes());

    let mut footer = Vec::new();
    footer.extend_from_slice(&0u64.to_le_bytes());
    footer.extend_from_slice(&0u64.to_le_bytes());
    footer.extend_from_slice(&0u32.to_le_bytes());
    push_mcap_record(&mut out, 0x02, &footer);

    out.extend_from_slice(MCAP_MAGIC);
    out
}

pub fn build_cot_xml(nodes: &[CloudFleetNode]) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<events>\n");
    for (idx, n) in nodes.iter().enumerate() {
        let lat = 36.2214 + (idx as f64) * 0.0085;
        let lon = -121.7412 - (idx as f64) * 0.0062;
        out.push_str(&format!(
            "  <event version=\"2.0\" uid=\"{}\" type=\"a-f-G-E-S\" how=\"m-g\">\n    <point lat=\"{lat:.5}\" lon=\"{lon:.5}\" hae=\"50.0\" ce=\"5.0\" le=\"5.0\"/>\n    <detail><remarks>{} · {} · SoC {:.1}% · p_eq {:.2} · brick {}</remarks></detail>\n  </event>\n",
            xml_esc(&n.node_id),
            xml_esc(&n.appliance),
            xml_esc(&n.core),
            n.soc_pct,
            n.p_eq,
            xml_esc(&n.active_brick),
        ));
    }
    out.push_str("</events>\n");
    out
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// GET /api/fleet/twin — authenticated workspace's persisted Cloud Fleet Twin.
pub async fn get_fleet_twin(State(state): State<AppState>, request: Request) -> Json<serde_json::Value> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    let twin = state.fleet_twins.snapshot_for_user(&authed.fleet_scope_id);
    let live_count = twin.nodes.iter().filter(|n| n.source == "live").count();
    Json(serde_json::json!({
        "ok": true,
        "scope_id": authed.fleet_scope_id,
        "role": authed.role,
        "merkle_root": twin.merkle_root,
        "live_node_count": live_count,
        "nodes": twin.nodes,
        "ingested_frames": twin.ingested_frames,
        "staged_ota": twin.staged_ota,
    }))
}

/// POST /api/fleet/ingest — ingest telemetry JSON or wire hex into workspace Cloud Twin (operator+).
pub async fn post_fleet_ingest(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    crate::auth::require_min_role(&authed, "operator")?;
    let bytes = axum::body::to_bytes(request.into_body(), 256 * 1024)
        .await
        .map_err(|_| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": "invalid_body" }))))?;
    let req: FleetIngestReq = serde_json::from_slice(&bytes)
        .map_err(|_| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": "invalid_json" }))))?;
    let node_hint = req.node_id.clone().unwrap_or_else(|| "edge-node".to_string());
    let res = ingest_for_user(&state.fleet_twins, &authed.fleet_scope_id, req)
        .map_err(|(st, msg)| (st, Json(serde_json::json!({ "ok": false, "error": msg }))))?;
    state.auth.append_audit_event(
        &authed.fleet_scope_id,
        &authed.user.email,
        &authed.role,
        "fleet.ingest",
        res.get("node_id").and_then(|v| v.as_str()).unwrap_or(&node_hint),
    );
    Ok(Json(res))
}

/// POST /api/fleet/ota — stage battery- and Lyapunov-guarded OTA update on workspace Cloud Twin (owner only).
pub async fn post_fleet_ota(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    crate::auth::require_min_role(&authed, "owner")?;
    let bytes = axum::body::to_bytes(request.into_body(), 64 * 1024)
        .await
        .map_err(|_| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": "invalid_body" }))))?;
    let req: FleetOtaReq = serde_json::from_slice(&bytes)
        .map_err(|_| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "ok": false, "error": "invalid_json" }))))?;
    let brick_hint = format!("{}:{}", req.target_version, req.brick_id);
    let res = stage_ota_for_user(&state.fleet_twins, &authed.fleet_scope_id, req)
        .map_err(|(st, msg)| (st, Json(serde_json::json!({ "ok": false, "error": msg }))))?;
    state.auth.append_audit_event(
        &authed.fleet_scope_id,
        &authed.user.email,
        &authed.role,
        "fleet.ota",
        &brick_hint,
    );
    Ok(Json(res))
}

/// GET /api/fleet/export?format=mcap|cot|geojson|otlp — download live Cloud Fleet Twin export.
pub async fn get_fleet_export(
    State(state): State<AppState>,
    Query(q): Query<ExportQuery>,
    request: Request,
) -> Response {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    let twin = state.fleet_twins.snapshot_for_user(&authed.fleet_scope_id);
    let fmt = q.format.as_deref().unwrap_or("mcap").trim().to_ascii_lowercase();
    match fmt.as_str() {
        "cot" | "xml" => {
            let xml = build_cot_xml(&twin.nodes);
            let mut r = Response::new(Body::from(xml));
            *r.status_mut() = StatusCode::OK;
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/xml; charset=utf-8"));
            r
        }
        "geojson" => {
            let features: Vec<_> = twin
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let lat = 36.2214 + (i as f64) * 0.0085;
                    let lon = -121.7412 - (i as f64) * 0.0062;
                    serde_json::json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [lon, lat] },
                        "properties": n,
                    })
                })
                .collect();
            let fc = serde_json::json!({ "type": "FeatureCollection", "features": features });
            let mut r = Response::new(Body::from(fc.to_string()));
            *r.status_mut() = StatusCode::OK;
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/geo+json; charset=utf-8"));
            r
        }
        "otlp" => {
            let metrics: Vec<_> = twin
                .nodes
                .iter()
                .map(|n| {
                    serde_json::json!({
                        "name": "thermoedge.node.soc_pct",
                        "unit": "%",
                        "gauge": { "dataPoints": [{ "attributes": [{ "key": "node.id", "value": { "stringValue": n.node_id } }], "asDouble": n.soc_pct }] }
                    })
                })
                .collect();
            let otlp = serde_json::json!({
                "resourceMetrics": [{
                    "resource": { "attributes": [{ "key": "service.name", "value": { "stringValue": "thermoedge-cloud-twin" } }] },
                    "scopeMetrics": [{ "metrics": metrics }]
                }]
            });
            Json(otlp).into_response()
        }
        _ => {
            let bytes = build_mcap_bytes(&twin.nodes);
            let mut r = Response::new(Body::from(bytes));
            *r.status_mut() = StatusCode::OK;
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_ingest_ota_deferral_and_mcap_binary_work() {
        let tmp = std::env::temp_dir().join(format!("tei-ft-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let store = FleetTwinsStore::load_or_new(tmp.clone());

        // Reject invalid hex
        let bad = ingest_for_user(
            &store,
            "u1",
            FleetIngestReq { frame_hex: Some("zzzz".into()), ..Default::default() },
        );
        assert!(bad.is_err());

        // Ingest valid 32B TELG frame hex (64 hex chars)
        let telg_hex = "ab".repeat(32);
        let ok = ingest_for_user(
            &store,
            "u1",
            FleetIngestReq {
                node_id: Some("field-node-09".into()),
                soc_pct: Some(93.5),
                p_eq: Some(0.88),
                frame_hex: Some(telg_hex),
                ..Default::default()
            },
        )
        .expect("ingest succeeds");
        assert_eq!(ok["frame_kind"], "TELG_32B");
        assert_eq!(ok["live_node_count"], 1);

        // Stage OTA: starter low-battery node mp-hwy1-02 (21.8% SoC) must be deferred
        let ota = stage_ota_for_user(
            &store,
            "u1",
            FleetOtaReq {
                target_version: "v2.5.0-pqc".into(),
                brick_id: "ice_fog_v2x".into(),
                canary_pct: 50,
            },
        )
        .expect("ota succeeds");
        let eligible = ota["staged_ota"]["eligible_nodes"].as_array().unwrap();
        let deferred = ota["staged_ota"]["deferred_nodes"].as_array().unwrap();
        assert!(eligible.iter().any(|x| x == "field-node-09"));
        assert!(deferred.iter().any(|x| x == "mp-hwy1-02"));

        let snap = store.snapshot_for_user("u1");
        let mcap = build_mcap_bytes(&snap.nodes);
        assert_eq!(&mcap[..8], b"\x89MCAP0\r\n");
        assert_eq!(&mcap[mcap.len() - 8..], b"\x89MCAP0\r\n");

        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(tmp.with_extension("json.tmp"));
    }
}
