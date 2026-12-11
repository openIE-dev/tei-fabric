#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use p256::ecdsa::{Signature, SigningKey, VerifyingKey, signature::Signer, signature::Verifier};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Deterministic P-256 ECDSA keypair derived from a domain seed (no OS entropy needed for wasm32).
#[derive(Clone)]
pub struct NodeSigner {
    pub label: String,
    pub pubkey_hex: String,
    signing_key: SigningKey,
}

impl NodeSigner {
    pub fn from_seed(label: impl Into<String>, domain_seed: &str) -> Self {
        let label = label.into();
        let mut ctr: u32 = 0;
        loop {
            let mut hasher = Sha256::new();
            hasher.update(b"TEI-REALITY-P256-SEED-V1:");
            hasher.update(domain_seed.as_bytes());
            hasher.update(ctr.to_le_bytes());
            let digest = hasher.finalize();
            if let Ok(sk) = SigningKey::from_bytes((&digest[..]).into()) {
                let vk = VerifyingKey::from(&sk);
                let encoded = vk.to_encoded_point(true);
                return Self {
                    label,
                    pubkey_hex: hex_encode(encoded.as_bytes()),
                    signing_key: sk,
                };
            }
            ctr = ctr.wrapping_add(1);
        }
    }

    pub fn sign_canonical(&self, canonical_payload: &str) -> String {
        let sig: Signature = self.signing_key.sign(canonical_payload.as_bytes());
        hex_encode(sig.to_bytes().as_slice())
    }
}

pub fn verify_canonical_signature(pubkey_hex: &str, canonical_payload: &str, sig_hex: &str) -> bool {
    let Ok(pk_bytes) = hex_decode(pubkey_hex) else {
        return false;
    };
    let Ok(sig_bytes) = hex_decode(sig_hex) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_sec1_bytes(&pk_bytes) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(&sig_bytes) else {
        return false;
    };
    vk.verify(canonical_payload.as_bytes(), &sig).is_ok()
}

pub fn sha256_hex(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    hex_encode(&h.finalize())
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return Err("odd hex length".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for chunk in s.as_bytes().chunks_exact(2) {
        let hi = from_hex_digit(chunk[0])?;
        let lo = from_hex_digit(chunk[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_digit(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(10 + b - b'a'),
        b'A'..=b'F' => Ok(10 + b - b'A'),
        _ => Err("invalid hex digit".into()),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LedgerError {
    ImmutableForecast(String),
    InvalidSignature(String),
}

impl core::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ImmutableForecast(id) => write!(f, "forecast '{id}' is sealed and append-only; edits are refused"),
            Self::InvalidSignature(id) => write!(f, "signature verification failed for '{id}'"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    pub kind: String,
    pub location: String,
    pub owner: String,
    pub linked_markets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    pub id: String,
    pub entity_id: String,
    pub signal_family: String,
    pub modality: String,
    pub measure: String,
    pub raw_value: f64,
    pub raw_unit: String,
    pub corrected_value: f64,
    pub corrected_unit: String,
    pub conditions: String,
    pub valid_time_s: i64,
    pub known_time_s: i64,
    pub source: String,
    pub tier: u8,
    pub clock_accuracy_ns: u64,
    pub gnss_skew_ns: i64,
    pub pubkey_hex: String,
    pub signature_hex: String,
    pub verified: bool,
    pub quarantined: bool,
    pub quarantine_reason: Option<String>,
}

impl Observation {
    pub fn canonical_message(&self) -> String {
        format!(
            "OBS|{}|{}|{}|{:.6}|{:.6}|{}|{}|{}",
            self.id,
            self.entity_id,
            self.measure,
            self.raw_value,
            self.corrected_value,
            self.valid_time_s,
            self.known_time_s,
            self.source
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub entities: Vec<String>,
    pub valid_time_s: i64,
    pub known_time_s: i64,
    pub confidence: f64,
    pub source_observation_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForceTerm {
    pub id: String,
    pub target: String,
    pub cluster: String,
    pub cause_key: String,
    pub sign: f64,
    pub magnitude: f64,
    pub confidence_weight: f64,
    pub variance: f64,
    pub half_life_s: f64,
    pub valid_time_s: i64,
    pub known_time_s: i64,
    pub mechanism: String,
    pub source_event_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThresholdSpec {
    pub id: String,
    pub target: String,
    pub level: f64,
    pub kind: String,
    pub mechanism: String,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchNode {
    pub id: String,
    pub parent_id: String,
    pub label: String,
    pub assumptions: String,
    pub weight: f64,
    pub prior_weight: f64,
    pub expected_shift_pct: f64,
    pub horizon_s: i64,
    pub deciding_event: String,
    pub affected_markets: Vec<String>,
    pub known_time_s: i64,
    pub pruned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropagationLink {
    pub source_market: String,
    pub target_market: String,
    pub sign: f64,
    pub typical_lag_s: i64,
    pub strength: f64,
    pub mechanism: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastRecord {
    pub forecast_id: String,
    pub target: String,
    pub quantiles: [f64; 5], // p10, p25, p50, p75, p90
    pub horizon_s: i64,
    pub model_version: String,
    pub code_hash: String,
    pub input_ids: Vec<String>,
    pub issued_time_s: i64,
    pub known_time_s: i64,
    pub pubkey_hex: String,
    pub signature_hex: String,
}

impl ForecastRecord {
    pub fn canonical_message(&self) -> String {
        format!(
            "FCAST|{}|{}|{:.4},{:.4},{:.4}|{}|{}|{}|{}",
            self.forecast_id,
            self.target,
            self.quantiles[0],
            self.quantiles[2],
            self.quantiles[4],
            self.horizon_s,
            self.model_version,
            self.issued_time_s,
            self.known_time_s
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutcomeRecord {
    pub forecast_id: String,
    pub realized_value: f64,
    pub resolved_time_s: i64,
    pub known_time_s: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionLogEntry {
    pub step_seq: u64,
    pub tool_name: String,
    pub target: String,
    pub rationale: String,
    pub payload_hash: String,
    pub data_control_isolated: bool,
    pub approved_by: String,
    pub known_time_s: i64,
    pub allowed: bool,
    pub signature_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayView {
    pub as_of_known_s: i64,
    pub observations: Vec<Observation>,
    pub events: Vec<EventRecord>,
    pub forces: Vec<ForceTerm>,
    pub thresholds: Vec<ThresholdSpec>,
    pub branches: Vec<BranchNode>,
    pub links: Vec<PropagationLink>,
    pub forecasts: Vec<ForecastRecord>,
    pub outcomes: Vec<OutcomeRecord>,
    pub actions: Vec<ActionLogEntry>,
    pub lookahead_filtered_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct BitemporalLedger {
    pub entities: BTreeMap<String, Entity>,
    pub observations: Vec<Observation>,
    pub events: Vec<EventRecord>,
    pub forces: Vec<ForceTerm>,
    pub thresholds: Vec<ThresholdSpec>,
    pub branches: Vec<BranchNode>,
    pub links: Vec<PropagationLink>,
    pub forecasts: BTreeMap<String, ForecastRecord>,
    pub forecast_order: Vec<String>,
    pub outcomes: Vec<OutcomeRecord>,
    pub actions: Vec<ActionLogEntry>,
}

impl BitemporalLedger {
    pub fn record_entity(&mut self, entity: Entity) {
        self.entities.insert(entity.id.clone(), entity);
    }

    pub fn record_observation(&mut self, obs: Observation) -> Result<(), LedgerError> {
        let msg = obs.canonical_message();
        if !verify_canonical_signature(&obs.pubkey_hex, &msg, &obs.signature_hex) {
            return Err(LedgerError::InvalidSignature(obs.id));
        }
        self.observations.push(obs);
        Ok(())
    }

    pub fn record_event(&mut self, ev: EventRecord) {
        self.events.push(ev);
    }

    pub fn record_force(&mut self, force: ForceTerm) {
        self.forces.push(force);
    }

    pub fn record_threshold(&mut self, t: ThresholdSpec) {
        self.thresholds.push(t);
    }

    pub fn record_branch(&mut self, b: BranchNode) {
        self.branches.push(b);
    }

    pub fn record_link(&mut self, l: PropagationLink) {
        self.links.push(l);
    }

    pub fn record_forecast(&mut self, f: ForecastRecord) -> Result<(), LedgerError> {
        if self.forecasts.contains_key(&f.forecast_id) {
            return Err(LedgerError::ImmutableForecast(f.forecast_id));
        }
        let msg = f.canonical_message();
        if !verify_canonical_signature(&f.pubkey_hex, &msg, &f.signature_hex) {
            return Err(LedgerError::InvalidSignature(f.forecast_id));
        }
        self.forecast_order.push(f.forecast_id.clone());
        self.forecasts.insert(f.forecast_id.clone(), f);
        Ok(())
    }

    pub fn record_outcome(&mut self, o: OutcomeRecord) {
        self.outcomes.push(o);
    }

    pub fn record_action(&mut self, a: ActionLogEntry) {
        self.actions.push(a);
    }

    /// Reconstructs strictly what the engine knew by `as_of_known_s` — zero lookahead leaks.
    pub fn replay(&self, as_of_known_s: i64) -> ReplayView {
        let obs_total = self.observations.len();
        let observations: Vec<_> = self
            .observations
            .iter()
            .filter(|o| o.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let ev_total = self.events.len();
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let f_total = self.forces.len();
        let forces: Vec<_> = self
            .forces
            .iter()
            .filter(|f| f.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let branches: Vec<_> = self
            .branches
            .iter()
            .filter(|b| b.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let fc_total = self.forecast_order.len();
        let forecasts: Vec<_> = self
            .forecast_order
            .iter()
            .filter_map(|id| self.forecasts.get(id))
            .filter(|fc| fc.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let outcomes: Vec<_> = self
            .outcomes
            .iter()
            .filter(|o| o.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let actions: Vec<_> = self
            .actions
            .iter()
            .filter(|a| a.known_time_s <= as_of_known_s)
            .cloned()
            .collect();

        let filtered = (obs_total - observations.len())
            + (ev_total - events.len())
            + (f_total - forces.len())
            + (fc_total - forecasts.len());

        ReplayView {
            as_of_known_s,
            observations,
            events,
            forces,
            thresholds: self.thresholds.clone(),
            branches,
            links: self.links.clone(),
            forecasts,
            outcomes,
            actions,
            lookahead_filtered_count: filtered,
        }
    }
}
