//! Passwordless authentication (WebAuthn FIDO2 P-256 Passkeys + Email Magic Link /
//! 6-digit OTP via Resend), Personal Access Tokens, Per-User Workspaces, and
//! Connected External Portals (GitHub, Gmail, Dropbox, Google Drive, Slack, S3/R2,
//! Custom) for `tei-serve`.

use axum::{
    Json,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use fips203::ml_kem_768;
use fips203::traits::{Decaps as _, Encaps as _, KeyGen as _, SerDes as _};
use fips204::ml_dsa_65;
use fips204::traits::{KeyGen as _, Signer as _, Verifier as _};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::AppState;

const SESSION_TTL_SECS: u64 = 30 * 24 * 60 * 60;
const CHALLENGE_TTL_SECS: u64 = 10 * 60;
const SESSION_COOKIE_NAME: &str = "tei_session";

const STARTER_CORRIDOR_KDL: &str = r#"corridor "ca_hwy1_bigsur" {
  region "coastal_temperate"
  dark-store-days 14
  trust-domain "pqc_ml_dsa_65"

  node "mp-44-bluff" appliance="marker" core="te_core_c3_pro" {
    pods "pod_wx" "pod_radar"
    location lat=36.2214 lon=-121.7412 alt-m=94.0
    mount "dot_guardrail_post"
  }

  node "lum-07-harbor" appliance="bulb" core="te_core_c2_standard" {
    pods "pod_sight"
    location lat=36.2450 lon=-121.7681 alt-m=18.0
  }

  link "bluff_to_harbor" endpoints="mp-44-bluff,lum-07-harbor" {
    policy "all_path_pareto"
    ridge-m 32.0
    sla-max-s 5.0
  }
}
"#;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PasskeyCredential {
    pub cred_id: String,
    pub public_key_sec1_hex: String,
    #[serde(default)]
    pub sign_count: u32,
    #[serde(default = "default_passkey_label")]
    pub label: String,
    pub created_at_unix: u64,
}

fn default_passkey_label() -> String {
    "Passkey".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortalConnection {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub target: String,
    pub auth_kind: String,
    pub credential_secret: String,
    pub credential_masked: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub status: String,
    #[serde(default)]
    pub last_synced_unix: Option<u64>,
    #[serde(default)]
    pub last_sync_digest: Option<String>,
    pub created_at_unix: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicPortalConnection {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub target: String,
    pub auth_kind: String,
    pub credential_masked: String,
    pub scopes: Vec<String>,
    pub status: String,
    pub last_synced_unix: Option<u64>,
    pub last_sync_digest: Option<String>,
    pub created_at_unix: u64,
}

impl From<&PortalConnection> for PublicPortalConnection {
    fn from(p: &PortalConnection) -> Self {
        Self {
            id: p.id.clone(),
            provider: p.provider.clone(),
            display_name: p.display_name.clone(),
            target: p.target.clone(),
            auth_kind: p.auth_kind.clone(),
            credential_masked: p.credential_masked.clone(),
            scopes: p.scopes.clone(),
            status: p.status.clone(),
            last_synced_unix: p.last_synced_unix,
            last_sync_digest: p.last_sync_digest.clone(),
            created_at_unix: p.created_at_unix,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApiTokenMeta {
    pub id: String,
    pub label: String,
    pub token_prefix: String,
    pub token_sha256_hex: String,
    #[serde(default = "default_pat_role")]
    pub role: String,
    pub created_at_unix: u64,
}

fn default_pat_role() -> String {
    "owner".to_string()
}

pub fn normalize_rbac_role(raw: Option<&str>) -> Option<&'static str> {
    match raw.unwrap_or("owner").trim().to_ascii_lowercase().as_str() {
        "owner" => Some("owner"),
        "operator" => Some("operator"),
        "auditor" => Some("auditor"),
        _ => None,
    }
}

fn role_rank(role: &str) -> u8 {
    match role.trim().to_ascii_lowercase().as_str() {
        "auditor" => 1,
        "operator" => 2,
        "owner" => 3,
        _ => 1,
    }
}

fn min_role_str(a: &str, b: &str) -> String {
    if role_rank(a) <= role_rank(b) {
        normalize_rbac_role(Some(a)).unwrap_or("auditor").to_string()
    } else {
        normalize_rbac_role(Some(b)).unwrap_or("auditor").to_string()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrgMember {
    pub user_id: String,
    pub email: String,
    pub role: String,
    pub added_at_unix: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrgAuditEvent {
    pub timestamp_unix: u64,
    pub actor_email: String,
    pub actor_role: String,
    pub action: String,
    pub target: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrgWorkspace {
    pub id: String,
    pub name: String,
    pub owner_id: String,
    pub created_at_unix: u64,
    #[serde(default)]
    pub members: Vec<OrgMember>,
    #[serde(default)]
    pub audit_log: Vec<OrgAuditEvent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedProject {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub content: String,
    pub updated_at_unix: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: String,
    pub email: String,
    pub name: String,
    #[serde(default)]
    pub organization: String,
    pub created_at_unix: u64,
    #[serde(default)]
    pub passkeys: Vec<PasskeyCredential>,
    #[serde(default)]
    pub api_tokens: Vec<ApiTokenMeta>,
    #[serde(default)]
    pub saved_projects: Vec<SavedProject>,
    #[serde(default)]
    pub claimed_nodes: Vec<serde_json::Value>,
    #[serde(default)]
    pub connected_portals: Vec<PortalConnection>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRecord {
    pub token_sha256_hex: String,
    pub user_id: String,
    pub expires_at_unix: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AuthData {
    #[serde(default)]
    pub users: Vec<UserRecord>,
    #[serde(default)]
    pub sessions: Vec<SessionRecord>,
    #[serde(default)]
    pub orgs: Vec<OrgWorkspace>,
}

#[derive(Clone, Debug)]
struct PasskeyChallenge {
    challenge_b64url: String,
    ceremony: String, // "register" | "authenticate"
    rp_id: String,
    email: Option<String>,
    pending_name: String,
    pending_org: String,
    user_id_for_reg: String,
    expires_at_unix: u64,
}

#[derive(Clone, Debug)]
struct EmailChallenge {
    email: String,
    name: String,
    organization: String,
    code_sha256_hex: String,
    magic_sha256_hex: String,
    attempts: u8,
    expires_at_unix: u64,
}

#[derive(Default)]
struct TransientChallenges {
    passkeys: HashMap<String, PasskeyChallenge>,
    emails_by_addr: HashMap<String, EmailChallenge>,
}

pub struct AuthStore {
    path: PathBuf,
    master_key: [u8; 32],
    data: Mutex<AuthData>,
    challenges: Mutex<TransientChallenges>,
}

impl Drop for AuthStore {
    fn drop(&mut self) {
        self.master_key.zeroize();
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicUser {
    pub id: String,
    pub email: String,
    pub name: String,
    pub organization: String,
    pub created_at_unix: u64,
    pub passkey_count: usize,
    pub portal_count: usize,
}

impl From<&UserRecord> for PublicUser {
    fn from(u: &UserRecord) -> Self {
        Self {
            id: u.id.clone(),
            email: u.email.clone(),
            name: u.name.clone(),
            organization: u.organization.clone(),
            created_at_unix: u.created_at_unix,
            passkey_count: u.passkeys.len(),
            portal_count: u.connected_portals.len(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AuthenticatedUser {
    pub user: PublicUser,
    pub role: String,
    pub fleet_scope_id: String,
}

pub fn require_min_role(
    authed: &AuthenticatedUser,
    min_role: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if role_rank(&authed.role) >= role_rank(min_role) {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "error": "insufficient_role",
                "role": authed.role,
                "required_role": min_role,
                "message": format!("Role `{}` is not permitted; `{}` role or higher is required.", authed.role, min_role),
            })),
        ))
    }
}

impl AuthStore {
    pub fn load_or_new(path: PathBuf) -> Self {
        let master_key = load_or_create_master_key(&path);
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<AuthData>(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            master_key,
            data: Mutex::new(data),
            challenges: Mutex::new(TransientChallenges::default()),
        }
    }

    fn persist_locked(&self, data: &AuthData) -> Result<(), (StatusCode, String)> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("auth dir: {e}")))?;
            }
        }
        let json = serde_json::to_string_pretty(data)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let tmp_path = self.path.with_extension("json.tmp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp_path)
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("auth write: {e}")))?;
            f.write_all(json.as_bytes())
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("auth write: {e}")))?;
            let _ = f.sync_all();
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp_path, json.as_bytes())
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("auth write: {e}")))?;
        }
        std::fs::rename(&tmp_path, &self.path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("auth rename: {e}")))?;
        Ok(())
    }

    fn resolve_token_user(&self, raw_token: &str) -> Option<PublicUser> {
        self.resolve_auth_context(raw_token, None).map(|ctx| ctx.user)
    }

    fn resolve_auth_context(&self, raw_token: &str, org_id_hint: Option<&str>) -> Option<AuthenticatedUser> {
        let token_hash = sha256_hex(raw_token.as_bytes());
        let now = now_unix();
        let data = self.data.lock().unwrap();
        let (user_rec, token_role) = if let Some(sess) = data.sessions.iter().find(|s| {
            s.expires_at_unix > now && ct_eq(s.token_sha256_hex.as_bytes(), token_hash.as_bytes())
        }) {
            let u = data.users.iter().find(|u| u.id == sess.user_id)?;
            (u, "owner".to_string())
        } else {
            let mut matched = None;
            for u in &data.users {
                if let Some(tok) = u
                    .api_tokens
                    .iter()
                    .find(|t| ct_eq(t.token_sha256_hex.as_bytes(), token_hash.as_bytes()))
                {
                    let tr = normalize_rbac_role(Some(&tok.role)).unwrap_or("owner").to_string();
                    matched = Some((u, tr));
                    break;
                }
            }
            matched?
        };

        let mut fleet_scope_id = user_rec.id.clone();
        let mut effective_role = token_role.clone();
        let user_email_low = user_rec.email.trim().to_ascii_lowercase();

        let org_opt = if let Some(hint) = org_id_hint.map(str::trim).filter(|s| !s.is_empty()) {
            data.orgs.iter().find(|o| {
                o.id == hint
                    && (o.owner_id == user_rec.id
                        || o.members.iter().any(|m| {
                            m.user_id == user_rec.id || m.email.eq_ignore_ascii_case(&user_email_low)
                        }))
            })
        } else {
            data.orgs.iter().find(|o| {
                o.owner_id == user_rec.id
                    || o.members.iter().any(|m| {
                        m.user_id == user_rec.id || m.email.eq_ignore_ascii_case(&user_email_low)
                    })
            })
        };

        if let Some(org) = org_opt {
            fleet_scope_id = org.id.clone();
            let member_role = if org.owner_id == user_rec.id {
                "owner"
            } else {
                org.members
                    .iter()
                    .find(|m| m.user_id == user_rec.id || m.email.eq_ignore_ascii_case(&user_email_low))
                    .map(|m| m.role.as_str())
                    .unwrap_or("auditor")
            };
            effective_role = min_role_str(member_role, &token_role);
        }

        Some(AuthenticatedUser {
            user: PublicUser::from(user_rec),
            role: effective_role,
            fleet_scope_id,
        })
    }

    pub fn append_audit_event(
        &self,
        scope_id: &str,
        actor_email: &str,
        actor_role: &str,
        action: &str,
        target: &str,
    ) {
        let now = now_unix();
        let mut data = self.data.lock().unwrap();
        if let Some(org) = data.orgs.iter_mut().find(|o| o.id == scope_id) {
            org.audit_log.push(OrgAuditEvent {
                timestamp_unix: now,
                actor_email: actor_email.to_string(),
                actor_role: actor_role.to_string(),
                action: action.to_string(),
                target: target.to_string(),
            });
            if org.audit_log.len() > 200 {
                let drop_n = org.audit_log.len() - 200;
                org.audit_log.drain(0..drop_n);
            }
            let _ = self.persist_locked(&data);
        }
    }

    pub fn user_claimed_nodes(&self, user_id: &str) -> Vec<serde_json::Value> {
        let data = self.data.lock().unwrap();
        data.users
            .iter()
            .find(|u| u.id == user_id)
            .map(|u| u.claimed_nodes.clone())
            .unwrap_or_default()
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for i in 0..(bytes.len() / 2) {
        let hi = (bytes[i * 2] as char).to_digit(16)? as u8;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

const B64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(crate) fn b64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        out.push(B64URL_ALPHABET[b0 >> 2] as char);
        out.push(B64URL_ALPHABET[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(B64URL_ALPHABET[((b1 & 0x0F) << 2) | (b2 >> 6)] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL_ALPHABET[b2 & 0x3F] as char);
        }
    }
    out
}

fn b64url_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

pub(crate) fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let trimmed = s.trim().trim_end_matches('=');
    let bytes = trimmed.as_bytes();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut i = 0;
    while i < bytes.len() {
        let c0 = b64url_val(*bytes.get(i)?)?;
        let c1 = b64url_val(*bytes.get(i + 1)?)?;
        out.push((c0 << 2) | (c1 >> 4));
        if let Some(&b2) = bytes.get(i + 2) {
            let c2 = b64url_val(b2)?;
            out.push((c1 << 4) | (c2 >> 2));
            if let Some(&b3) = bytes.get(i + 3) {
                let c3 = b64url_val(b3)?;
                out.push((c2 << 6) | c3);
            }
        }
        i += 4;
    }
    Some(out)
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&sha256_bytes(data))
}

fn random_bytes(len: usize) -> Result<Vec<u8>, (StatusCode, String)> {
    let mut buf = vec![0u8; len];
    getrandom::fill(&mut buf)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("rng error: {e}")))?;
    Ok(buf)
}

fn random_hex(bytes_len: usize) -> Result<String, (StatusCode, String)> {
    Ok(hex_encode(&random_bytes(bytes_len)?))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

fn load_or_create_master_key(store_path: &PathBuf) -> [u8; 32] {
    if let Ok(hex_env) = std::env::var("TEI_STORE_MASTER_KEY") {
        if let Some(raw) = hex_decode(hex_env.trim()) {
            if let Ok(arr) = <[u8; 32]>::try_from(raw.as_slice()) {
                return arr;
            }
        }
    }
    let key_path = store_path.with_extension("key");
    if let Ok(existing_hex) = std::fs::read_to_string(&key_path) {
        if let Some(raw) = hex_decode(existing_hex.trim()) {
            if let Ok(arr) = <[u8; 32]>::try_from(raw.as_slice()) {
                return arr;
            }
        }
    }
    let mut fresh = [0u8; 32];
    if getrandom::fill(&mut fresh).is_err() {
        fresh = sha256_bytes(store_path.to_string_lossy().as_bytes());
    }
    if let Some(parent) = key_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let hex_key = hex_encode(&fresh);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&key_path)
        {
            let _ = f.write_all(hex_key.as_bytes());
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::write(&key_path, hex_key.as_bytes());
    }
    fresh
}

fn hmac_sha256(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..32 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    for p in parts {
        inner.update(p);
    }
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

fn sha256_xor_stream(enc_key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (ctr, chunk) in data.chunks(32).enumerate() {
        let mut h = Sha256::new();
        h.update(b"TEI-SECRET-STREAM-V1");
        h.update(enc_key);
        h.update(nonce);
        h.update((ctr as u64).to_le_bytes());
        let block = h.finalize();
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ block[i]);
        }
    }
    out
}

fn derive_store_subkeys(master: &[u8; 32]) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    let mut eh = Sha256::new();
    eh.update(b"TEI-MASTER-ENC-V1");
    eh.update(master);
    let mut enc = [0u8; 32];
    enc.copy_from_slice(&eh.finalize());

    let mut mh = Sha256::new();
    mh.update(b"TEI-MASTER-MAC-V1");
    mh.update(master);
    let mut mac = [0u8; 32];
    mac.copy_from_slice(&mh.finalize());
    (Zeroizing::new(enc), Zeroizing::new(mac))
}

fn encrypt_portal_secret(master: &[u8; 32], plaintext: &str) -> Result<String, (StatusCode, String)> {
    if plaintext.trim().is_empty() {
        return Ok(String::new());
    }
    let mut nonce_raw = [0u8; 16];
    getrandom::fill(&mut nonce_raw)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("rng error: {e}")))?;
    let (enc_k, mac_k) = derive_store_subkeys(master);
    let ct = sha256_xor_stream(&enc_k, &nonce_raw, plaintext.as_bytes());
    let tag = hmac_sha256(&mac_k, &[b"enc:v1", &nonce_raw, &ct]);
    Ok(format!(
        "enc:v1:{}:{}:{}",
        hex_encode(&nonce_raw),
        hex_encode(&ct),
        hex_encode(&tag)
    ))
}

#[allow(dead_code)]
fn decrypt_portal_secret(master: &[u8; 32], stored: &str) -> Option<String> {
    if stored.is_empty() {
        return Some(String::new());
    }
    let Some(rest) = stored.strip_prefix("enc:v1:") else {
        return Some(stored.to_string());
    };
    let mut parts = rest.split(':');
    let nonce_vec = hex_decode(parts.next()?)?;
    let ct = hex_decode(parts.next()?)?;
    let tag_vec = hex_decode(parts.next()?)?;
    if parts.next().is_some() || nonce_vec.len() != 16 || tag_vec.len() != 32 {
        return None;
    }
    let mut nonce = [0u8; 16];
    nonce.copy_from_slice(&nonce_vec);
    let (enc_k, mac_k) = derive_store_subkeys(master);
    let expected = hmac_sha256(&mac_k, &[b"enc:v1", &nonce, &ct]);
    if !ct_eq(&expected, &tag_vec) {
        return None;
    }
    let pt = sha256_xor_stream(&enc_k, &nonce, &ct);
    String::from_utf8(pt).ok()
}

fn is_valid_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !email.contains(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn new_user_record(id: String, email: String, name: String, org: String, now: u64, starter_prj_id: String) -> UserRecord {
    let starter_nodes = crate::corridor::default_fleet_corridor_twin()["corridor_twin"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let fallback_name = if name.trim().is_empty() {
        email.split('@').next().unwrap_or("Operator").to_string()
    } else {
        name.trim().to_string()
    };
    UserRecord {
        id,
        email,
        name: fallback_name,
        organization: org.trim().to_string(),
        created_at_unix: now,
        passkeys: Vec::new(),
        api_tokens: Vec::new(),
        saved_projects: vec![SavedProject {
            id: starter_prj_id,
            name: "Coastal Highway Baseline".to_string(),
            kind: "corridor_kdl".to_string(),
            content: STARTER_CORRIDOR_KDL.to_string(),
            updated_at_unix: now,
        }],
        claimed_nodes: starter_nodes,
        connected_portals: Vec::new(),
    }
}

fn extract_bearer_or_cookie_with_kind(headers: &HeaderMap) -> Option<(String, bool)> {
    if let Some(auth_hdr) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let trimmed = auth_hdr.trim();
        if let Some(tok) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let tok = tok.trim();
            if !tok.is_empty() {
                return Some((tok.to_string(), false));
            }
        }
    }
    if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_hdr.split(';') {
            let trimmed = part.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                if k.trim() == SESSION_COOKIE_NAME && !v.trim().is_empty() {
                    return Some((v.trim().to_string(), true));
                }
            }
        }
    }
    None
}

fn extract_bearer_or_cookie(headers: &HeaderMap) -> Option<String> {
    extract_bearer_or_cookie_with_kind(headers).map(|(t, _)| t)
}

pub fn extract_auth_user(state: &AppState, headers: &HeaderMap) -> Option<PublicUser> {
    let (raw, _) = extract_bearer_or_cookie_with_kind(headers)?;
    state.auth.resolve_token_user(&raw)
}

fn is_allowed_web_origin(origin: &str) -> bool {
    let cleaned = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    cleaned == "https://thermoedge.ai"
        || (cleaned.starts_with("https://") && cleaned.ends_with(".thermoedge.ai"))
        || cleaned == "http://localhost"
        || cleaned.starts_with("http://localhost:")
        || cleaned == "http://127.0.0.1"
        || cleaned.starts_with("http://127.0.0.1:")
}

pub async fn require_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let Some((raw_tok, used_cookie)) = extract_bearer_or_cookie_with_kind(request.headers()) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "ok": false,
                "error": "authentication_required",
                "message": "Sign in with a Passkey or Email to access ThermoEdge Studio, Cloud, Planner, and Fleet.",
            })),
        ));
    };

    if used_cookie
        && matches!(
            *request.method(),
            http::Method::POST | http::Method::PUT | http::Method::DELETE | http::Method::PATCH
        )
    {
        if let Some(sfs) = request
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
        {
            if sfs.trim().eq_ignore_ascii_case("cross-site") {
                return Err(err_json(
                    StatusCode::FORBIDDEN,
                    "csrf_blocked",
                    "Cross-site cookie mutation blocked by CSRF policy.",
                ));
            }
        }
        if let Some(orig) = request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
        {
            if !is_allowed_web_origin(orig) {
                return Err(err_json(
                    StatusCode::FORBIDDEN,
                    "csrf_blocked",
                    "Origin not allowed for cookie-authenticated mutation.",
                ));
            }
        }
    }

    let org_hint = request
        .headers()
        .get("x-thermoedge-org")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let Some(ctx_user) = state.auth.resolve_auth_context(&raw_tok, org_hint.as_deref()) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "ok": false,
                "error": "authentication_required",
                "message": "Sign in with a Passkey or Email to access ThermoEdge Studio, Cloud, Planner, and Fleet.",
            })),
        ));
    };
    request.extensions_mut().insert(ctx_user);
    Ok(next.run(request).await)
}

fn request_host(headers: &HeaderMap) -> String {
    headers
        .get("x-edge-original-host")
        .or_else(|| headers.get("x-forwarded-host"))
        .or_else(|| headers.get(header::ORIGIN))
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim_start_matches("https://").trim_start_matches("http://"))
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn effective_rp_id(headers: &HeaderMap) -> String {
    let host = request_host(headers);
    if host == "thermoedge.ai" || host.ends_with(".thermoedge.ai") {
        "thermoedge.ai".to_string()
    } else if host == "localhost" {
        "localhost".to_string()
    } else if host.is_empty() || host == "127.0.0.1" {
        // Prefer localhost when browser hits localhost via 127.0.0.1 API backend
        if let Some(orig) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            if orig.contains("thermoedge.ai") {
                return "thermoedge.ai".to_string();
            }
        }
        "localhost".to_string()
    } else {
        host
    }
}

fn origin_allowed_for_rp(origin: &str, rp_id: &str) -> bool {
    let cleaned = origin.trim_end_matches('/');
    if rp_id == "thermoedge.ai" {
        return cleaned == "https://thermoedge.ai"
            || (cleaned.starts_with("https://") && cleaned.ends_with(".thermoedge.ai"));
    }
    if rp_id == "localhost" {
        return cleaned == "http://localhost"
            || cleaned.starts_with("http://localhost:")
            || cleaned == "https://localhost"
            || cleaned.starts_with("https://localhost:");
    }
    cleaned.contains(rp_id)
}

fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
        || headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.starts_with("https://"))
            .unwrap_or(false)
}

fn build_session_cookie(headers: &HeaderMap, token: &str, max_age: u64) -> String {
    let host = request_host(headers);
    let is_thermoedge = host == "thermoedge.ai" || host.ends_with(".thermoedge.ai");
    let secure = is_https_request(headers) || is_thermoedge;
    let mut parts = vec![
        format!("{SESSION_COOKIE_NAME}={token}"),
        "Path=/".to_string(),
        "HttpOnly".to_string(),
        "SameSite=Lax".to_string(),
        format!("Max-Age={max_age}"),
    ];
    if is_thermoedge {
        parts.push("Domain=.thermoedge.ai".to_string());
    }
    if secure {
        parts.push("Secure".to_string());
    }
    parts.join("; ")
}

fn append_set_cookie(headers: &HeaderMap, token: &str, max_age: u64) -> HeaderMap {
    let mut out = HeaderMap::new();
    let val = build_session_cookie(headers, token, max_age);
    if let Ok(hv) = HeaderValue::from_str(&val) {
        out.insert(header::SET_COOKIE, hv);
    }
    out
}

fn err_json(status: StatusCode, code: &str, message: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(serde_json::json!({
            "ok": false,
            "error": code,
            "message": message,
        })),
    )
}

// ── Minimal pure-Rust CBOR decoder for WebAuthn attestationObject & COSE EC2 ─

#[derive(Debug, Clone)]
enum CborVal {
    Uint(u64),
    Neg(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array,
    Map(Vec<(CborVal, CborVal)>),
    Other,
}

struct CborCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> CborCursor<'a> {
    fn read_byte(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_n(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.buf.len() {
            return None;
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Some(s)
    }

    fn read_arg(&mut self, info: u8) -> Option<u64> {
        match info {
            0..=23 => Some(info as u64),
            24 => Some(self.read_byte()? as u64),
            25 => {
                let s = self.read_n(2)?;
                Some(u16::from_be_bytes([s[0], s[1]]) as u64)
            }
            26 => {
                let s = self.read_n(4)?;
                Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64)
            }
            27 => {
                let s = self.read_n(8)?;
                Some(u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
            }
            _ => None,
        }
    }

    fn read_val(&mut self, depth: u8) -> Option<CborVal> {
        if depth > 16 {
            return None;
        }
        let head = self.read_byte()?;
        let major = head >> 5;
        let info = head & 0x1F;
        match major {
            0 => Some(CborVal::Uint(self.read_arg(info)?)),
            1 => {
                let n = self.read_arg(info)?;
                Some(CborVal::Neg(-1 - (n as i64)))
            }
            2 => {
                let len = self.read_arg(info)? as usize;
                Some(CborVal::Bytes(self.read_n(len)?.to_vec()))
            }
            3 => {
                let len = self.read_arg(info)? as usize;
                let s = std::str::from_utf8(self.read_n(len)?).ok()?.to_string();
                Some(CborVal::Text(s))
            }
            4 => {
                let len = self.read_arg(info)? as usize;
                for _ in 0..len {
                    let _ = self.read_val(depth + 1)?;
                }
                Some(CborVal::Array)
            }
            5 => {
                let len = self.read_arg(info)? as usize;
                let mut entries = Vec::with_capacity(len.min(64));
                for _ in 0..len {
                    let k = self.read_val(depth + 1)?;
                    let v = self.read_val(depth + 1)?;
                    entries.push((k, v));
                }
                Some(CborVal::Map(entries))
            }
            6 => {
                let _tag = self.read_arg(info)?;
                self.read_val(depth + 1)
            }
            7 => {
                let _ = self.read_arg(info);
                Some(CborVal::Other)
            }
            _ => None,
        }
    }
}

fn parse_cbor_first(bytes: &[u8]) -> Option<CborVal> {
    let mut cur = CborCursor { buf: bytes, pos: 0 };
    cur.read_val(0)
}

fn extract_p256_sec1_from_cose(cose_bytes: &[u8]) -> Option<[u8; 65]> {
    let CborVal::Map(entries) = parse_cbor_first(cose_bytes)? else {
        return None;
    };
    let mut x_bytes: Option<&[u8]> = None;
    let mut y_bytes: Option<&[u8]> = None;
    let mut alg_ok = false;
    for (k, v) in &entries {
        if let CborVal::Uint(3) = k {
            if let CborVal::Neg(-7) = v {
                alg_ok = true;
            }
        }
        if let CborVal::Neg(-2) = k {
            if let CborVal::Bytes(b) = v {
                x_bytes = Some(b.as_slice());
            }
        }
        if let CborVal::Neg(-3) = k {
            if let CborVal::Bytes(b) = v {
                y_bytes = Some(b.as_slice());
            }
        }
    }
    if !alg_ok {
        return None;
    }
    let (xb, yb) = (x_bytes?, y_bytes?);
    if xb.len() != 32 || yb.len() != 32 {
        return None;
    }
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..33].copy_from_slice(xb);
    sec1[33..65].copy_from_slice(yb);
    // Validate point lies on NIST P-256
    VerifyingKey::from_sec1_bytes(&sec1).ok()?;
    Some(sec1)
}

fn extract_auth_data_from_attestation(att_bytes: &[u8]) -> Option<Vec<u8>> {
    let CborVal::Map(entries) = parse_cbor_first(att_bytes)? else {
        return None;
    };
    for (k, v) in entries {
        if let (CborVal::Text(key), CborVal::Bytes(auth_data)) = (k, v) {
            if key == "authData" {
                return Some(auth_data);
            }
        }
    }
    None
}

// ── Public Request & Response Payloads ────────────────────────────────────────

#[derive(Deserialize)]
pub struct PasskeyStartRequest {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub organization: Option<String>,
    #[serde(default)]
    pub enroll: bool,
}

#[derive(Deserialize)]
pub struct PasskeyFinishRequest {
    pub challenge_id: String,
    pub credential: serde_json::Value,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Deserialize)]
pub struct EmailStartRequest {
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub organization: Option<String>,
    #[serde(default)]
    pub return_url: Option<String>,
}

#[derive(Deserialize)]
pub struct EmailVerifyRequest {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub magic_token: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateTokenRequest {
    pub label: String,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateOrgRequest {
    pub name: String,
}

#[derive(Deserialize)]
pub struct UpsertOrgMemberRequest {
    pub email: String,
    pub role: String,
}

#[derive(Deserialize)]
pub struct UpsertProjectRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default = "default_project_kind")]
    pub kind: String,
    pub content: String,
}

fn default_project_kind() -> String {
    "corridor_kdl".to_string()
}

#[derive(Deserialize)]
pub struct ClaimNodeRequest {
    pub node_id: String,
    pub appliance_name: String,
    pub core_name: String,
    #[serde(default)]
    pub active_brick: Option<String>,
}

#[derive(Deserialize)]
pub struct UpsertPortalRequest {
    pub provider: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub target: String,
    #[serde(default)]
    pub auth_kind: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

// ── Auth Handlers ─────────────────────────────────────────────────────────────

/// GET /api/auth/session — passive session probe (always 200 OK).
pub async fn get_auth_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<serde_json::Value> {
    let org_hint = headers
        .get("x-thermoedge-org")
        .and_then(|v| v.to_str().ok());
    if let Some((raw, _)) = extract_bearer_or_cookie_with_kind(&headers) {
        if let Some(ctx) = state.auth.resolve_auth_context(&raw, org_hint) {
            return Json(serde_json::json!({
                "ok": true,
                "authenticated": true,
                "user": ctx.user,
                "role": ctx.role,
                "fleet_scope_id": ctx.fleet_scope_id,
            }));
        }
    }
    Json(serde_json::json!({
        "ok": true,
        "authenticated": false,
        "user": null,
    }))
}

/// GET /api/auth/me — strict session endpoint behind `require_auth`.
pub async fn get_auth_me(request: Request) -> Json<serde_json::Value> {
    let authed = request
        .extensions()
        .get::<AuthenticatedUser>()
        .expect("require_auth middleware sets AuthenticatedUser");
    Json(serde_json::json!({
        "ok": true,
        "user": authed.user,
        "role": authed.role,
        "fleet_scope_id": authed.fleet_scope_id,
    }))
}

/// POST /api/auth/passkey/start — begin WebAuthn registration, assertion, or additional passkey enrollment.
pub async fn post_passkey_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PasskeyStartRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let existing_session_user = extract_auth_user(&state, &headers);
    let rp_id = effective_rp_id(&headers);
    let now = now_unix();
    let raw_challenge = random_bytes(32).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let challenge_b64url = b64url_encode(&raw_challenge);
    let ch_id = format!(
        "wch_{}",
        random_hex(12).map_err(|(s, m)| err_json(s, "rng_error", &m))?
    );

    if req.enroll {
        let Some(u) = existing_session_user else {
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "authentication_required",
                "Sign in before enrolling an additional passkey.",
            ));
        };
        let user_id_b64 = b64url_encode(u.id.as_bytes());
        let exclude: Vec<serde_json::Value> = {
            let data = state.auth.data.lock().unwrap();
            data.users
                .iter()
                .find(|x| x.id == u.id)
                .map(|x| {
                    x.passkeys
                        .iter()
                        .map(|pk| serde_json::json!({ "type": "public-key", "id": pk.cred_id }))
                        .collect()
                })
                .unwrap_or_default()
        };
        {
            let mut ch = state.auth.challenges.lock().unwrap();
            ch.passkeys.retain(|_, c| c.expires_at_unix > now);
            ch.passkeys.insert(
                ch_id.clone(),
                PasskeyChallenge {
                    challenge_b64url: challenge_b64url.clone(),
                    ceremony: "register".to_string(),
                    rp_id: rp_id.clone(),
                    email: Some(u.email.clone()),
                    pending_name: u.name.clone(),
                    pending_org: u.organization.clone(),
                    user_id_for_reg: u.id.clone(),
                    expires_at_unix: now + CHALLENGE_TTL_SECS,
                },
            );
        }
        return Ok(Json(serde_json::json!({
            "ok": true,
            "challenge_id": ch_id,
            "ceremony": "register",
            "publicKey": {
                "challenge": challenge_b64url,
                "rp": { "id": rp_id, "name": "ThermoEdge Console" },
                "user": {
                    "id": user_id_b64,
                    "name": u.email,
                    "displayName": u.name,
                },
                "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }],
                "timeout": 60000,
                "attestation": "none",
                "authenticatorSelection": {
                    "residentKey": "preferred",
                    "requireResidentKey": false,
                    "userVerification": "preferred",
                },
                "excludeCredentials": exclude,
            }
        })));
    }

    let clean_email = req
        .email
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    if let Some(ref em) = clean_email {
        if !is_valid_email(em) {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "invalid_email",
                "Enter a valid email address or leave blank to use an existing Passkey.",
            ));
        }
    }

    // Determine register vs authenticate
    let existing = {
        let data = state.auth.data.lock().unwrap();
        clean_email
            .as_ref()
            .and_then(|em| data.users.iter().find(|u| &u.email == em).cloned())
    };

    if clean_email.is_none() || existing.as_ref().is_some_and(|u| !u.passkeys.is_empty()) {
        let allow_credentials: Vec<serde_json::Value> = existing
            .as_ref()
            .map(|u| {
                u.passkeys
                    .iter()
                    .map(|pk| serde_json::json!({ "type": "public-key", "id": pk.cred_id }))
                    .collect()
            })
            .unwrap_or_default();

        let mut ch = state.auth.challenges.lock().unwrap();
        ch.passkeys.retain(|_, c| c.expires_at_unix > now);
        ch.passkeys.insert(
            ch_id.clone(),
            PasskeyChallenge {
                challenge_b64url: challenge_b64url.clone(),
                ceremony: "authenticate".to_string(),
                rp_id: rp_id.clone(),
                email: clean_email,
                pending_name: String::new(),
                pending_org: String::new(),
                user_id_for_reg: existing.map(|u| u.id).unwrap_or_default(),
                expires_at_unix: now + CHALLENGE_TTL_SECS,
            },
        );

        return Ok(Json(serde_json::json!({
            "ok": true,
            "challenge_id": ch_id,
            "ceremony": "authenticate",
            "publicKey": {
                "challenge": challenge_b64url,
                "rpId": rp_id,
                "timeout": 60000,
                "userVerification": "preferred",
                "allowCredentials": allow_credentials,
            }
        })));
    }

    // Email supplied and user either doesn't exist or has 0 passkeys yet -> register passkey!
    let email = clean_email.unwrap();
    let pending_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| email.split('@').next().unwrap_or("Operator").to_string());
    let pending_org = req
        .organization
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let uid = if let Some(u) = existing {
        u.id
    } else {
        format!(
            "usr_{}",
            random_hex(8).map_err(|(s, m)| err_json(s, "rng_error", &m))?
        )
    };
    let user_id_b64 = b64url_encode(uid.as_bytes());

    {
        let mut ch = state.auth.challenges.lock().unwrap();
        ch.passkeys.retain(|_, c| c.expires_at_unix > now);
        ch.passkeys.insert(
            ch_id.clone(),
            PasskeyChallenge {
                challenge_b64url: challenge_b64url.clone(),
                ceremony: "register".to_string(),
                rp_id: rp_id.clone(),
                email: Some(email.clone()),
                pending_name: pending_name.clone(),
                pending_org,
                user_id_for_reg: uid,
                expires_at_unix: now + CHALLENGE_TTL_SECS,
            },
        );
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "challenge_id": ch_id,
        "ceremony": "register",
        "publicKey": {
            "challenge": challenge_b64url,
            "rp": { "id": rp_id, "name": "ThermoEdge Console" },
            "user": {
                "id": user_id_b64,
                "name": email,
                "displayName": pending_name,
            },
            "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }],
            "timeout": 60000,
            "attestation": "none",
            "authenticatorSelection": {
                "residentKey": "preferred",
                "requireResidentKey": false,
                "userVerification": "preferred",
            },
            "excludeCredentials": [],
        }
    })))
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    typ: String,
    challenge: String,
    origin: String,
}

/// POST /api/auth/passkey/finish — verify FIDO2 attestation or assertion and issue session cookie.
pub async fn post_passkey_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<PasskeyFinishRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<serde_json::Value>)> {
    let now = now_unix();
    let challenge = {
        let mut ch = state.auth.challenges.lock().unwrap();
        ch.passkeys.retain(|_, c| c.expires_at_unix > now);
        ch.passkeys.remove(&req.challenge_id)
    };
    let Some(challenge) = challenge else {
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "challenge_expired",
            "Passkey challenge expired or unknown. Try again.",
        ));
    };

    let resp = req
        .credential
        .get("response")
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_response", "Missing authenticator response."))?;
    let client_json_b64 = resp
        .get("clientDataJSON")
        .and_then(|v| v.as_str())
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_client_data", "Missing clientDataJSON."))?;
    let client_json_bytes = b64url_decode(client_json_b64)
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "bad_client_data", "Invalid base64url clientDataJSON."))?;
    let client_data: ClientData = serde_json::from_slice(&client_json_bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_client_data_json", "Invalid clientDataJSON payload."))?;

    let expected_type = if challenge.ceremony == "register" {
        "webauthn.create"
    } else {
        "webauthn.get"
    };
    if client_data.typ != expected_type {
        return Err(err_json(
            StatusCode::UNAUTHORIZED,
            "wrong_ceremony",
            "WebAuthn ceremony type mismatch.",
        ));
    }
    if !ct_eq(client_data.challenge.as_bytes(), challenge.challenge_b64url.as_bytes()) {
        return Err(err_json(
            StatusCode::UNAUTHORIZED,
            "challenge_mismatch",
            "Passkey challenge mismatch.",
        ));
    }
    if !origin_allowed_for_rp(&client_data.origin, &challenge.rp_id) {
        return Err(err_json(
            StatusCode::UNAUTHORIZED,
            "origin_mismatch",
            "Origin does not match allowed ThermoEdge origins.",
        ));
    }

    let rp_hash = sha256_bytes(challenge.rp_id.as_bytes());
    let sess_secret = random_hex(32).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let session_token = format!("tei_sess_{sess_secret}");
    let session_hash = sha256_hex(session_token.as_bytes());

    if challenge.ceremony == "register" {
        let auth_data_bytes = if let Some(b64) = resp.get("authenticatorData").and_then(|v| v.as_str()) {
            b64url_decode(b64)
        } else if let Some(att_b64) = resp.get("attestationObject").and_then(|v| v.as_str()) {
            b64url_decode(att_b64).and_then(|b| extract_auth_data_from_attestation(&b))
        } else {
            None
        }
        .ok_or_else(|| {
            err_json(
                StatusCode::BAD_REQUEST,
                "missing_auth_data",
                "Missing WebAuthn authenticatorData / attestationObject.",
            )
        })?;

        if auth_data_bytes.len() < 55 {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "short_auth_data",
                "Authenticator data too short for attested credential.",
            ));
        }
        if !ct_eq(&auth_data_bytes[0..32], &rp_hash) {
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "rp_hash_mismatch",
                "Passkey Relying Party ID hash mismatch.",
            ));
        }
        let flags = auth_data_bytes[32];
        if (flags & 0x01) == 0 || (flags & 0x40) == 0 {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "missing_attested_cred",
                "Authenticator did not set User Present / Attested Credential flags.",
            ));
        }
        let sign_count = u32::from_be_bytes([
            auth_data_bytes[33],
            auth_data_bytes[34],
            auth_data_bytes[35],
            auth_data_bytes[36],
        ]);
        let cred_len = u16::from_be_bytes([auth_data_bytes[53], auth_data_bytes[54]]) as usize;
        if auth_data_bytes.len() < 55 + cred_len {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "bad_cred_len",
                "Credential ID exceeds authenticatorData length.",
            ));
        }
        let cred_id_bytes = &auth_data_bytes[55..55 + cred_len];
        let cred_id_b64url = req
            .credential
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| b64url_encode(cred_id_bytes));

        let cose_slice = &auth_data_bytes[55 + cred_len..];
        let sec1 = if let Some(sec1) = extract_p256_sec1_from_cose(cose_slice) {
            sec1
        } else if let Some(spki_b64) = resp.get("publicKeySpki").and_then(|v| v.as_str()) {
            let spki = b64url_decode(spki_b64).ok_or_else(|| {
                err_json(StatusCode::BAD_REQUEST, "bad_spki", "Invalid publicKeySpki.")
            })?;
            if spki.len() < 65 {
                return Err(err_json(
                    StatusCode::BAD_REQUEST,
                    "bad_spki_len",
                    "Only P-256 ES256 passkeys are supported.",
                ));
            }
            let mut arr = [0u8; 65];
            arr.copy_from_slice(&spki[spki.len() - 65..]);
            VerifyingKey::from_sec1_bytes(&arr).map_err(|_| {
                err_json(
                    StatusCode::BAD_REQUEST,
                    "invalid_p256_key",
                    "Invalid P-256 passkey public key.",
                )
            })?;
            arr
        } else {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "unsupported_passkey_alg",
                "Expected ES256 (NIST P-256) WebAuthn passkey.",
            ));
        };

        let prj_id = format!(
            "prj_{}",
            random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?
        );
        let email = challenge
            .email
            .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_email", "Email required."))?;
        let pk_label = req
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Platform Passkey")
            .to_string();

        let public_user = {
            let mut data = state.auth.data.lock().unwrap();
            let uid = if let Some(u) = data.users.iter_mut().find(|u| u.email == email) {
                if !u.passkeys.iter().any(|p| p.cred_id == cred_id_b64url) {
                    u.passkeys.push(PasskeyCredential {
                        cred_id: cred_id_b64url,
                        public_key_sec1_hex: hex_encode(&sec1),
                        sign_count,
                        label: pk_label,
                        created_at_unix: now,
                    });
                }
                u.id.clone()
            } else {
                let mut u = new_user_record(
                    challenge.user_id_for_reg.clone(),
                    email,
                    challenge.pending_name,
                    challenge.pending_org,
                    now,
                    prj_id,
                );
                u.passkeys.push(PasskeyCredential {
                    cred_id: cred_id_b64url,
                    public_key_sec1_hex: hex_encode(&sec1),
                    sign_count,
                    label: pk_label,
                    created_at_unix: now,
                });
                let uid = u.id.clone();
                data.users.push(u);
                uid
            };
            data.sessions.retain(|s| s.expires_at_unix > now);
            data.sessions.push(SessionRecord {
                token_sha256_hex: session_hash,
                user_id: uid.clone(),
                expires_at_unix: now + SESSION_TTL_SECS,
            });
            let pu = PublicUser::from(data.users.iter().find(|u| u.id == uid).unwrap());
            state
                .auth
                .persist_locked(&data)
                .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
            pu
        };

        let cookie_hdrs = append_set_cookie(&headers, &session_token, SESSION_TTL_SECS);
        return Ok((
            cookie_hdrs,
            Json(serde_json::json!({
                "ok": true,
                "user": public_user,
                "session_token": session_token,
            })),
        ));
    }

    // Assertion ceremony ("authenticate")
    let cred_id = req
        .credential
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_cred_id", "Missing credential.id."))?;
    let auth_data_b64 = resp
        .get("authenticatorData")
        .and_then(|v| v.as_str())
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_auth_data", "Missing authenticatorData."))?;
    let sig_b64 = resp
        .get("signature")
        .and_then(|v| v.as_str())
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "missing_signature", "Missing signature."))?;
    let auth_data_bytes = b64url_decode(auth_data_b64)
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "bad_auth_data", "Invalid authenticatorData."))?;
    let sig_bytes = b64url_decode(sig_b64)
        .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "bad_signature", "Invalid signature."))?;

    if auth_data_bytes.len() < 37 {
        return Err(err_json(StatusCode::BAD_REQUEST, "short_auth_data", "Truncated authenticatorData."));
    }
    if !ct_eq(&auth_data_bytes[0..32], &rp_hash) {
        return Err(err_json(StatusCode::UNAUTHORIZED, "rp_hash_mismatch", "Relying Party mismatch."));
    }
    if (auth_data_bytes[32] & 0x01) == 0 {
        return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_present", "User presence flag missing."));
    }
    let next_count = u32::from_be_bytes([
        auth_data_bytes[33],
        auth_data_bytes[34],
        auth_data_bytes[35],
        auth_data_bytes[36],
    ]);

    let client_hash = sha256_bytes(&client_json_bytes);
    let mut signed_msg = Vec::with_capacity(auth_data_bytes.len() + 32);
    signed_msg.extend_from_slice(&auth_data_bytes);
    signed_msg.extend_from_slice(&client_hash);

    let signature = Signature::from_der(&sig_bytes).map_err(|_| {
        err_json(
            StatusCode::UNAUTHORIZED,
            "invalid_signature_der",
            "Malformed passkey ECDSA signature.",
        )
    })?;

    let public_user = {
        let mut data = state.auth.data.lock().unwrap();
        let mut matched_uid: Option<String> = None;
        for u in &mut data.users {
            if let Some(ref wanted_em) = challenge.email {
                if &u.email != wanted_em {
                    continue;
                }
            }
            if let Some(pk) = u.passkeys.iter_mut().find(|p| p.cred_id == cred_id) {
                let sec1 = hex_decode(&pk.public_key_sec1_hex).ok_or_else(|| {
                    err_json(StatusCode::INTERNAL_SERVER_ERROR, "corrupt_pk", "Stored key corrupt.")
                })?;
                let vk = VerifyingKey::from_sec1_bytes(&sec1).map_err(|_| {
                    err_json(StatusCode::INTERNAL_SERVER_ERROR, "corrupt_pk", "Stored P-256 key corrupt.")
                })?;
                if vk.verify(&signed_msg, &signature).is_err() {
                    return Err(err_json(
                        StatusCode::UNAUTHORIZED,
                        "passkey_verify_failed",
                        "Passkey cryptographic verification failed.",
                    ));
                }
                if next_count > pk.sign_count {
                    pk.sign_count = next_count;
                }
                matched_uid = Some(u.id.clone());
                break;
            }
        }
        let Some(uid) = matched_uid else {
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "unknown_passkey",
                "Passkey not recognized for this account. Try Email Code sign-in or enter your email to register one.",
            ));
        };
        data.sessions.retain(|s| s.expires_at_unix > now);
        data.sessions.push(SessionRecord {
            token_sha256_hex: session_hash,
            user_id: uid.clone(),
            expires_at_unix: now + SESSION_TTL_SECS,
        });
        let pu = PublicUser::from(data.users.iter().find(|u| u.id == uid).unwrap());
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        pu
    };

    let cookie_hdrs = append_set_cookie(&headers, &session_token, SESSION_TTL_SECS);
    Ok((
        cookie_hdrs,
        Json(serde_json::json!({
            "ok": true,
            "user": public_user,
            "session_token": session_token,
        })),
    ))
}

fn sanitize_return_url(raw: Option<&str>) -> String {
    let candidate = raw.unwrap_or("").trim();
    let allowed = candidate.starts_with("https://thermoedge.ai/")
        || candidate.starts_with("https://studio.thermoedge.ai/")
        || candidate.starts_with("https://cloud.thermoedge.ai/")
        || candidate.starts_with("http://localhost:")
        || candidate == "https://thermoedge.ai"
        || candidate == "https://studio.thermoedge.ai"
        || candidate == "https://cloud.thermoedge.ai";
    let base = if allowed {
        candidate.split('?').next().unwrap_or(candidate).to_string()
    } else {
        "https://thermoedge.ai/login/".to_string()
    };
    base
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn send_resend_email_blocking(api_key: &str, mail_from: &str, to_email: &str, code: &str, magic_url: &str) -> bool {
    let html = format!(
        "<div style=\"font-family:Inter,system-ui,sans-serif;background:#0a0a0f;color:#e2e8f0;padding:28px;border-radius:12px;max-width:520px\">
          <div style=\"font-family:monospace;color:#f59e0b;font-size:12px;letter-spacing:2px;text-transform:uppercase;margin-bottom:8px\">ThermoEdge Console</div>
          <h2 style=\"color:#ffffff;margin:0 0 12px\">Your passwordless sign-in code</h2>
          <p style=\"font-size:14px;line-height:1.5;color:#cbd5e1\">Enter this 6-digit code in your ThermoEdge window or click the instant sign-in link below (expires in 10 minutes):</p>
          <div style=\"font-family:monospace;font-size:28px;font-weight:700;letter-spacing:6px;color:#00d4aa;background:#0f172a;padding:14px 20px;border-radius:8px;display:inline-block;margin:12px 0\">{}</div>
          <div style=\"margin:18px 0\"><a href=\"{}\" style=\"background:#f59e0b;color:#050810;padding:11px 20px;border-radius:6px;font-weight:600;text-decoration:none;font-size:14px\">Sign In to ThermoEdge Console &rarr;</a></div>
          <p style=\"font-size:12px;color:#64748b\">Thermodynamic Edge Intelligence, Inc. · Santa Barbara, CA</p>
        </div>",
        code, magic_url
    );
    let payload = serde_json::json!({
        "from": mail_from,
        "to": [to_email],
        "reply_to": "contact@thermoedge.ai",
        "subject": format!("Your ThermoEdge sign-in code: {code}"),
        "html": html,
    });
    let Ok(body) = serde_json::to_string(&payload) else {
        return false;
    };
    let Ok(suffix) = random_hex(12) else {
        return false;
    };
    let tmp_path = std::env::temp_dir().join(format!("tei-mail-{suffix}.json"));
    let _guard = TempFileGuard(tmp_path.clone());
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let Ok(mut f) = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)
        else {
            return false;
        };
        if f.write_all(body.as_bytes()).is_err() {
            return false;
        }
    }
    #[cfg(not(unix))]
    {
        if std::fs::write(&tmp_path, body.as_bytes()).is_err() {
            return false;
        }
    }
    let data_arg = format!("@{}", tmp_path.display());
    let Ok(mut child) = Command::new("/usr/bin/curl")
        .args([
            "-fsS",
            "--max-time",
            "8",
            "-X",
            "POST",
            "https://api.resend.com/emails",
            "-K",
            "-",
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            &data_arg,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let cfg = format!("header = \"Authorization: Bearer {api_key}\"\n");
        let _ = stdin.write_all(cfg.as_bytes());
        drop(stdin);
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// POST /api/auth/email/start — send 6-digit OTP + one-click magic link.
pub async fn post_email_start(
    State(state): State<AppState>,
    Json(req): Json<EmailStartRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let email = req.email.trim().to_ascii_lowercase();
    if !is_valid_email(&email) {
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "invalid_email",
            "Enter a valid email address.",
        ));
    }

    let r_code = random_bytes(4).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let n = u32::from_be_bytes([r_code[0], r_code[1], r_code[2], r_code[3]]) % 900_000 + 100_000;
    let code = format!("{n:06}");
    let magic_secret = random_hex(32).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let magic_token = format!("tei_ml_{magic_secret}");

    let now = now_unix();
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    let org = req
        .organization
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    {
        let mut ch = state.auth.challenges.lock().unwrap();
        ch.emails_by_addr.retain(|_, c| c.expires_at_unix > now);
        ch.emails_by_addr.insert(
            email.clone(),
            EmailChallenge {
                email: email.clone(),
                name,
                organization: org,
                code_sha256_hex: sha256_hex(code.as_bytes()),
                magic_sha256_hex: sha256_hex(magic_token.as_bytes()),
                attempts: 0,
                expires_at_unix: now + CHALLENGE_TTL_SECS,
            },
        );
    }

    let base_ret = sanitize_return_url(req.return_url.as_deref());
    let magic_url = format!("{base_ret}?magic={magic_token}");
    let resend_key = std::env::var("TEI_RESEND_API_KEY").unwrap_or_default();
    let mail_from = std::env::var("TEI_MAIL_FROM")
        .unwrap_or_else(|_| "ThermoEdge <noreply@waiq.transaction.science>".to_string());

    let email_sent = if !resend_key.trim().is_empty() {
        let email_cl = email.clone();
        let code_cl = code.clone();
        let magic_url_cl = magic_url.clone();
        tokio::task::spawn_blocking(move || {
            send_resend_email_blocking(resend_key.trim(), &mail_from, &email_cl, &code_cl, &magic_url_cl)
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };

    let dev_echo = std::env::var("TEI_DEV_ECHO_OTP").ok().as_deref() == Some("1");
    let mut out = serde_json::json!({
        "ok": true,
        "email": email,
        "email_sent": email_sent,
        "expires_in_secs": CHALLENGE_TTL_SECS,
    });
    if dev_echo {
        out["dev_code"] = serde_json::json!(code);
        out["dev_magic_token"] = serde_json::json!(magic_token);
    }
    Ok(Json(out))
}

/// POST /api/auth/email/verify — verify 6-digit OTP code or magic link token.
pub async fn post_email_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<EmailVerifyRequest>,
) -> Result<impl IntoResponse, (StatusCode, Json<serde_json::Value>)> {
    let now = now_unix();
    let magic_clean = req.magic_token.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let code_clean = req.code.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let email_clean = req
        .email
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let matched_challenge = {
        let mut ch = state.auth.challenges.lock().unwrap();
        ch.emails_by_addr.retain(|_, c| c.expires_at_unix > now);

        if let Some(m_tok) = magic_clean {
            let m_hash = sha256_hex(m_tok.as_bytes());
            let found_key = ch
                .emails_by_addr
                .iter()
                .find(|(_, c)| ct_eq(c.magic_sha256_hex.as_bytes(), m_hash.as_bytes()))
                .map(|(k, _)| k.clone());
            found_key.and_then(|k| ch.emails_by_addr.remove(&k))
        } else if let (Some(em), Some(code)) = (email_clean.as_ref(), code_clean) {
            let c_hash = sha256_hex(code.as_bytes());
            let mut matched = false;
            let mut exhausted = false;
            if let Some(c) = ch.emails_by_addr.get_mut(em) {
                if ct_eq(c.code_sha256_hex.as_bytes(), c_hash.as_bytes()) {
                    matched = true;
                } else {
                    c.attempts = c.attempts.saturating_add(1);
                    if c.attempts >= 5 {
                        exhausted = true;
                    }
                }
            }
            if matched {
                ch.emails_by_addr.remove(em)
            } else {
                if exhausted {
                    ch.emails_by_addr.remove(em);
                }
                None
            }
        } else {
            return Err(err_json(
                StatusCode::BAD_REQUEST,
                "missing_verification",
                "Provide your 6-digit email code or magic link token.",
            ));
        }
    };

    let Some(chall) = matched_challenge else {
        return Err(err_json(
            StatusCode::UNAUTHORIZED,
            "invalid_or_expired_code",
            "Verification code or magic link is invalid or expired.",
        ));
    };

    let uid_suffix = random_hex(8).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let prj_suffix = random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let sess_secret = random_hex(32).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let session_token = format!("tei_sess_{sess_secret}");
    let session_hash = sha256_hex(session_token.as_bytes());

    let public_user = {
        let mut data = state.auth.data.lock().unwrap();
        let uid = if let Some(u) = data.users.iter_mut().find(|u| u.email == chall.email) {
            if u.name.is_empty() && !chall.name.is_empty() {
                u.name = chall.name;
            }
            if u.organization.is_empty() && !chall.organization.is_empty() {
                u.organization = chall.organization;
            }
            u.id.clone()
        } else {
            let u = new_user_record(
                format!("usr_{uid_suffix}"),
                chall.email,
                chall.name,
                chall.organization,
                now,
                format!("prj_{prj_suffix}"),
            );
            let uid = u.id.clone();
            data.users.push(u);
            uid
        };
        data.sessions.retain(|s| s.expires_at_unix > now);
        data.sessions.push(SessionRecord {
            token_sha256_hex: session_hash,
            user_id: uid.clone(),
            expires_at_unix: now + SESSION_TTL_SECS,
        });
        let pu = PublicUser::from(data.users.iter().find(|u| u.id == uid).unwrap());
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        pu
    };

    let cookie_hdrs = append_set_cookie(&headers, &session_token, SESSION_TTL_SECS);
    Ok((
        cookie_hdrs,
        Json(serde_json::json!({
            "ok": true,
            "user": public_user,
            "session_token": session_token,
        })),
    ))
}

/// POST /api/auth/logout — revoke current session and clear cookie.
pub async fn post_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, Json<serde_json::Value>)> {
    if let Some(raw) = extract_bearer_or_cookie(&headers) {
        let token_hash = sha256_hex(raw.as_bytes());
        let mut data = state.auth.data.lock().unwrap();
        let before = data.sessions.len();
        data.sessions
            .retain(|s| !ct_eq(s.token_sha256_hex.as_bytes(), token_hash.as_bytes()));
        if data.sessions.len() != before {
            let _ = state.auth.persist_locked(&data);
        }
    }
    let cookie_hdrs = append_set_cookie(&headers, "", 0);
    Ok((cookie_hdrs, Json(serde_json::json!({ "ok": true }))))
}

// ── CLI Personal Access Tokens ────────────────────────────────────────────────

pub async fn list_tokens(State(state): State<AppState>, request: Request) -> Json<serde_json::Value> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let data = state.auth.data.lock().unwrap();
    let tokens: Vec<serde_json::Value> = data
        .users
        .iter()
        .find(|u| u.id == authed.id)
        .map(|u| {
            u.api_tokens
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "id": t.id,
                        "label": t.label,
                        "token_prefix": t.token_prefix,
                        "role": t.role,
                        "created_at_unix": t.created_at_unix,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Json(serde_json::json!({ "ok": true, "tokens": tokens }))
}

pub async fn create_token(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let body_bytes = axum::body::to_bytes(request.into_body(), 64 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: CreateTokenRequest = serde_json::from_slice(&body_bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { label, role? }."))?;
    let label = req.label.trim().to_string();
    if label.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "missing_label", "Token label is required."));
    }
    let Some(role) = normalize_rbac_role(req.role.as_deref()) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_role", "Role must be owner, operator, or auditor."));
    };
    let role = role.to_string();

    let pat_secret = random_hex(32).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let id_suffix = random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let raw_token = format!("tei_pat_{pat_secret}");
    let prefix = format!("tei_pat_{}", &pat_secret[..8]);
    let hash_hex = sha256_hex(raw_token.as_bytes());
    let now = now_unix();
    let tok_id = format!("tok_{id_suffix}");

    {
        let mut data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        u.api_tokens.push(ApiTokenMeta {
            id: tok_id.clone(),
            label: label.clone(),
            token_prefix: prefix.clone(),
            token_sha256_hex: hash_hex,
            role: role.clone(),
            created_at_unix: now,
        });
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "token": {
            "id": tok_id,
            "label": label,
            "token_prefix": prefix,
            "role": role,
            "created_at_unix": now,
            "plaintext_token": raw_token,
        }
    })))
}

pub async fn delete_token(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let mut data = state.auth.data.lock().unwrap();
    let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
    };
    let before = u.api_tokens.len();
    u.api_tokens.retain(|t| t.id != id);
    if u.api_tokens.len() == before {
        return Err(err_json(StatusCode::NOT_FOUND, "token_not_found", "Token ID not found."));
    }
    state
        .auth
        .persist_locked(&data)
        .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ── Per-User Projects & Fleet Claiming ────────────────────────────────────────

pub async fn list_projects(State(state): State<AppState>, request: Request) -> Json<serde_json::Value> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let data = state.auth.data.lock().unwrap();
    let projects = data
        .users
        .iter()
        .find(|u| u.id == authed.id)
        .map(|u| u.saved_projects.clone())
        .unwrap_or_default();
    Json(serde_json::json!({ "ok": true, "projects": projects }))
}

pub async fn upsert_project(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx_auth = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx_auth, "operator")?;
    let authed = ctx_auth.user.clone();
    let body_bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: UpsertProjectRequest = serde_json::from_slice(&body_bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { name, kind, content }."))?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "missing_name", "Project name is required."));
    }
    let kind = if req.kind == "teios_rs" || req.kind == "thermo_rs" {
        "thermo_rs".to_string()
    } else {
        "corridor_kdl".to_string()
    };
    let now = now_unix();
    let new_suffix = random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?;

    let saved = {
        let mut data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        let target = if let Some(pid) = req.id.as_deref().filter(|s| !s.is_empty()) {
            u.saved_projects.iter_mut().find(|p| p.id == pid)
        } else {
            u.saved_projects
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(&name) && p.kind == kind)
        };
        let proj = if let Some(existing) = target {
            existing.name = name;
            existing.kind = kind;
            existing.content = req.content;
            existing.updated_at_unix = now;
            existing.clone()
        } else {
            let created = SavedProject {
                id: format!("prj_{new_suffix}"),
                name,
                kind,
                content: req.content,
                updated_at_unix: now,
            };
            u.saved_projects.push(created.clone());
            created
        };
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        proj
    };

    Ok(Json(serde_json::json!({ "ok": true, "project": saved })))
}

pub async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let mut data = state.auth.data.lock().unwrap();
    let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
    };
    let before = u.saved_projects.len();
    u.saved_projects.retain(|p| p.id != id);
    if u.saved_projects.len() == before {
        return Err(err_json(StatusCode::NOT_FOUND, "project_not_found", "Project not found."));
    }
    state
        .auth
        .persist_locked(&data)
        .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn claim_fleet_node(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx_auth = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx_auth, "operator")?;
    let authed = ctx_auth.user.clone();
    let body_bytes = axum::body::to_bytes(request.into_body(), 64 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: ClaimNodeRequest = serde_json::from_slice(&body_bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { node_id, appliance_name, core_name }."))?;
    let node_id = req.node_id.trim().to_string();
    if node_id.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "missing_node_id", "node_id is required."));
    }
    let inv = crate::corridor::build_invariance_report(42, false, "global");
    let fp = format!("pqc-{}", &inv.canonical_digest_hex[..10]);
    let node = serde_json::json!({
        "node_id": node_id,
        "appliance_name": req.appliance_name.trim(),
        "core_name": req.core_name.trim(),
        "power_state": "S2_RELAY",
        "active_medium": "Wi-Fi HaLow -> Sub-GHz LR-FHSS",
        "soc_pct": 92.0,
        "p_eq": 0.68,
        "active_brick": req.active_brick.unwrap_or_else(|| "ice_fog_v2x".to_string()),
        "fw_version": "v1.4.2-teos",
        "crypto_profile": "global.blake3_ascon_mldsa65",
        "h_proc": 0,
        "pqc_pubkey_fp": fp,
        "ota_status": "Steady",
    });

    let cloned_nodes = {
        let mut data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        if let Some(existing) = u
            .claimed_nodes
            .iter_mut()
            .find(|n| n.get("node_id").and_then(|v| v.as_str()) == Some(node_id.as_str()))
        {
            *existing = node.clone();
        } else {
            u.claimed_nodes.push(node.clone());
        }
        let cloned = u.claimed_nodes.clone();
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        cloned
    };

    Ok(Json(serde_json::json!({
        "ok": true,
        "node": node,
        "claimed_nodes": cloned_nodes,
    })))
}

// ── Internal Connected Portals Hub (GitHub, Gmail, Dropbox, Custom...) ───────

fn portal_catalog_json() -> serde_json::Value {
    serde_json::json!([
        {
            "provider": "github",
            "name": "GitHub",
            "category": "Source & GitOps",
            "placeholder_target": "owner/corridor-manifests",
            "default_scopes": ["corridor.kdl sync", "app.rs PRs", "firmware tags"],
            "default_auth_kind": "oauth_or_pat",
            "description": "Bidirectional sync for corridor.kdl, ThermoEdge app.rs firmware, and GitOps diff checks."
        },
        {
            "provider": "gmail",
            "name": "Gmail",
            "category": "Alerts & Digests",
            "placeholder_target": "ops-alerts@company.com",
            "default_scopes": ["low-battery holds", "Joule anomaly digests", "pass logs"],
            "default_auth_kind": "oauth_mailbox",
            "description": "Deliver signed fleet alerts, outage reports, and solar-surplus summaries to Gmail."
        },
        {
            "provider": "dropbox",
            "name": "Dropbox",
            "category": "File & Evidence Archive",
            "placeholder_target": "/Apps/ThermoEdge/Fleets",
            "default_scopes": ["signed wire frames", "CoT/GeoJSON archives", ".tei bricks"],
            "default_auth_kind": "oauth_app_folder",
            "description": "Mirror field telemetry bundles, DOT GeoJSON exports, and firmware artifacts to Dropbox."
        },
        {
            "provider": "gdrive",
            "name": "Google Drive",
            "category": "Documents & Surveys",
            "placeholder_target": "Shared Drives / Corridor Ops",
            "default_scopes": ["Corridor manifests", "site BOM packets", "compliance receipts"],
            "default_auth_kind": "oauth_drive",
            "description": "Archive solstice energy plans, PQC birth manifests, and pilot packages in Drive."
        },
        {
            "provider": "slack",
            "name": "Slack",
            "category": "Team Notifications",
            "placeholder_target": "#corridor-fleet-alerts",
            "default_scopes": ["Byzantine RAID alerts", "OTA gate holdbacks", "pass handoffs"],
            "default_auth_kind": "webhook_or_oauth",
            "description": "Stream deduplicated Joule anomalies and ATAK/CoT dispatch notifications to channels."
        },
        {
            "provider": "s3_r2",
            "name": "Amazon S3 / Cloudflare R2",
            "category": "Object Storage",
            "placeholder_target": "s3://corridor-telemetry-archive",
            "default_scopes": ["raw calibration traces", "drift frames", "parquet snapshots"],
            "default_auth_kind": "access_key",
            "description": "Write solar-surplus calibration ledgers and sensor drift snapshots to S3-compatible buckets."
        },
        {
            "provider": "txscience_tv",
            "name": "Transaction Science TV (Ticker / MOQT)",
            "category": "Live Reality Stream",
            "placeholder_target": "https://tv.transaction.science/api/ticker",
            "default_scopes": ["running_sum_s", "branch_odds", "wai.feed.state ops"],
            "default_auth_kind": "ed25519_moqt",
            "description": "Publish signed CausalOp patches and 3-lane ticker tiles from ThermoEdge Reality Engine directly to Transaction Science TV."
        },
        {
            "provider": "settlement_desk",
            "name": "Settlement Desk (settlement.science)",
            "category": "Risk & Non-Custodial Settlement",
            "placeholder_target": "https://settlement.science/api/desk/ingest",
            "default_scopes": ["settlement-desk/1 receipts", "Class B/C/D limits", "x402 billing"],
            "default_auth_kind": "passkey_x402",
            "description": "Bridge Reality Engine paper/research receipts, Zodiac price bands, and HTTP 402 signal meters to Settlement Science."
        },
        {
            "provider": "custom",
            "name": "Custom Portal / Webhook / MCP",
            "category": "Bring Your Own Portal",
            "placeholder_target": "https://portal.example.org/ingest",
            "default_scopes": ["webhook events", "GeoJSON/CoT push", "custom REST/MCP"],
            "default_auth_kind": "bearer_or_header",
            "description": "Connect any enterprise portal, S3 endpoint, Nextcloud, Linear, Jira, or SCADA webhook."
        }
    ])
}

fn mask_secret(secret: &str) -> String {
    let s = secret.trim();
    if s.is_empty() {
        return "oauth-linked".to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••{tail}")
}

/// GET /api/portals — list user's connected external portals + catalog metadata.
pub async fn list_portals(State(state): State<AppState>, request: Request) -> Json<serde_json::Value> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let data = state.auth.data.lock().unwrap();
    let portals: Vec<PublicPortalConnection> = data
        .users
        .iter()
        .find(|u| u.id == authed.id)
        .map(|u| u.connected_portals.iter().map(PublicPortalConnection::from).collect())
        .unwrap_or_default();
    Json(serde_json::json!({
        "ok": true,
        "portals": portals,
        "catalog": portal_catalog_json(),
    }))
}

/// POST /api/portals — connect or update an external portal inside the authenticated account.
pub async fn upsert_portal(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx_auth = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx_auth, "owner")?;
    let authed = ctx_auth.user.clone();
    let body_bytes = axum::body::to_bytes(request.into_body(), 128 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: UpsertPortalRequest = serde_json::from_slice(&body_bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { provider, target, ... }."))?;

    let provider = req.provider.trim().to_ascii_lowercase();
    let target = req.target.trim().to_string();
    if provider.is_empty() || target.is_empty() {
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "missing_portal_fields",
            "Portal provider and target (repo, email, folder, bucket, or URL) are required.",
        ));
    }
    if let Err(msg) = validate_portal_target(&provider, &target) {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_portal_target", msg));
    }

    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match provider.as_str() {
            "github" => "GitHub".to_string(),
            "gmail" => "Gmail".to_string(),
            "dropbox" => "Dropbox".to_string(),
            "gdrive" => "Google Drive".to_string(),
            "slack" => "Slack".to_string(),
            "s3_r2" => "S3 / R2".to_string(),
            "txscience_tv" => "Transaction Science TV".to_string(),
            "settlement_desk" => "Settlement Desk".to_string(),
            other => other.to_string(),
        });
    let secret = req.secret.unwrap_or_default();
    let masked = mask_secret(&secret);
    let encrypted_secret = encrypt_portal_secret(&state.auth.master_key, &secret)
        .map_err(|(st, msg)| err_json(st, "encrypt_failed", &msg))?;
    let auth_kind = req
        .auth_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("oauth_or_token")
        .to_string();
    let scopes = if req.scopes.is_empty() {
        vec!["workspace-sync".to_string()]
    } else {
        req.scopes
    };
    let now = now_unix();
    let suffix = random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?;

    let public_portal = {
        let mut data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        let conn = if let Some(existing) = u
            .connected_portals
            .iter_mut()
            .find(|p| p.provider == provider && p.target.eq_ignore_ascii_case(&target))
        {
            existing.display_name = display_name;
            existing.auth_kind = auth_kind;
            if !secret.trim().is_empty() {
                existing.credential_secret = encrypted_secret;
                existing.credential_masked = masked;
            }
            existing.scopes = scopes;
            existing.status = "connected".to_string();
            PublicPortalConnection::from(&*existing)
        } else {
            let created = PortalConnection {
                id: format!("prt_{suffix}"),
                provider,
                display_name,
                target,
                auth_kind,
                credential_secret: encrypted_secret,
                credential_masked: masked,
                scopes,
                status: "connected".to_string(),
                last_synced_unix: None,
                last_sync_digest: None,
                created_at_unix: now,
            };
            let pub_c = PublicPortalConnection::from(&created);
            u.connected_portals.push(created);
            pub_c
        };
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        conn
    };

    Ok(Json(serde_json::json!({
        "ok": true,
        "portal": public_portal,
    })))
}

fn deliver_portal_outbound_blocking(
    provider: &str,
    target: &str,
    secret: &str,
    digest_hex: &str,
    projects: &[SavedProject],
    nodes: &[serde_json::Value],
    synced_at: u64,
) -> (bool, bool, u16) {
    let url = if provider == "github" && !target.starts_with("https://") {
        let cleaned = target.trim_matches('/');
        if cleaned.split('/').count() == 2 && !secret.trim().is_empty() {
            format!("https://api.github.com/repos/{cleaned}/dispatches")
        } else {
            return (false, false, 0);
        }
    } else if target.starts_with("https://") {
        target.to_string()
    } else {
        return (false, false, 0);
    };

    if resolve_and_check_public_https(&url).is_err() {
        return (false, false, 0);
    }

    let method = if provider == "s3_r2" { "PUT" } else { "POST" };
    let (content_type, body) = if provider == "github" && url.contains("api.github.com") {
        (
            "application/json",
            serde_json::json!({
                "event_type": "thermoedge_portal_sync",
                "client_payload": {
                    "bundle_sha256": digest_hex,
                    "synced_at": synced_at,
                    "projects_count": projects.len(),
                    "nodes_count": nodes.len(),
                }
            })
            .to_string(),
        )
    } else if provider == "slack" {
        (
            "application/json",
            serde_json::json!({
                "text": format!(
                    "ThermoEdge Workspace Sync · projects={} · nodes={} · sha256:{}",
                    projects.len(),
                    nodes.len(),
                    &digest_hex[..16.min(digest_hex.len())]
                )
            })
            .to_string(),
        )
    } else if provider == "atak_cot" {
        (
            "application/xml",
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><event version=\"2.0\" uid=\"thermoedge-sync-{}\" type=\"a-f-G-E-S\" how=\"m-g\"><detail><remarks>bundle sha256:{digest_hex} projects:{} nodes:{}</remarks></detail></event>",
                &digest_hex[..12.min(digest_hex.len())],
                projects.len(),
                nodes.len(),
            ),
        )
    } else {
        (
            "application/json",
            serde_json::json!({
                "event": "thermoedge.portal.sync",
                "bundle_sha256": digest_hex,
                "synced_at": synced_at,
                "projects_count": projects.len(),
                "nodes_count": nodes.len(),
                "nodes": nodes,
            })
            .to_string(),
        )
    };

    let sig_hdr = format!("X-ThermoEdge-Bundle-Sha256: {digest_hex}");
    let ct_hdr = format!("Content-Type: {content_type}");
    let suffix = random_hex(8).unwrap_or_else(|_| "0000".into());
    let tmp_path = std::env::temp_dir().join(format!("tei-portal-sync-{suffix}.dat"));
    let _guard = TempFileGuard(tmp_path.clone());
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let Ok(mut f) = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)
        else {
            return (true, false, 0);
        };
        if f.write_all(body.as_bytes()).is_err() {
            return (true, false, 0);
        }
    }
    #[cfg(not(unix))]
    {
        if std::fs::write(&tmp_path, body.as_bytes()).is_err() {
            return (true, false, 0);
        }
    }
    let data_arg = format!("@{}", tmp_path.display());
    let curl_bin = if std::path::Path::new("/usr/bin/curl").exists() {
        "/usr/bin/curl"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "-o",
        "/dev/null",
        "-w",
        "%{http_code}",
        "--max-time",
        "5",
        "--max-redirs",
        "0",
        "--proto",
        "=https",
        "-X",
        method,
        &url,
        "-H",
        &ct_hdr,
        "-H",
        &sig_hdr,
        "-H",
        "User-Agent: ThermoEdge-PortalSync/1.0",
        "--data-binary",
        &data_arg,
    ]);
    if !secret.trim().is_empty() {
        cmd.args(["-K", "-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());

    let Ok(mut child) = cmd.spawn() else {
        return (true, false, 0);
    };
    if !secret.trim().is_empty() {
        if let Some(mut stdin) = child.stdin.take() {
            let cfg = format!("header = \"Authorization: Bearer {}\"\n", secret.trim());
            let _ = stdin.write_all(cfg.as_bytes());
            drop(stdin);
        }
    }
    let Ok(out) = child.wait_with_output() else {
        return (true, false, 0);
    };
    let code_str = String::from_utf8_lossy(&out.stdout);
    let code = code_str.trim().parse::<u16>().unwrap_or(0);
    (true, (200..300).contains(&code), code)
}

/// POST /api/portals/{id}/sync — compute a verifiable SHA-256 sync bundle receipt against user's workspace and deliver outbound.
pub async fn sync_portal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let authed = request.extensions().get::<AuthenticatedUser>().unwrap().user.clone();
    let now = now_unix();

    let (provider, target, secret_enc, projects, nodes, n_proj, n_nodes, digest_hex) = {
        let data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        let Some(p) = u.connected_portals.iter().find(|p| p.id == id) else {
            return Err(err_json(StatusCode::NOT_FOUND, "portal_not_found", "Portal connection not found."));
        };
        let n_proj = u.saved_projects.len();
        let n_nodes = u.claimed_nodes.len();
        let bundle = serde_json::json!({
            "user_id": u.id,
            "synced_at": now,
            "projects": u.saved_projects,
            "nodes": u.claimed_nodes,
        });
        let bundle_bytes = serde_json::to_vec(&bundle).unwrap_or_default();
        let digest = sha256_hex(&bundle_bytes);
        (
            p.provider.clone(),
            p.target.clone(),
            p.credential_secret.clone(),
            u.saved_projects.clone(),
            u.claimed_nodes.clone(),
            n_proj,
            n_nodes,
            digest,
        )
    };

    let secret_plain = decrypt_portal_secret(&state.auth.master_key, &secret_enc).unwrap_or_default();
    let p_clone = provider.clone();
    let t_clone = target.clone();
    let d_clone = digest_hex.clone();
    let (attempted, delivered_ok, http_status) = tokio::task::spawn_blocking(move || {
        deliver_portal_outbound_blocking(&p_clone, &t_clone, &secret_plain, &d_clone, &projects, &nodes, now)
    })
    .await
    .unwrap_or((false, false, 0));

    let public_portal = {
        let mut data = state.auth.data.lock().unwrap();
        let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
            return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
        };
        let Some(p) = u.connected_portals.iter_mut().find(|p| p.id == id) else {
            return Err(err_json(StatusCode::NOT_FOUND, "portal_not_found", "Portal connection not found."));
        };
        p.last_synced_unix = Some(now);
        p.last_sync_digest = Some(digest_hex.clone());
        p.status = if delivered_ok {
            "delivered".to_string()
        } else {
            "synced".to_string()
        };
        let pub_p = PublicPortalConnection::from(&*p);
        state
            .auth
            .persist_locked(&data)
            .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
        pub_p
    };

    Ok(Json(serde_json::json!({
        "ok": true,
        "portal": public_portal,
        "synced_projects": n_proj,
        "synced_nodes": n_nodes,
        "bundle_sha256": digest_hex,
        "delivery": {
            "attempted": attempted,
            "ok": delivered_ok,
            "http_status": http_status,
        }
    })))
}

/// POST /api/portals/{id}/webhook — inbound external webhook verified with portal secret -> user Cloud Fleet Twin.
pub async fn post_portal_webhook(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let provided = request
        .headers()
        .get("x-thermoedge-webhook-secret")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let bytes = axum::body::to_bytes(request.into_body(), 128 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_body", "Invalid webhook body."))?;

    let owner_id = {
        let data = state.auth.data.lock().unwrap();
        let mut found: Option<(String, String)> = None;
        for u in &data.users {
            if let Some(p) = u.connected_portals.iter().find(|p| p.id == id) {
                found = Some((u.id.clone(), p.credential_secret.clone()));
                break;
            }
        }
        let Some((uid, enc_secret)) = found else {
            return Err(err_json(StatusCode::NOT_FOUND, "portal_not_found", "Portal not found."));
        };
        let expected = decrypt_portal_secret(&state.auth.master_key, &enc_secret).unwrap_or_default();
        if expected.trim().is_empty()
            || provided.is_empty()
            || !ct_eq(provided.as_bytes(), expected.trim().as_bytes())
        {
            return Err(err_json(
                StatusCode::UNAUTHORIZED,
                "invalid_webhook_secret",
                "Missing or invalid x-thermoedge-webhook-secret.",
            ));
        }
        uid
    };

    let val: serde_json::Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| serde_json::json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
    let ingest_req = crate::fleet_twin::FleetIngestReq {
        node_id: val.get("node_id").and_then(|x| x.as_str()).map(str::to_string),
        soc_pct: val.get("soc_pct").and_then(|x| x.as_f64()),
        p_eq: val.get("p_eq").and_then(|x| x.as_f64()),
        frame_hex: val.get("frame_hex").and_then(|x| x.as_str()).map(str::to_string),
        telemetry: Some(val),
        ..Default::default()
    };
    let res = crate::fleet_twin::ingest_for_user(&state.fleet_twins, &owner_id, ingest_req)
        .map_err(|(st, msg)| err_json(st, "ingest_failed", &msg))?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "portal_id": id,
        "merkle_root": res["merkle_root"],
        "frame_sha256": res["frame_sha256"],
        "node_id": res["node_id"],
    })))
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ipv4(mapped);
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6 == Ipv6Addr::LOCALHOST
        }
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_documentation()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
}

fn is_private_ipv4(host: &str) -> bool {
    host.parse::<Ipv4Addr>()
        .map(is_blocked_ipv4)
        .unwrap_or(false)
}

fn extract_https_host_and_port(trimmed_lower: &str) -> Result<(&str, u16), &'static str> {
    if trimmed_lower.starts_with("javascript:")
        || trimmed_lower.starts_with("data:")
        || trimmed_lower.starts_with("file:")
        || trimmed_lower.starts_with("gopher:")
    {
        return Err("URL scheme is not permitted.");
    }
    if trimmed_lower.starts_with("http://") {
        return Err("Custom endpoints and webhooks must use https:// TLS transport.");
    }
    if !trimmed_lower.starts_with("https://") {
        return Err("Endpoint target must be a valid https:// URL.");
    }
    let authority = trimmed_lower
        .trim_start_matches("https://")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
        let end = rest.find(']').ok_or("Invalid IPv6 host syntax.")?;
        let h = &rest[..end];
        let p = rest[end + 1..]
            .strip_prefix(':')
            .and_then(|ps| ps.parse::<u16>().ok())
            .unwrap_or(443);
        (h, p)
    } else if let Some((h, ps)) = host_port.rsplit_once(':') {
        let p = ps.parse::<u16>().map_err(|_| "Invalid port in HTTPS URL.")?;
        (h, p)
    } else {
        (host_port, 443)
    };
    if host.is_empty() {
        return Err("HTTPS endpoint host cannot be empty.");
    }
    Ok((host, port))
}

pub(crate) fn validate_outbound_https_url(target: &str) -> Result<(), &'static str> {
    let lower = target.trim().to_ascii_lowercase();
    let (host, _) = extract_https_host_and_port(&lower)?;
    let literal_blocked = host
        .parse::<IpAddr>()
        .map(is_blocked_ip)
        .unwrap_or(false);
    if literal_blocked
        || host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host == "::"
        || host.starts_with("fc")
        || host.starts_with("fd")
        || host.starts_with("fe80")
        || host == "metadata.google.internal"
        || host.ends_with(".internal")
        || host.ends_with(".local")
        || is_private_ipv4(host)
    {
        return Err("Private network, loopback, and cloud metadata endpoints are blocked by SSRF policy.");
    }
    Ok(())
}

pub(crate) fn resolve_and_check_public_https(target: &str) -> Result<(), &'static str> {
    validate_outbound_https_url(target)?;
    let lower = target.trim().to_ascii_lowercase();
    let (host, port) = extract_https_host_and_port(&lower)?;
    if host.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Outbound HTTPS host DNS resolution failed.")?;
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if is_blocked_ip(addr.ip()) {
            return Err("Resolved destination IP is blocked by outbound SSRF policy.");
        }
    }
    if !saw_any {
        return Err("Outbound HTTPS host resolved to no addresses.");
    }
    Ok(())
}

fn validate_portal_target(provider: &str, target: &str) -> Result<(), &'static str> {
    let lower = target.trim().to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
        || lower.starts_with("gopher:")
    {
        return Err("Portal URL scheme is not permitted.");
    }
    if lower.starts_with("http://") {
        return Err("Custom endpoints and webhooks must use https:// TLS transport.");
    }
    if lower.starts_with("https://") || provider == "custom" {
        validate_outbound_https_url(target)?;
    }
    Ok(())
}

/// GET /api/security/posture — live NIST FIPS 203/204 KAT + API security controls report.
pub async fn get_security_posture() -> Json<serde_json::Value> {
    let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&[0x3Au8; 32]);
    let sig = sk
        .try_sign_with_seed(&[0x1Bu8; 32], b"thermoedge-live-posture", b"THERMOEDGE-API-KAT-V1")
        .ok();
    let dsa_ok = sig
        .as_ref()
        .map(|s| pk.verify(b"thermoedge-live-posture", s, b"THERMOEDGE-API-KAT-V1"))
        .unwrap_or(false);

    let (ek, dk) = ml_kem_768::KG::keygen_from_seed([0x4Cu8; 32], [0x5Du8; 32]);
    let (ssk_enc, ct) = ek.encaps_from_seed(&[0x6Eu8; 32]);
    let kem_ok = dk
        .try_decaps(&ct)
        .map(|ssk_dec| ct_eq(&ssk_enc.into_bytes(), &ssk_dec.into_bytes()))
        .unwrap_or(false);

    Json(serde_json::json!({
        "ok": dsa_ok && kem_ok,
        "pqc_kat_ok": dsa_ok && kem_ok,
        "mldsa65_ok": dsa_ok,
        "mlkem768_ok": kem_ok,
        "algorithms": [
            "ML-DSA-65 (NIST FIPS 204)",
            "ML-KEM-768 (NIST FIPS 203)",
            "WebAuthn FIDO2 P-256 Passkeys",
            "AEAD Encrypt-then-MAC at rest"
        ],
        "controls": {
            "passwordless_only": true,
            "csrf_origin_and_fetch_site": true,
            "ssrf_private_ip_block": true,
            "portal_secret_aead_at_rest": true,
            "rate_limiting": true,
            "security_headers": true,
            "sandboxed_no_std_forge": true
        }
    }))
}

/// DELETE /api/portals/{id} — disconnect external portal and purge stored secret.
pub async fn delete_portal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx_auth = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx_auth, "owner")?;
    let authed = ctx_auth.user.clone();
    let mut data = state.auth.data.lock().unwrap();
    let Some(u) = data.users.iter_mut().find(|u| u.id == authed.id) else {
        return Err(err_json(StatusCode::UNAUTHORIZED, "user_not_found", "Account not found."));
    };
    let before = u.connected_portals.len();
    u.connected_portals.retain(|p| p.id != id);
    if u.connected_portals.len() == before {
        return Err(err_json(StatusCode::NOT_FOUND, "portal_not_found", "Portal connection not found."));
    }
    state
        .auth
        .persist_locked(&data)
        .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ── Multi-User Organization Workspaces & RBAC ─────────────────────────────────

fn org_member_role(org: &OrgWorkspace, user: &PublicUser) -> Option<String> {
    if org.owner_id == user.id {
        return Some("owner".to_string());
    }
    org.members
        .iter()
        .find(|m| m.user_id == user.id || m.email.eq_ignore_ascii_case(&user.email))
        .map(|m| m.role.clone())
}

pub async fn list_orgs(State(state): State<AppState>, request: Request) -> Json<serde_json::Value> {
    let ctx = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    let data = state.auth.data.lock().unwrap();
    let orgs: Vec<serde_json::Value> = data
        .orgs
        .iter()
        .filter_map(|o| {
            let mrole = org_member_role(o, &ctx.user)?;
            let eff = min_role_str(&mrole, &ctx.role);
            Some(serde_json::json!({
                "id": o.id,
                "name": o.name,
                "owner_id": o.owner_id,
                "my_role": eff,
                "members": o.members,
                "audit_log": o.audit_log.iter().rev().take(25).cloned().collect::<Vec<_>>(),
                "created_at_unix": o.created_at_unix,
            }))
        })
        .collect();
    Json(serde_json::json!({ "ok": true, "orgs": orgs }))
}

pub async fn create_org(
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx, "owner")?;
    let bytes = axum::body::to_bytes(request.into_body(), 32 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: CreateOrgRequest = serde_json::from_slice(&bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { name }."))?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(err_json(StatusCode::BAD_REQUEST, "missing_name", "Organization name is required."));
    }
    let suffix = random_hex(6).map_err(|(s, m)| err_json(s, "rng_error", &m))?;
    let now = now_unix();
    let org = OrgWorkspace {
        id: format!("org_{suffix}"),
        name,
        owner_id: ctx.user.id.clone(),
        created_at_unix: now,
        members: vec![OrgMember {
            user_id: ctx.user.id.clone(),
            email: ctx.user.email.clone(),
            role: "owner".to_string(),
            added_at_unix: now,
        }],
        audit_log: vec![OrgAuditEvent {
            timestamp_unix: now,
            actor_email: ctx.user.email.clone(),
            actor_role: "owner".to_string(),
            action: "org.created".to_string(),
            target: format!("org_{suffix}"),
        }],
    };
    let mut data = state.auth.data.lock().unwrap();
    data.orgs.push(org.clone());
    state
        .auth
        .persist_locked(&data)
        .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    Ok(Json(serde_json::json!({ "ok": true, "org": org })))
}

pub async fn upsert_org_member(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    require_min_role(&ctx, "owner")?;
    let bytes = axum::body::to_bytes(request.into_body(), 32 * 1024)
        .await
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "bad_body", "Invalid request body."))?;
    let req: UpsertOrgMemberRequest = serde_json::from_slice(&bytes)
        .map_err(|_| err_json(StatusCode::BAD_REQUEST, "invalid_json", "Expected { email, role }."))?;
    let email = req.email.trim().to_ascii_lowercase();
    if !is_valid_email(&email) {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_email", "Valid member email is required."));
    }
    let Some(role) = normalize_rbac_role(Some(&req.role)) else {
        return Err(err_json(StatusCode::BAD_REQUEST, "invalid_role", "Role must be owner, operator, or auditor."));
    };
    let role = role.to_string();
    let now = now_unix();

    let mut data = state.auth.data.lock().unwrap();
    let existing_uid = data
        .users
        .iter()
        .find(|u| u.email.eq_ignore_ascii_case(&email))
        .map(|u| u.id.clone())
        .unwrap_or_default();
    let Some(org) = data.orgs.iter_mut().find(|o| o.id == id) else {
        return Err(err_json(StatusCode::NOT_FOUND, "org_not_found", "Organization workspace not found."));
    };
    if org_member_role(org, &ctx.user).as_deref() != Some("owner") {
        return Err(err_json(StatusCode::FORBIDDEN, "insufficient_role", "Only org owners can manage members."));
    }
    if let Some(m) = org.members.iter_mut().find(|m| m.email.eq_ignore_ascii_case(&email)) {
        m.role = role.clone();
        if m.user_id.is_empty() && !existing_uid.is_empty() {
            m.user_id = existing_uid;
        }
    } else {
        org.members.push(OrgMember {
            user_id: existing_uid,
            email: email.clone(),
            role: role.clone(),
            added_at_unix: now,
        });
    }
    org.audit_log.push(OrgAuditEvent {
        timestamp_unix: now,
        actor_email: ctx.user.email.clone(),
        actor_role: ctx.role.clone(),
        action: "member.upserted".to_string(),
        target: format!("{email}:{role}"),
    });
    let out_org = org.clone();
    state
        .auth
        .persist_locked(&data)
        .map_err(|(st, msg)| err_json(st, "persist_failed", &msg))?;
    Ok(Json(serde_json::json!({ "ok": true, "org": out_org })))
}

pub async fn get_org_audit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let ctx = request.extensions().get::<AuthenticatedUser>().unwrap().clone();
    let data = state.auth.data.lock().unwrap();
    let Some(org) = data.orgs.iter().find(|o| o.id == id) else {
        return Err(err_json(StatusCode::NOT_FOUND, "org_not_found", "Organization workspace not found."));
    };
    let Some(mrole) = org_member_role(org, &ctx.user) else {
        return Err(err_json(StatusCode::FORBIDDEN, "forbidden", "Not a member of this organization."));
    };
    let eff = min_role_str(&mrole, &ctx.role);
    Ok(Json(serde_json::json!({
        "ok": true,
        "org_id": org.id,
        "name": org.name,
        "my_role": eff,
        "audit_log": org.audit_log.iter().rev().take(50).cloned().collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UploadState, build_router};
    use axum::Router;
    use axum::body::Body;
    use http::{Method, Request as HttpRequest};
    use p256::ecdsa::{SigningKey, signature::Signer};
    use p256::pkcs8::EncodePublicKey;
    use std::sync::Arc;
    use tei_cost_surface::default_substrates;
    use tei_stack::Stack;
    use tower::ServiceExt;

    struct TempFile {
        path: PathBuf,
    }
    impl TempFile {
        fn new(prefix: &str) -> Self {
            let r = random_hex(6).unwrap();
            Self {
                path: std::env::temp_dir().join(format!("{prefix}_{r}.json")),
            }
        }
    }
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(self.path.with_extension("key"));
        }
    }

    fn test_app() -> (Router, TempFile) {
        let temp = TempFile::new("tei_passwordless_test");
        let stack_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/stack.json");
        let stack = Stack::load_from_path(stack_path.to_str().unwrap()).expect("load stack.json");
        let substrates = Arc::new(default_substrates(stack.clone()));
        let state = AppState {
            stack,
            substrates,
            uploads: Arc::new(UploadState::default()),
            calibration: Arc::new(Mutex::new(None)),
            calibration_path: Arc::new(temp.path.with_extension("cal.json")),
            reports_path: Arc::new(temp.path.with_extension("rep.jsonl")),
            reports_lock: Arc::new(Mutex::new(())),
            forge: Arc::new(None),
            auth: Arc::new(AuthStore::load_or_new(temp.path.clone())),
            fleet_twins: Arc::new(crate::fleet_twin::FleetTwinsStore::load_or_new(
                temp.path.with_extension("ft.json"),
            )),
            orders: Arc::new(crate::orders::OrdersStore::load_or_new(
                temp.path.with_extension("ord.json"),
            )),
        };
        (build_router(state), temp)
    }

    #[tokio::test]
    async fn passwordless_passkey_email_otp_and_connected_portals_lifecycle() {
        unsafe { std::env::set_var("TEI_DEV_ECHO_OTP", "1"); }
        let (app, _tmp) = test_app();

        // 1. Unauthenticated checks: /api/auth/session -> 200 authenticated:false; /api/portals -> 401
        let s_resp = app
            .clone()
            .oneshot(HttpRequest::builder().uri("/api/auth/session").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(s_resp.status(), StatusCode::OK);
        let sv: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(s_resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(sv["authenticated"], false);

        let unauth_portals = app
            .clone()
            .oneshot(HttpRequest::builder().uri("/api/portals").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(unauth_portals.status(), StatusCode::UNAUTHORIZED);

        // 2. WebAuthn Passkey Registration using a real P-256 ECDSA keypair
        let start_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/passkey/start")
                    .header("content-type", "application/json")
                    .header("origin", "https://thermoedge.ai")
                    .body(Body::from(
                        r#"{"email":"passkey@thermoedge.ai","name":"Passkey User","organization":"Coastal Ops"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(start_resp.status(), StatusCode::OK);
        let start_json: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(start_resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(start_json["ceremony"], "register");
        assert_eq!(start_json["publicKey"]["rp"]["id"], "thermoedge.ai");
        let ch_id = start_json["challenge_id"].as_str().unwrap().to_string();
        let ch_b64 = start_json["publicKey"]["challenge"].as_str().unwrap().to_string();

        let signing_key = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let spki_der = signing_key.verifying_key().to_public_key_der().unwrap();
        let cred_id_raw = b"test-passkey-cred-01";
        let cred_id_b64 = b64url_encode(cred_id_raw);
        let rp_hash = sha256_bytes(b"thermoedge.ai");

        let mut reg_auth_data = Vec::new();
        reg_auth_data.extend_from_slice(&rp_hash);
        reg_auth_data.push(0x45); // UP | UV | AT
        reg_auth_data.extend_from_slice(&1u32.to_be_bytes());
        reg_auth_data.extend_from_slice(&[0u8; 16]); // AAGUID
        reg_auth_data.extend_from_slice(&(cred_id_raw.len() as u16).to_be_bytes());
        reg_auth_data.extend_from_slice(cred_id_raw);

        let reg_client_json = serde_json::json!({
            "type": "webauthn.create",
            "challenge": ch_b64,
            "origin": "https://thermoedge.ai",
        })
        .to_string();

        let fin_resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/passkey/finish")
                    .header("content-type", "application/json")
                    .header("x-edge-original-host", "thermoedge.ai")
                    .header("x-forwarded-proto", "https")
                    .body(Body::from(
                        serde_json::json!({
                            "challenge_id": ch_id,
                            "credential": {
                                "id": cred_id_b64,
                                "response": {
                                    "clientDataJSON": b64url_encode(reg_client_json.as_bytes()),
                                    "authenticatorData": b64url_encode(&reg_auth_data),
                                    "publicKeySpki": b64url_encode(spki_der.as_bytes()),
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(fin_resp.status(), StatusCode::OK);
        let cookie = fin_resp.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().to_string();
        assert!(cookie.contains("Domain=.thermoedge.ai"));
        let fin_json: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(fin_resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        let tok1 = fin_json["session_token"].as_str().unwrap().to_string();
        assert_eq!(fin_json["user"]["passkey_count"], 1);

        // 3. Logout then sign back in with Passkey Assertion + ECDSA signature
        let _ = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/logout")
                    .header("authorization", format!("Bearer {tok1}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let a_start = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/passkey/start")
                    .header("content-type", "application/json")
                    .header("origin", "https://studio.thermoedge.ai")
                    .body(Body::from(r#"{"email":"passkey@thermoedge.ai"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(a_start.status(), StatusCode::OK);
        let a_json: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(a_start.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(a_json["ceremony"], "authenticate");
        let a_ch_id = a_json["challenge_id"].as_str().unwrap();
        let a_ch_b64 = a_json["publicKey"]["challenge"].as_str().unwrap();

        let mut get_auth_data = Vec::new();
        get_auth_data.extend_from_slice(&rp_hash);
        get_auth_data.push(0x05);
        get_auth_data.extend_from_slice(&2u32.to_be_bytes());
        let get_client_json = serde_json::json!({
            "type": "webauthn.get",
            "challenge": a_ch_b64,
            "origin": "https://studio.thermoedge.ai",
        })
        .to_string();
        let mut msg = get_auth_data.clone();
        msg.extend_from_slice(&sha256_bytes(get_client_json.as_bytes()));
        let sig: Signature = signing_key.sign(&msg);
        let sig_der = sig.to_der();

        let a_fin = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/passkey/finish")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "challenge_id": a_ch_id,
                            "credential": {
                                "id": cred_id_b64,
                                "response": {
                                    "clientDataJSON": b64url_encode(get_client_json.as_bytes()),
                                    "authenticatorData": b64url_encode(&get_auth_data),
                                    "signature": b64url_encode(sig_der.as_bytes()),
                                }
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(a_fin.status(), StatusCode::OK);
        let tok2 = serde_json::from_slice::<serde_json::Value>(
            &axum::body::to_bytes(a_fin.into_body(), usize::MAX).await.unwrap(),
        )
        .unwrap()["session_token"]
            .as_str()
            .unwrap()
            .to_string();

        // 4. Connect Portals (GitHub, Gmail, Dropbox, Custom), confirm secrets encrypted on disk & masked, sync, and disconnect
        for (prov, target, secret) in [
            ("github", "caltrans/hwy1-corridors", "ghp_super_secret_token_9999"),
            ("gmail", "ops@thermoedge.ai", ""),
            ("dropbox", "/Apps/ThermoEdge/Hwy1", "sl.B.dropbox_secret_4321"),
            ("custom", "https://scada.coastal.gov/webhook", "custom_secret_7777"),
        ] {
            let p_res = app
                .clone()
                .oneshot(
                    HttpRequest::builder()
                        .method(Method::POST)
                        .uri("/api/portals")
                        .header("content-type", "application/json")
                        .header("authorization", format!("Bearer {tok2}"))
                        .body(Body::from(
                            serde_json::json!({
                                "provider": prov,
                                "target": target,
                                "secret": secret,
                                "scopes": ["corridor.kdl sync", "alerts"]
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(p_res.status(), StatusCode::OK);
        }

        // Verify at-rest encryption on disk (no plaintext secret stored in JSON)
        let raw_store_disk = std::fs::read_to_string(&_tmp.path).unwrap();
        assert!(!raw_store_disk.contains("ghp_super_secret_token_9999"));
        assert!(!raw_store_disk.contains("sl.B.dropbox_secret_4321"));
        assert!(raw_store_disk.contains("enc:v1:"));

        // Verify SSRF block on metadata/private endpoint
        let ssrf_res = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/portals")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {tok2}"))
                    .body(Body::from(
                        r#"{"provider":"custom","target":"https://169.254.169.254/latest/meta-data"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ssrf_res.status(), StatusCode::BAD_REQUEST);

        // Verify cookie CSRF rejection when Origin or Sec-Fetch-Site is cross-site
        let sess_cookie = cookie.split(';').next().unwrap().to_string();
        let csrf_res = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/portals")
                    .header("content-type", "application/json")
                    .header("cookie", &sess_cookie)
                    .header("origin", "https://evil.example")
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::from(r#"{"provider":"github","target":"a/b"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(csrf_res.status(), StatusCode::FORBIDDEN);

        // Verify /api/security/posture and strict response headers
        let sec_res = app
            .clone()
            .oneshot(HttpRequest::builder().uri("/api/security/posture").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(sec_res.status(), StatusCode::OK);
        assert_eq!(
            sec_res.headers().get("x-content-type-options").unwrap().to_str().unwrap(),
            "nosniff"
        );
        assert_eq!(
            sec_res.headers().get("x-frame-options").unwrap().to_str().unwrap(),
            "DENY"
        );
        let sec_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(sec_res.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(sec_v["pqc_kat_ok"], true);

        let list_p = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/api/portals")
                    .header("authorization", format!("Bearer {tok2}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_p.status(), StatusCode::OK);
        let p_bytes = axum::body::to_bytes(list_p.into_body(), usize::MAX).await.unwrap();
        let p_str = String::from_utf8(p_bytes.to_vec()).unwrap();
        assert!(!p_str.contains("ghp_super_secret_token_9999"));
        assert!(!p_str.contains("sl.B.dropbox_secret_4321"));
        let p_json: serde_json::Value = serde_json::from_str(&p_str).unwrap();
        assert_eq!(p_json["portals"].as_array().unwrap().len(), 4);
        let gh_id = p_json["portals"][0]["id"].as_str().unwrap();

        let sync_p = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri(format!("/api/portals/{gh_id}/sync"))
                    .header("authorization", format!("Bearer {tok2}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sync_p.status(), StatusCode::OK);
        let sync_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(sync_p.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(sync_v["bundle_sha256"].as_str().unwrap().len(), 64);

        // 4b. Inbound Portal Webhook verification (401 on wrong secret, 200 on matching secret -> Cloud Twin)
        let bad_wh = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri(format!("/api/portals/{gh_id}/webhook"))
                    .header("content-type", "application/json")
                    .header("x-thermoedge-webhook-secret", "wrong-secret")
                    .body(Body::from(r#"{"node_id":"wh-node-1","soc_pct":95.0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_wh.status(), StatusCode::UNAUTHORIZED);

        let ok_wh = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri(format!("/api/portals/{gh_id}/webhook"))
                    .header("content-type", "application/json")
                    .header("x-thermoedge-webhook-secret", "ghp_super_secret_token_9999")
                    .body(Body::from(r#"{"node_id":"wh-node-1","soc_pct":95.0,"p_eq":0.85}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_wh.status(), StatusCode::OK);
        let wh_json: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(ok_wh.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(wh_json["node_id"], "wh-node-1");

        // 5. Email 6-digit OTP sign-in
        let em_start = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/email/start")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"email":"otp@thermoedge.ai","name":"OTP Ops"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(em_start.status(), StatusCode::OK);
        let em_json: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(em_start.into_body(), usize::MAX).await.unwrap()).unwrap();
        let dev_code = em_json["dev_code"].as_str().unwrap();

        let em_ver = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/auth/email/verify")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "email": "otp@thermoedge.ai", "code": dev_code }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(em_ver.status(), StatusCode::OK);

        // 6. Multi-User Organization Workspace & Scoped RBAC enforcement (Owner > Operator > Auditor)
        let mk_org = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/orgs")
                    .header("authorization", format!("Bearer {tok2}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"Caltrans District 5"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mk_org.status(), StatusCode::OK);
        let org_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(mk_org.into_body(), usize::MAX).await.unwrap()).unwrap();
        let org_id = org_v["org"]["id"].as_str().unwrap().to_string();

        let mk_pat = |role: &'static str| {
            let app_c = app.clone();
            let t_owner = tok2.clone();
            async move {
                let r = app_c
                    .oneshot(
                        HttpRequest::builder()
                            .method(Method::POST)
                            .uri("/api/auth/tokens")
                            .header("authorization", format!("Bearer {t_owner}"))
                            .header("content-type", "application/json")
                            .body(Body::from(serde_json::json!({ "label": role, "role": role }).to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                let v: serde_json::Value =
                    serde_json::from_slice(&axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
                v["token"]["plaintext_token"].as_str().unwrap().to_string()
            }
        };
        let pat_op = mk_pat("operator").await;
        let pat_aud = mk_pat("auditor").await;

        // Auditor: GET /api/fleet/twin -> 200; POST /api/fleet/ingest -> 403; POST /api/fleet/ota -> 403
        let aud_get = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri("/api/fleet/twin")
                    .header("authorization", format!("Bearer {pat_aud}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(aud_get.status(), StatusCode::OK);

        let aud_ing = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/fleet/ingest")
                    .header("authorization", format!("Bearer {pat_aud}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"node_id":"rbac-test"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(aud_ing.status(), StatusCode::FORBIDDEN);

        // Operator: POST /api/fleet/ingest -> 200; POST /api/fleet/ota -> 403
        let op_ing = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/fleet/ingest")
                    .header("authorization", format!("Bearer {pat_op}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"node_id":"rbac-test","soc_pct":90.0}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(op_ing.status(), StatusCode::OK);

        let op_ota = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::POST)
                    .uri("/api/fleet/ota")
                    .header("authorization", format!("Bearer {pat_op}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"target_version":"v2.5","brick_id":"ice_fog_v2x"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(op_ota.status(), StatusCode::FORBIDDEN);

        // Audit log readable by auditor & records org.created + fleet.ingest
        let aud_log = app
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/api/orgs/{org_id}/audit"))
                    .header("authorization", format!("Bearer {pat_aud}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(aud_log.status(), StatusCode::OK);
        let log_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(aud_log.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert!(log_v["audit_log"].as_array().unwrap().len() >= 2);
    }

    #[tokio::test]
    async fn public_parity_orders_and_mcp_endpoints_work_end_to_end() {
        let (app, _tmp) = test_app();

        for path in [
            "/api/showcase/life-kit",
            "/api/fleet/surface-posture",
            "/api/fleet/spatial-pnt",
            "/api/fleet/pai-science",
            "/api/orders/catalog",
            "/.well-known/mcp.json",
            "/.well-known/agent-card.json",
        ] {
            let r = app
                .clone()
                .oneshot(HttpRequest::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "path {path} did not return 200");
        }

        let rsv = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/api/orders/reserve")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"kit_id":"resort_club","contact_name":"Test Buyer","contact_email":"buyer@club.example","property_name":"Test Club"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rsv.status(), StatusCode::OK);
        let rsv_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(rsv.into_body(), usize::MAX).await.unwrap()).unwrap();
        let rsv_id = rsv_v["reservation_id"].as_str().unwrap();
        assert!(rsv_id.starts_with("TE-RSV-"));

        let rec = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/api/orders/receipt/{rsv_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rec.status(), StatusCode::OK);
        let rec_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(rec.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(rec_v["contact_email"], "b***@club.example");

        let mcp = app
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mcp.status(), StatusCode::OK);
        let mcp_v: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(mcp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert!(mcp_v["result"]["tools"].as_array().unwrap().len() >= 10);
    }
}
