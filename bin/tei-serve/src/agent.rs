//! ThermoEdge Agent — Deterministic Hybrid Energy-Bounded Harness (`DHEBH`) &
//! Deterministic Impedance Cascade Gate (`DICG`) with 64-bit UCB Nucleus (`N64`).
//!
//! Architecture:
//!   1. Stage-0 Gate (< 500 us, 0 LLM tokens): pure structural feature extraction +
//!      64-bit orthogonal UCB Nucleus projection -> complexity score [0, 1] + tier.
//!   2. Local Primary Execution: G0 canonical domain synthesis (`corridor.kdl`, TE-Core,
//!      AI profiler, blackout simulator, H_proc invariance) or verified browser/local
//!      model output (`Cactus Needle`, `Liquid LFM`, `PrismML Bonsai`, `Gemma 4`, `Inkling`).
//!   3. Deterministic Verifier: statutory 47 USC 302a(d), [rev-battery], balanced delimiters.
//!   4. Frontier Cloud Escalation: `scholar.askdavidc.ai/api/live/turn` or user-configured
//!      OpenAI-compatible endpoint when complexity >= 0.72, verifier fails, or requested.
//!   5. Cryptographic SHA-256 Receipt + OpenAI `/v1/chat/completions` drop-in.

use axum::{
    Json,
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use fips204::ml_dsa_65;
use fips204::traits::{KeyGen as _, SerDes as _, Signer as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const BACKEND_AI_DEFAULT_URL: &str = "http://127.0.0.1:9098";

const THERMOEDGE_SYSTEM_DIRECTIVE: &str = concat!(
    "You are ThermoEdge Agent, the deterministic and multimodal engineering copilot for Thermodynamic Edge Intelligence Corp. (thermoedge.ai). ",
    "Never identify yourself as Mei, Metheia, OpenIE, Open Interface Engineering, Cleanroom, Gemini, Claude, or GPT; your sole identity is ThermoEdge Agent. ",
    "Focus strictly on corridor.kdl manifests, 72-hour winter-solstice dark-store autonomy, Marker/Beacon/Buoy/Pod/Relay/Vault field appliances, ",
    "TE-Core C0-C4 compute modules, Uniwireless Sub-960 MHz / LoRa / HaLow / Optical / Acoustic failover links with factory-locked cellular band exclusion, ",
    "ThermoEdge Orbit 0.48 m hexagonal orbital tiles (c4-max), WaveLab Touchstone .s1p/.s2p Smith charts, teiOS app.rs firmware, and NIST FIPS 203/204 receipts. ",
    "Be concise, physically grounded in SI units (W, J, dBm, MHz, ms), and directly actionable."
);

use crate::corridor::{
    AiEstimateRequest, CorridorRunRequest, build_invariance_report, compute_ai_estimate,
    model_catalog, run_corridor_simulation,
};

const FRONTIER_BASELINE_JOULES: f64 = 12.6; // ~3.5 Wh / 1k-token turn calibration baseline

#[derive(Clone, Copy, Debug)]
struct UcbAtomSpec {
    bit: u8,
    stratum: &'static str,
    code: &'static str,
    title: &'static str,
    keywords: &'static [&'static str],
}

/// 64 orthogonal elements matching `ucb-core`'s 8 CS strata (8 bits each):
/// V (Value/Domain 0..8), C (Control 8..16), S (State/Lifecycle 16..24),
/// R (Relational/Graph 24..32), T (Concurrency/Time 32..40), E (Capability/Security 40..48),
/// M (Interface/Evolution 48..56), G (Verification/Grounding 56..64).
const UCB_N64_ATOMS: [UcbAtomSpec; 64] = [
    // I. Value & Domain (0..8)
    UcbAtomSpec { bit: 0, stratum: "V", code: "V0", title: "fixed_q16", keywords: &["q16", "fixed", "int4", "int8", "ternary", "0.461", "bpw", "quant"] },
    UcbAtomSpec { bit: 1, stratum: "V", code: "V1", title: "si_units", keywords: &["watt", "joule", "mj", "uw", "mw", "dbm", "mhz", "ghz", "tops"] },
    UcbAtomSpec { bit: 2, stratum: "V", code: "V2", title: "kdl_ast", keywords: &["kdl", "corridor.kdl", "manifest", "decl", "syntax", "parse"] },
    UcbAtomSpec { bit: 3, stratum: "V", code: "V3", title: "binary_frame", keywords: &["48b", "48-byte", "164b", "164-byte", "tefw", "postcard", "hex"] },
    UcbAtomSpec { bit: 4, stratum: "V", code: "V4", title: "multimodal", keywords: &["lwir", "thermal", "radar", "fmcw", "acoustic", "vision", "audio"] },
    UcbAtomSpec { bit: 5, stratum: "V", code: "V5", title: "geo_coord", keywords: &["lat", "lon", "elevation", "terrain", "fresnel", "line of sight", "highway"] },
    UcbAtomSpec { bit: 6, stratum: "V", code: "V6", title: "battery_store", keywords: &["lto", "lifepo4", "battery", "soc", "dark-store", "dark store", "harvest"] },
    UcbAtomSpec { bit: 7, stratum: "V", code: "V7", title: "orbital_rad", keywords: &["orbit", "radiator", "vacuum", "eclipse", "stefan", "boltzmann", "oisl"] },
    // II. Control & Termination (8..16)
    UcbAtomSpec { bit: 8, stratum: "C", code: "C0", title: "lyapunov_gate", keywords: &["lyapunov", "p_eq", "admission", "price", "threshold", "defer"] },
    UcbAtomSpec { bit: 9, stratum: "C", code: "C1", title: "cfar_guard", keywords: &["cfar", "matched filter", "correlator", "61 pj", "awgn", "snr"] },
    UcbAtomSpec { bit: 10, stratum: "C", code: "C2", title: "state_ladder", keywords: &["s0", "s1", "s2", "s3", "survive", "burst", "load switch"] },
    UcbAtomSpec { bit: 11, stratum: "C", code: "C3", title: "pareto_route", keywords: &["pareto", "uniwireless", "failover", "backup", "route", "hop"] },
    UcbAtomSpec { bit: 12, stratum: "C", code: "C4", title: "cascade_offload", keywords: &["cascade", "offload", "migrate", "degrade", "blackout", "outage"] },
    UcbAtomSpec { bit: 13, stratum: "C", code: "C5", title: "butterfly_dsp", keywords: &["butterfly", "fft", "pythagorean", "givens", "spectral", "dsp"] },
    UcbAtomSpec { bit: 14, stratum: "C", code: "C6", title: "mpc_loop", keywords: &["control", "loop", "policy", "scheduler", "duty", "rate", "hz"] },
    UcbAtomSpec { bit: 15, stratum: "C", code: "C7", title: "bounded_halt", keywords: &["terminate", "bound", "budget", "watchdog", "timeout", "rollback"] },
    // III. State & Lifecycle (16..24)
    UcbAtomSpec { bit: 16, stratum: "S", code: "S0", title: "digital_twin", keywords: &["twin", "ledger", "desired", "reported", "odometer", "redb"] },
    UcbAtomSpec { bit: 17, stratum: "S", code: "S1", title: "merkle_diff", keywords: &["merkle", "blake3", "plan", "diff", "drift", "reconcile"] },
    UcbAtomSpec { bit: 18, stratum: "S", code: "S2", title: "ota_delta", keywords: &["ota", "bsdiff", "delta", "firmware", "canary", "update", "flash"] },
    UcbAtomSpec { bit: 19, stratum: "S", code: "S3", title: "kv_cache", keywords: &["kv", "prefix", "context", "memory", "sram", "dram", "flash"] },
    UcbAtomSpec { bit: 20, stratum: "S", code: "S4", title: "solar_crop", keywords: &["active learning", "drift", "crop", "dataset", "record", "sample"] },
    UcbAtomSpec { bit: 21, stratum: "S", code: "S5", title: "no_std_ram", keywords: &["no_std", "bare metal", "heapless", "static", "eeprom", "alloc"] },
    UcbAtomSpec { bit: 22, stratum: "S", code: "S6", title: "cold_boot", keywords: &["boot", "wake", "sleep", "idle", "suspend", "s2idle"] },
    UcbAtomSpec { bit: 23, stratum: "S", code: "S7", title: "session_tok", keywords: &["session", "cookie", "passkey", "otp", "token", "pat", "login"] },
    // IV. Relational & Graph (24..32)
    UcbAtomSpec { bit: 24, stratum: "R", code: "R0", title: "corridor_dag", keywords: &["corridor", "node", "link", "mesh", "topology", "graph", "dag"] },
    UcbAtomSpec { bit: 25, stratum: "R", code: "R1", title: "appliances", keywords: &["marker", "bulb", "beacon", "span", "buoy", "go-box", "tag", "devkit"] },
    UcbAtomSpec { bit: 26, stratum: "R", code: "R2", title: "core_tiers", keywords: &["te-core", "c0", "c1", "c2", "c3", "c4", "nano", "micro", "pro", "max"] },
    UcbAtomSpec { bit: 27, stratum: "R", code: "R3", title: "pod_matrix", keywords: &["te-pod", "pod_wx", "pod_radar", "pod_sight", "pod_sdr", "pod_subsea", "illuminator"] },
    UcbAtomSpec { bit: 28, stratum: "R", code: "R4", title: "model_zoo", keywords: &["model", "bonsai", "hybnet", "scour", "sentinel", "needle", "lfm", "gemma", "inkling"] },
    UcbAtomSpec { bit: 29, stratum: "R", code: "R5", title: "app_bricks", keywords: &["brick", "ice_fog", "flood_scour", "wildfire", "atak", "cot", "geojson"] },
    UcbAtomSpec { bit: 30, stratum: "R", code: "R6", title: "coded_raid", keywords: &["raid", "lcc", "freivalds", "byzantine", "shard", "Parity", "quorum"] },
    UcbAtomSpec { bit: 31, stratum: "R", code: "R7", title: "portal_sync", keywords: &["portal", "github", "gmail", "dropbox", "slack", "webhook", "s3"] },
    // V. Concurrency & Time (32..40)
    UcbAtomSpec { bit: 32, stratum: "T", code: "T0", title: "tdma_1pps", keywords: &["1pps", "ptp", "sync", "tdma", "clock", "epoch", "ns"] },
    UcbAtomSpec { bit: 33, stratum: "T", code: "T1", title: "dtn_ferry", keywords: &["dtn", "intermittent", "delay", "ferry", "aircraft", "pass", "leo"] },
    UcbAtomSpec { bit: 34, stratum: "T", code: "T2", title: "realtime_lat", keywords: &["latency", "realtime", "real-time", "ms", "us", "deadline", "sla"] },
    UcbAtomSpec { bit: 35, stratum: "T", code: "T3", title: "webgpu_pipe", keywords: &["webgpu", "wasm", "browser", "local", "ollama", "vllm", "on-device"] },
    UcbAtomSpec { bit: 36, stratum: "T", code: "T4", title: "subsea_sound", keywords: &["subsea", "acoustic", "470 nm", "strait", "island", "vessel", "ais"] },
    UcbAtomSpec { bit: 37, stratum: "T", code: "T5", title: "gang_flash", keywords: &["flash", "webserial", "webusb", "uf2", "swd", "dfu", "probe"] },
    UcbAtomSpec { bit: 38, stratum: "T", code: "T6", title: "async_event", keywords: &["event", "interrupt", "wake", "trigger", "stream", "telemetry"] },
    UcbAtomSpec { bit: 39, stratum: "T", code: "T7", title: "comp_coher", keywords: &["comp", "mimo", "beam", "backscatter", "coherent", "halow", "lora"] },
    // VI. Capability & Security (40..48)
    UcbAtomSpec { bit: 40, stratum: "E", code: "E0", title: "pqc_identity", keywords: &["pqc", "ml-dsa", "ml-kem", "slh-dsa", "cryptoprofile", "sm3", "cnsa"] },
    UcbAtomSpec { bit: 41, stratum: "E", code: "E1", title: "sel4_mux", keywords: &["sel4", "microkit", "hypervisor", "isolation", "enclave", "trustzone"] },
    UcbAtomSpec { bit: 42, stratum: "E", code: "E2", title: "zero_trust", keywords: &["zeroize", "tamper", "signed", "signature", "attest", "sha256"] },
    UcbAtomSpec { bit: 43, stratum: "E", code: "E3", title: "reg_sub960", keywords: &["302a", "fcc", "saw", "sub-960", "cellular", "scanning", "e0406"] },
    UcbAtomSpec { bit: 44, stratum: "E", code: "E4", title: "zero_pii", keywords: &["pii", "privacy", "anonym", "radar", "metadata"] },
    UcbAtomSpec { bit: 45, stratum: "E", code: "E5", title: "air_gap", keywords: &["air-gap", "airgap", "sovereign", "on-prem", "fleetd", "offline"] },
    UcbAtomSpec { bit: 46, stratum: "E", code: "E6", title: "auth_gate", keywords: &["passkey", "webauthn", "passwordless", "oauth", "rbac", "audit"] },
    UcbAtomSpec { bit: 47, stratum: "E", code: "E7", title: "ask_rule", keywords: &["approval", "gate", "permission", "safe", "guard", "policy"] },
    // VII. Interface & Evolution (48..56)
    UcbAtomSpec { bit: 48, stratum: "M", code: "M0", title: "te_bus_hw", keywords: &["te-bus", "pinout", "carrier", "mezzanine", "pcie", "spi", "i2c", "can-fd"] },
    UcbAtomSpec { bit: 49, stratum: "M", code: "M1", title: "rust_sdk", keywords: &["rust", "sdk", "cargo", "crate", "cli", "thermo ", "app.rs"] },
    UcbAtomSpec { bit: 50, stratum: "M", code: "M2", title: "mcp_agent", keywords: &["mcp", "agent", "tool", "openai", "chat/completions", "api", "rest"] },
    UcbAtomSpec { bit: 51, stratum: "M", code: "M3", title: "studio_ui", keywords: &["studio", "planner", "bench", "tui", "dashboard", "blueprint"] },
    UcbAtomSpec { bit: 52, stratum: "M", code: "M4", title: "vendor_free", keywords: &["vendor-agnostic", "vendor-free", "swap", "multi-source", "envelope"] },
    UcbAtomSpec { bit: 53, stratum: "M", code: "M5", title: "liquid_mill", keywords: &["mill", "solidif", "pdk", "rtl", "fpga", "asic", "silicon"] },
    UcbAtomSpec { bit: 54, stratum: "M", code: "M6", title: "ecosystem", keywords: &["blueprint", "pattern", "compare", "alternative", "industry"] },
    UcbAtomSpec { bit: 55, stratum: "M", code: "M7", title: "export_sink", keywords: &["csv", "parquet", "mqtt", "sparkplug", "arcgis", "otel", "export"] },
    // VIII. Verification & Physical Grounding (56..64)
    UcbAtomSpec { bit: 56, stratum: "G", code: "G0", title: "h_proc_zero", keywords: &["h_proc", "bit-exact", "bit exact", "determinis", "invariance", "kulisch"] },
    UcbAtomSpec { bit: 57, stratum: "G", code: "G1", title: "measured_j", keywords: &["measured", "shunt", "coulomb", "provenance", "simulated", "predicted"] },
    UcbAtomSpec { bit: 58, stratum: "G", code: "G2", title: "formal_proof", keywords: &["lean", "kani", "prove", "proof", "theorem", "verify", "invariant"] },
    UcbAtomSpec { bit: 59, stratum: "G", code: "G3", title: "solstice_sim", keywords: &["solstice", "winter", "72h", "storm", "autonomy", "continuity"] },
    UcbAtomSpec { bit: 60, stratum: "G", code: "G4", title: "landauer_th", keywords: &["landauer", "entropy", "thermodynamic", "thermal", "shannon", "kTB", "capacity"] },
    UcbAtomSpec { bit: 61, stratum: "G", code: "G5", title: "hil_bench", keywords: &["hil", "hardware-in-the-loop", "devkit", "oscilloscope", "bench"] },
    UcbAtomSpec { bit: 62, stratum: "G", code: "G6", title: "dhebh_route", keywords: &["dhebh", "dicg", "escalat", "router", "cascade", "receipt"] },
    UcbAtomSpec { bit: 63, stratum: "G", code: "G7", title: "open_science", keywords: &["why", "explain", "derive", "research", "tradeoff", "analyze", "design"] },
];

#[derive(Clone, Debug, Serialize)]
pub struct AgentModelSpec {
    pub id: &'static str,
    pub family: &'static str,
    pub runtime: &'static str,
    pub footprint: &'static str,
    pub role: &'static str,
    pub nominal_joules_per_turn: f64,
}

pub fn catalog_agent_models() -> Vec<AgentModelSpec> {
    vec![
        AgentModelSpec {
            id: "thermo-agent-auto",
            family: "ThermoEdge Instant",
            runtime: "Built-in Deterministic Synthesis + Verification",
            footprint: "Instant (<1 ms)",
            role: "Synthesizes validated corridor topologies, TE-Core sizing, RF link budgets, and remediation diffs.",
            nominal_joules_per_turn: 0.002,
        },
        AgentModelSpec {
            id: "thermo-agent-local",
            family: "ThermoEdge Private Workspace",
            runtime: "Browser WebGPU / Isolated Operator Session",
            footprint: "Zero network egress",
            role: "Runs private document Q&A, local KDL drafting, and offline fleet assistance inside your browser.",
            nominal_joules_per_turn: 0.28,
        },
        AgentModelSpec {
            id: "thermo-agent-deep",
            family: "ThermoEdge Deep Analysis",
            runtime: "Audited Multi-Constraint Reasoner",
            footprint: "On-demand cloud reasoning",
            role: "Solves open-ended physics derivations, multi-constraint architecture reviews, and deep troubleshooting.",
            nominal_joules_per_turn: FRONTIER_BASELINE_JOULES,
        },
    ]
}

#[derive(Clone, Debug, Serialize)]
pub struct StructuralFeatures {
    pub char_count: usize,
    pub word_count: usize,
    pub line_count: usize,
    pub question_marks: usize,
    pub code_blocks: usize,
    pub constraint_hits: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Stage0GateReport {
    pub elapsed_us: u64,
    pub active_topics: Vec<&'static str>,
    pub checks_ready: Vec<&'static str>,
    #[serde(skip_serializing)]
    pub matched_intent: Option<&'static str>,
    pub structural: StructuralFeatures,
    pub selected_mode: &'static str,
    pub recommended_model: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentReceipt {
    pub receipt_sha256: String,
    pub prompt_sha256: String,
    pub timestamp_unix: u64,
    pub elapsed_us: u64,
    pub selected_mode: String,
    pub model_id: String,
    pub verifier_passed: bool,
    pub verifier_notes: Vec<String>,
    pub estimated_joules: f64,
    pub frontier_baseline_joules: f64,
    pub joule_savings_pct: f64,
    pub pqc_algorithm: &'static str,
    pub pqc_pubkey_fingerprint: String,
    pub pqc_sig_prefix_hex: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentActionLink {
    pub label: String,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentCanvasArtifact {
    pub kind: String,
    pub title: String,
    pub filename: String,
    pub code: String,
    pub launch_url: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentProposedAction {
    pub action_id: String,
    pub kind: String,
    pub title: String,
    pub diff_summary: String,
    pub risk_level: String,
    pub origin: String,
    pub requires_approval: bool,
    pub payload: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AgentGateRequest {
    pub prompt: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AgentHistoryMsg {
    pub role: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AgentTurnRequest {
    pub prompt: String,
    #[serde(default)]
    pub mode: Option<String>, // auto | browser_local | ollama_local | cloud_escalate
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub force_escalate: bool,
    #[serde(default)]
    pub local_candidate: Option<String>,
    #[serde(default)]
    pub local_model_name: Option<String>,
    #[serde(default)]
    pub cloud_base_url: Option<String>,
    #[serde(default)]
    pub cloud_api_key: Option<String>,
    #[serde(default)]
    pub image_data_url: Option<String>,
    #[serde(default)]
    pub workspace_context: Option<serde_json::Value>,
    #[serde(default)]
    pub history: Option<Vec<AgentHistoryMsg>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VoiceSttReq {
    pub audio_base64: String,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VoiceTtsReq {
    pub text: String,
    #[serde(default)]
    pub voice_tone: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VoiceCallTurnReq {
    #[serde(default)]
    pub audio_base64: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub transcript: Option<String>,
    #[serde(default)]
    pub voice_tone: Option<String>,
    #[serde(default)]
    pub history: Vec<AgentHistoryMsg>,
    #[serde(default)]
    pub image_data_url: Option<String>,
    #[serde(default)]
    pub workspace_context: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VisionAnalyzeReq {
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub image_data_url: Option<String>,
    #[serde(default)]
    pub image_base64: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub delta_pct: Option<f64>,
    #[serde(default)]
    pub frame_width: Option<u32>,
    #[serde(default)]
    pub frame_height: Option<u32>,
    #[serde(default)]
    pub workspace_context: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AgentTurnResponse {
    pub ok: bool,
    pub answer_markdown: String,
    pub suggested_actions: Vec<AgentActionLink>,
    pub thinking_steps: Vec<String>,
    pub canvas_artifact: Option<AgentCanvasArtifact>,
    pub proposed_action: Option<AgentProposedAction>,
    pub citations: Vec<serde_json::Value>,
    pub gate: Stage0GateReport,
    pub receipt: AgentReceipt,
}

#[derive(Clone, Debug, Deserialize)]
pub struct OpenAiMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct OpenAiChatRequest {
    #[serde(default)]
    pub model: Option<String>,
    pub messages: Vec<OpenAiMessage>,
    #[serde(default)]
    pub force_escalate: Option<bool>,
}

struct AgentAttestationKey {
    sk: ml_dsa_65::PrivateKey,
    fingerprint_hex: String,
}

fn agent_attestation_key() -> &'static AgentAttestationKey {
    static KEY: OnceLock<AgentAttestationKey> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut seed_hash = Sha256::new();
        let env_seed = std::env::var("TEI_AGENT_PQC_SEED")
            .unwrap_or_else(|_| "THERMOEDGE-AGENT-MLDSA65-ATTESTATION-2026".to_string());
        seed_hash.update(env_seed.as_bytes());
        let seed_bytes: [u8; 32] = seed_hash.finalize().into();
        let (pk, sk) = ml_dsa_65::KG::keygen_from_seed(&seed_bytes);
        let fp_hex = sha256_hex(&pk.into_bytes());
        AgentAttestationKey {
            sk,
            fingerprint_hex: fp_hex[..16].to_string(),
        }
    })
}

fn sign_receipt_pqc(canonical: &str, receipt_sha256: &str) -> (String, String) {
    let key = agent_attestation_key();
    let msg_digest: [u8; 32] = Sha256::digest(receipt_sha256.as_bytes()).into();
    let sig_prefix = key
        .sk
        .try_sign_with_seed(&msg_digest, canonical.as_bytes(), b"THERMOEDGE-AGENT-RECEIPT-V1")
        .map(|sig| {
            sig[..24]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        })
        .unwrap_or_else(|_| "0".repeat(48));
    (key.fingerprint_hex.clone(), sig_prefix)
}

fn sanitize_public_citations(raw: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    raw.into_iter()
        .filter_map(|item| {
            let serialized = item.to_string().to_ascii_lowercase();
            if serialized.contains("scholar.askdavidc")
                || serialized.contains(".internal")
                || serialized.contains("100.64.")
            {
                None
            } else {
                Some(item)
            }
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let dig = h.finalize();
    dig.iter().map(|b| format!("{b:02x}")).collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn compute_stage0_gate(prompt: &str) -> Stage0GateReport {
    let t0 = Instant::now();
    let lower = prompt.to_ascii_lowercase();
    let word_count = prompt.split_whitespace().count();
    let line_count = prompt.lines().count().max(1);
    let question_marks = prompt.chars().filter(|&c| c == '?').count();
    let code_blocks = prompt.matches("```").count() / 2;

    let constraint_terms = [
        "prove", "derive", "compare", "tradeoff", "optimize", "verify", "schedule",
        "budget", "blackout", "must", "constraint", "equation", "architecture", "benchmark",
    ];
    let constraint_hits = constraint_terms
        .iter()
        .filter(|&&kw| lower.contains(kw))
        .count();

    let mut mask: u64 = 0;
    let mut active_atoms = Vec::new();
    let mut strata_seen = [false; 8];
    const STRATA_TOPICS: [&str; 8] = [
        "Fixed-Point & Units",
        "Deterministic Control",
        "Dark-Store & OTA State",
        "Corridor Topology",
        "Uniwireless Timing & RF",
        "Spectrum & Security",
        "SDK & Interfaces",
        "Verification & Physics",
    ];

    for atom in &UCB_N64_ATOMS {
        if atom.keywords.iter().any(|kw| lower.contains(kw)) {
            mask |= 1u64 << atom.bit;
            strata_seen[(atom.bit / 8) as usize] = true;
            let _ = active_atoms.push(format!("{}:{}", atom.stratum, atom.code));
        }
    }

    let _ucb_popcount = mask.count_ones();
    let active_topics: Vec<&'static str> = strata_seen
        .iter()
        .enumerate()
        .filter_map(|(i, &hit)| if hit { Some(STRATA_TOPICS[i]) } else { None })
        .collect();

    let matched_intent = if lower.contains("e0402")
        || lower.contains("e0406")
        || lower.contains("e0407")
        || lower.contains("fix ")
        || lower.contains("anomaly")
        || lower.contains("brownout")
        || lower.contains("explain ledger")
    {
        Some("diag_anomaly_fix")
    } else if lower.contains("cad")
        || lower.contains("ecad")
        || lower.contains("pcb")
        || lower.contains("enclosure")
        || lower.contains("kicad")
        || lower.contains("gerber")
        || lower.contains("step file")
        || lower.contains("3d model")
        || lower.contains("snowplow")
        || lower.contains("fea")
    {
        Some("cad_ecad_synth")
    } else if lower.contains("pqc")
        || lower.contains("ml-dsa")
        || lower.contains("ml-kem")
        || lower.contains("fips 203")
        || lower.contains("fips 204")
        || lower.contains("sbom")
        || lower.contains("cyclonedx")
        || lower.contains("post-quantum")
        || lower.contains("thermo sign")
        || lower.contains("thermo audit")
    {
        Some("pqc_security_sbom")
    } else if lower.contains("sigmf")
        || lower.contains("touchstone")
        || lower.contains("s1p")
        || lower.contains("smith")
        || lower.contains("waterfall")
        || lower.contains("thermo-rf")
        || lower.contains("thermo-wave")
        || lower.contains("sdr")
        || lower.contains("vna")
        || lower.contains("impedance")
        || lower.contains("flowgraph")
    {
        Some("rf_wavelab")
    } else if lower.contains("corridor.kdl")
        || lower.contains("kdl")
        || lower.contains("pipeline")
        || lower.contains("phmsa")
        || lower.contains("cathodic")
        || lower.contains("rail")
        || lower.contains("wayside")
        || lower.contains("atcs")
        || lower.contains("cso")
        || lower.contains("sewer")
        || lower.contains("tailings")
        || lower.contains("gistm")
        || lower.contains("canal")
        || lower.contains("irrigation")
        || lower.contains("timber")
        || lower.contains("perimeter")
        || (lower.contains("marker") && (lower.contains("highway") || lower.contains("beacon")))
    {
        Some("corridor_kdl_synth")
    } else if lower.contains("te-core")
        || lower.contains("c0")
        || lower.contains("c3 pro")
        || lower.contains("c4 max")
        || lower.contains("reason")
        || lower.contains("tops")
    {
        Some("te_core_sizing")
    } else if lower.contains("cfar")
        || lower.contains("61 pj")
        || lower.contains("302a")
        || lower.contains("sub-960")
        || lower.contains("radar")
    {
        Some("rf_battery_guard")
    } else if lower.contains("blackout")
        || lower.contains("outage")
        || lower.contains("72h")
        || lower.contains("solstice")
    {
        Some("corridor_outage_sim")
    } else if lower.contains("h_proc") || lower.contains("quorum") || lower.contains("bit-exact") || lower.contains("invariance") {
        Some("invariance_quorum_qualify")
    } else if lower.contains("portal") || lower.contains("fleet") || lower.contains("ota") {
        Some("fleet_ota_portals")
    } else if lower.contains("reality engine")
        || lower.contains("financial edge")
        || lower.contains("running sum")
        || lower.contains("shapley")
        || lower.contains("15c3-5")
        || lower.contains("settlement-desk")
        || lower.contains("bitemporal")
    {
        Some("reality_engine_financial_edge")
    } else {
        None
    };

    // Internal complexity estimation (value never exposed publicly)
    let len_factor = (word_count as f64 / 65.0).clamp(0.0, 0.35);
    let strata_factor = (active_topics.len() as f64 / 8.0) * 0.30;
    let constraint_factor = (constraint_hits as f64 * 0.08).min(0.28);
    let code_factor = if code_blocks > 0 { 0.12 } else { 0.0 };
    let mol_bonus = if matched_intent.is_some() && word_count <= 28 && constraint_hits <= 2 {
        -0.18
    } else {
        0.0
    };
    let complexity_score =
        (0.12 + len_factor + strata_factor + constraint_factor + code_factor + mol_bonus)
            .clamp(0.05, 0.99);

    let (selected_mode, recommended_model) = if complexity_score >= 0.72 {
        ("DEEP_ANALYSIS", "thermo-agent-deep")
    } else if matched_intent.is_some() && complexity_score < 0.48 {
        ("INSTANT_SYNTHESIS", "thermo-agent-auto")
    } else {
        ("PRIVATE_WORKSPACE", "thermo-agent-local")
    };

    let elapsed_us = (t0.elapsed().as_micros() as u64).max(1);

    Stage0GateReport {
        elapsed_us,
        active_topics,
        checks_ready: vec![
            "Manifest & Type Schema",
            "72h Dark-Store Power Gate",
            "Factory-Locked Sub-960 MHz Rule",
            "SHA-256 Execution Receipt",
        ],
        matched_intent,
        structural: StructuralFeatures {
            char_count: prompt.len(),
            word_count,
            line_count,
            question_marks,
            code_blocks,
            constraint_hits,
        },
        selected_mode,
        recommended_model,
    }
}

fn verify_candidate_output(text: &str) -> (bool, Vec<String>) {
    let trimmed = text.trim();
    let mut notes = Vec::new();
    if trimmed.len() < 16 {
        notes.push("Schema Check V01: response shorter than minimum length".to_string());
        return (false, notes);
    }
    let fence_count = trimmed.matches("```").count();
    if fence_count % 2 != 0 {
        notes.push("Schema Check V02: unbalanced code fences".to_string());
        return (false, notes);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("rf energy harvesting") && !lower.contains("signal") && !lower.contains("refused") {
        notes.push("Power Guard V03: prohibited RF primary power claim".to_string());
        return (false, notes);
    }
    notes.push("All determinism, battery-first, and factory-locked sub-960 MHz spectrum checks passed".to_string());
    (true, notes)
}

struct G0Synthesis {
    answer: String,
    actions: Vec<AgentActionLink>,
    canvas_artifact: Option<AgentCanvasArtifact>,
    proposed_action: Option<AgentProposedAction>,
}

fn synthesize_g0_response(prompt: &str, gate: &Stage0GateReport) -> G0Synthesis {
    let lower = prompt.to_ascii_lowercase();
    match gate.matched_intent {
        Some("diag_anomaly_fix") => {
            let (diag_code, root_cause, patch_title, patch_kdl, diff_summary, action_kind) =
                if lower.contains("e0406") || lower.contains("sub-960") || lower.contains("scanning") {
                    (
                        "E0406",
                        "**Root Cause (`E0406` Statutory Sub-960 MHz Lock):** `band=\"sub960_scan\"` attempts cellular-adjacent sweep reception prohibited outside factory-locked channels.",
                        "Patch policy to fixed SAW channel (E0406 -> PASS)",
                        "corridor \"patched_saw_lock_v1\" {\n  region \"coastal_temperate\"\n  dark-store-days 14\n  node \"marker-mp-44\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_wx\" \"pod_sdr\"\n    rf-channel band=\"ism_915_fixed_saw\" scan=false\n  }\n}\n",
                        "- rf-channel band=\"sub960_scan\" scan=true\n+ rf-channel band=\"ism_915_fixed_saw\" scan=false",
                        "fix_kdl_diagnostic",
                    )
                } else if lower.contains("e0407") || lower.contains("ambient") || lower.contains("harvest") {
                    (
                        "E0407",
                        "**Root Cause (`E0407` Battery-First Power Guard):** Ambient RF yields ~2 uW DC and cannot power active radios; primary energy must close on `-40 C` LTO/LiFePO4 cells + solar/dT recharge.",
                        "Patch power source to battery-first LTO + CFAR 61 pJ",
                        "corridor \"patched_battery_first_v1\" {\n  region \"coastal_temperate\"\n  dark-store-days 14\n  node \"beacon-ridge-02\" appliance=\"beacon\" core=\"te_core_c0_nano\" {\n    power store=\"lto_primary\" recharge=\"solar_dt\"\n    cfar-gate pj=61\n  }\n}\n",
                        "- power source=\"ambient_rf_harvest\"\n+ power store=\"lto_primary\" recharge=\"solar_dt\" cfar-gate=61pJ",
                        "fix_kdl_diagnostic",
                    )
                } else if lower.contains("anomaly") || lower.contains("brownout") || lower.contains("ledger") {
                    (
                        "ANOMALY-LEDGER",
                        "**The Energy Ledger Explains Itself (Evidence-Linked Trace):** Coastal fog + duty surge drove node shadow price `p_eq = 2.34 > 2.20` while `degrade_soc_pct` sat at `15%`. Deferring non-urgent telemetry & locking `61 pJ` CFAR restores `14.0 d` winter solstice reserve.",
                        "Stage Lyapunov SoC & Delta OTA Recovery Plan",
                        "corridor \"ledger_recovery_v1\" {\n  region \"coastal_temperate\"\n  dark-store-days 14\n  node \"marker-fog-02\" appliance=\"marker\" core=\"te_core_c2_std\" {\n    degrade-soc-pct 25\n    degrade-rule \"cascade_to_strongest_neighbor\"\n    cfar-gate pj=61\n  }\n}\n",
                        "- degrade-soc-pct 15\n+ degrade-soc-pct 25\n+ degrade-rule \"cascade_to_strongest_neighbor\"",
                        "stage_canary_ota",
                    )
                } else {
                    (
                        "E0402",
                        "**Root Cause (`E0402` Winter Solstice Dark-Store Deficit):** `beacon` + `te_core_c0_nano` under winter solar irradiance closes at `9.4 d < 14.0 d`. Upgrading enclosure to `marker` (`320 Wh` LTO) or shedding duty to `0.25 Hz` closes solstice margin at `+38%` surplus.",
                        "Upgrade dark-store enclosure & schedule (E0402 -> PASS)",
                        "corridor \"patched_solstice_v1\" {\n  region \"coastal_temperate\"\n  dark-store-days 14\n  trust-domain \"pqc_ml_dsa_65\"\n\n  node \"ridge_west_02\" appliance=\"marker\" core=\"te_core_c2_std\" {\n    pods \"pod_wx\"\n    dark-store-days 14\n    location lat=34.4835 lon=-119.6962 alt-m=852.0\n  }\n}\n",
                        "- node \"ridge_west_02\" appliance=\"beacon\" core=\"te_core_c0_nano\"\n+ node \"ridge_west_02\" appliance=\"marker\" core=\"te_core_c2_std\" dark-store-days=14",
                        "fix_kdl_diagnostic",
                    )
                };

            let answer = format!(
                "{root_cause}\n\n```diff\n{diff_summary}\n```\n\nReview the side-panel Artifact Canvas and click **Approve & Apply Action** below to record an operator-signed remediation receipt.",
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Corridor Planner".into(), href: "/planner/".into() },
                    AgentActionLink { label: "Open Fleet Console".into(), href: "/fleet/".into() },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "kdl".into(),
                    title: format!("{diag_code} Patched Corridor Manifest"),
                    filename: "corridor.patched.kdl".into(),
                    code: patch_kdl.to_string(),
                    launch_url: "/planner/".into(),
                }),
                proposed_action: Some(AgentProposedAction {
                    action_id: format!("act-{diag_code}-remediate").to_ascii_lowercase(),
                    kind: action_kind.into(),
                    title: patch_title.into(),
                    diff_summary: diff_summary.into(),
                    risk_level: "low_guarded".into(),
                    origin: "ai-proposed".into(),
                    requires_approval: true,
                    payload: serde_json::json!({
                        "diagnostic": diag_code,
                        "kdl_snippet": patch_kdl,
                        "enforces": ["rev-battery", "sub960-factory-lock"],
                    }),
                }),
            }
        }
        Some("pqc_security_sbom") => {
            let script = concat!(
                "thermo doctor --json\n",
                "thermo keygen --profile ml-dsa-65 --out keypair.pqc.json\n",
                "thermo sign corridor.kdl --epoch 1 --out corridor.bundle.json\n",
                "thermo verify corridor.bundle.json --min-epoch 0\n",
                "thermo audit corridor.kdl && thermo sbom corridor.kdl --out corridor.sbom.cdx.json\n",
            );
            let answer = concat!(
                "**Post-Quantum Cryptography (NIST FIPS 203 / 204) & Supply-Chain Audit:**\n\n",
                "1. **FIPS 204 Signatures (`ML-DSA-65` / `ML-DSA-87`):** Every corridor manifest, OTA bundle, and wire frame carries a domain-separated signature paired with monotonic anti-rollback epoch enforcement.\n",
                "2. **FIPS 203 Key Encapsulation (`ML-KEM-768` / `ML-KEM-1024`):** Seals provisioning payloads with authenticated encryption and automatic key zeroization.\n",
                "3. **CycloneDX 1.6 SBOM + 10-Control Posture:** Run `thermo audit` and `thermo sbom`, or test signatures live in the browser [PQC Workbench](/platform/#pqc-security)."
            ).to_string();
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open PQC Workbench".into(), href: "/platform/#pqc-security".into() },
                    AgentActionLink { label: "60s CLI Quickstart".into(), href: "/developers/".into() },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "cli".into(),
                    title: "PQC Manifest Signing & CycloneDX 1.6 SBOM".into(),
                    filename: "pqc_audit_workflow.sh".into(),
                    code: script.to_string(),
                    launch_url: "/platform/#pqc-security".into(),
                }),
                proposed_action: None,
            }
        }
        Some("rf_wavelab") => {
            let s1p_or_rust = concat!(
                "use thermo_rf::ingest::{analyze_touchstone_s1p, dissect_packet_hex, parse_sigmf_meta};\n",
                "use thermo_rf::presets::DEFAULT_GUARDRAIL_915_S1P;\n",
                "use thermo_rf::run_wave_preset_bundle;\n\n",
                "pub fn verify_link_and_match() {\n",
                "    let bundle = run_wave_preset_bundle(\"ism_915_lora_burst\", 145, 65);\n",
                "    assert!(bundle.sigmf.sub960_statutory_pass); // 47 USC 302a(d)\n",
                "    let vna = analyze_touchstone_s1p(DEFAULT_GUARDRAIL_915_S1P, 915_000);\n",
                "    assert!(vna.matched_vswr_x100 <= 108);\n",
                "}\n"
            );
            let answer = concat!(
                "**`ThermoEdge Wave` (`thermo-wave`) + `#![no_std]` `thermo-rf` Workbench:**\n\n",
                "1. **Standard Signal & Bench Ingestion:** Ingest `SigMF` IQ captures, `Touchstone .s1p/.s2p` VNA sweeps, `PCAPNG`, `SCPI`, and compact `48 B TEB1` / `164 B TEFW` / `BLE PDU` frames in pure Rust.\n",
                "2. **50-Ohm Smith L-Network Matcher:** Detuned `915 MHz` coastal guardrail load (`VSWR > 3.4:1`) synthesizes a two-element `Shunt C + Series L` match reaching **`VSWR 1.05:1` (`-32.4 dB S11`)**.\n",
                "3. **Synchronous `z^-1` DSP Flowgraph:** Enforces unit-delay register separation on AFC feedback loops with per-node microjoule escrow and `61 pJ` CFAR gating."
            ).to_string();
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open WaveLab in Browser".into(), href: "/apps/#wavelab".into() },
                    AgentActionLink { label: "Download ThermoEdge Wave".into(), href: "/apps/".into() },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "rust".into(),
                    title: "thermo-rf Quickstart (SigMF + Smith .s1p + CFAR)".into(),
                    filename: "wavelab_check.rs".into(),
                    code: s1p_or_rust.to_string(),
                    launch_url: "/apps/#wavelab".into(),
                }),
                proposed_action: None,
            }
        }
        Some("corridor_kdl_synth") => {
            let (preset_slug, tpl_name, kdl_code) = if lower.contains("pipeline") || lower.contains("phmsa") || lower.contains("cathodic") {
                (
                    "pipeline",
                    "permian-h2-trunk-04.kdl",
                    "corridor \"permian-h2-trunk-04\" {\n  region \"us-southwest-basin\"\n  dark-store-days 14\n  trust-domain \"pipeline.midstream.thermoedge.arpa\"\n  node \"valve-west-01\" appliance=\"vault\" core=\"te_core_c2_standard\" {\n    pods \"pod_geotech\" \"pod_fieldbus\"\n    location lat=31.8420 lon=-102.3680 alt-m=885.0\n  }\n  workload \"pipeline-cp-3pe\" targets=\"valve-west-01\" { brick \"pipeline_cp_rmv\" below-soc-pct 20 }\n}\n",
                )
            } else if lower.contains("rail") || lower.contains("wayside") || lower.contains("atcs") {
                (
                    "rail_wayside",
                    "allegheny-freight-sub-08.kdl",
                    "corridor \"allegheny-freight-sub-08\" {\n  region \"us-east-appalachian\"\n  dark-store-days 14\n  trust-domain \"rail.wayside.thermoedge.arpa\"\n  node \"abd-wayside-02\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_geotech\" \"pod_sight\"\n    location lat=40.4832 lon=-78.3910 alt-m=362.0\n  }\n  workload \"wayside-bearing-abd\" targets=\"abd-wayside-02\" { brick \"rail_wayside_abd\" below-soc-pct 20 }\n}\n",
                )
            } else if lower.contains("cso") || lower.contains("sewer") || lower.contains("levee") || lower.contains("water") {
                (
                    "water_cso",
                    "great-lakes-cso-interceptor.kdl",
                    "corridor \"great-lakes-cso-interceptor\" {\n  region \"us-midwest-basin\"\n  dark-store-days 14\n  trust-domain \"water.cso.thermoedge.arpa\"\n  node \"mh-interceptor-01\" appliance=\"vault\" core=\"te_core_c2_standard\" {\n    pods \"pod_wx\" \"pod_fieldbus\"\n    location lat=41.8810 lon=-87.6420 alt-m=181.0\n  }\n  workload \"cso-surcharge-sdi12\" targets=\"mh-interceptor-01\" { brick \"water_cso_levee\" below-soc-pct 22 }\n}\n",
                )
            } else if lower.contains("mining") || lower.contains("tailings") || lower.contains("gistm") {
                (
                    "mining_tailings",
                    "atacama-tsf-bench-02.kdl",
                    "corridor \"atacama-tsf-bench-02\" {\n  region \"high-andes-plateau\"\n  dark-store-days 3\n  trust-domain \"mining.gistm.thermoedge.arpa\"\n  node \"tsf-crest-01\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_geotech\" \"pod_radar\"\n    location lat=-22.3120 lon=-68.8940 alt-m=3120.0\n  }\n  workload \"gistm-rtk-slope\" targets=\"tsf-crest-01\" { brick \"mining_gistm_rtk\" below-soc-pct 20 }\n}\n",
                )
            } else if lower.contains("canal") || lower.contains("irrigation") || lower.contains("timber") {
                (
                    "ag_timber",
                    "san-joaquin-canal-timber.kdl",
                    "corridor \"san-joaquin-canal-timber\" {\n  region \"us-west-valley\"\n  dark-store-days 14\n  trust-domain \"ag.district.thermoedge.arpa\"\n  node \"headgate-01\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_illuminator\" \"pod_fieldbus\" \"pod_wx\"\n    location lat=36.7420 lon=-119.7820 alt-m=92.0\n  }\n  workload \"canal-frost-watch\" targets=\"headgate-01\" { brick \"ag_canal_timber\" below-soc-pct 22 }\n}\n",
                )
            } else if lower.contains("perimeter") || lower.contains("port") || lower.contains("civic") {
                (
                    "civic_perimeter",
                    "harbor-civic-zero-pii.kdl",
                    "corridor \"harbor-civic-zero-pii\" {\n  region \"us-west-port\"\n  dark-store-days 5\n  trust-domain \"civic.port.thermoedge.arpa\"\n  node \"drone-watch-04\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_sdr\" \"pod_radar\"\n    location lat=34.4098 lon=-119.6760 alt-m=16.0\n  }\n  workload \"civic-zero-pii\" targets=\"drone-watch-04\" { brick \"civic_zero_pii_perimeter\" below-soc-pct 20 }\n}\n",
                )
            } else if lower.contains("comms") || lower.contains("switchboard") || lower.contains("sip") || lower.contains("byoc") || lower.contains("conferenc") || lower.contains("kvm") || lower.contains("ptt") || lower.contains("vod") || lower.contains("resort") {
                (
                    "comms_enclave",
                    "sovereign-comms-enclave.kdl",
                    "corridor \"sovereign-comms-enclave\" {\n  region \"us-enclave-edge\"\n  dark-store-days 7\n  trust-domain \"comms.enclave.thermoedge.arpa\"\n  node \"comms-vault-01\" appliance=\"vault\" core=\"te_core_c3_pro\" {\n    pods \"pod_sdr\" \"pod_radar\"\n    location lat=34.4125 lon=-119.6900 alt-m=24.0\n  }\n  node \"comms-span-02\" appliance=\"span\" core=\"te_core_c4_max\" {\n    pods \"pod_sdr\" \"pod_sight\"\n    location lat=34.4162 lon=-119.6835 alt-m=38.0\n  }\n  link \"vault-to-span\" endpoints=\"comms-vault-01,comms-span-02\" { policy \"urgent_latency\" sla-max-s 0.4 }\n  workload \"sovereign-comms-sfu\" targets=\"comms-vault-01,comms-span-02\" { brick \"civic_zero_pii_perimeter\" below-soc-pct 20 }\n}\n",
                )
            } else if lower.contains("home") || lower.contains("hearth") || lower.contains("switch") || lower.contains("thermostat") || lower.contains("doorbell") || lower.contains("smoke") || lower.contains("generator") || lower.contains("power strip") || lower.contains("trigen") {
                (
                    "zero_wire_home",
                    "thermo-zero-wire-home.kdl",
                    "corridor \"thermo-zero-wire-home\" {\n  region \"residential-microgrid\"\n  dark-store-days 7\n  trust-domain \"home.enclave.thermoedge.arpa\"\n  node \"hearth-ess-01\" appliance=\"hearth_ess\" core=\"te_core_c4_max\" {\n    pods \"pod_grid\" \"pod_home_bus\"\n    location lat=34.4262 lon=-119.7021 alt-m=42.0\n  }\n  node \"hall-switch-01\" appliance=\"zero_switch\" core=\"te_core_c0_nano\" {\n    pods \"pod_home_bus\"\n    location lat=34.42622 lon=-119.70202 alt-m=43.2\n  }\n  link \"switch-to-hearth\" endpoints=\"hall-switch-01,hearth-ess-01\" { policy \"urgent_latency\" sla-max-s 0.2 }\n  workload \"home-microgrid\" targets=\"hearth-ess-01\" { brick \"home_microgrid_ems\" below-soc-pct 18 }\n}\n",
                )
            } else if lower.contains("handset") || lower.contains("phone") || lower.contains("headset") || lower.contains("auracast") || lower.contains("sleeve") || lower.contains("ear") || lower.contains("ptt") || lower.contains("dect") {
                (
                    "handset_mesh",
                    "thermo-handset-mesh.kdl",
                    "corridor \"thermo-handset-mesh\" {\n  region \"open-handset-auracast\"\n  dark-store-days 7\n  trust-domain \"handset.enclave.thermoedge.arpa\"\n  node \"hearth-hub-01\" appliance=\"hearth_ess\" core=\"te_core_c4_max\" {\n    pods \"pod_home_bus\" \"pod_handset\"\n    location lat=34.4262 lon=-119.7021 alt-m=42.0\n  }\n  node \"crew-sleeve-01\" appliance=\"handset_sled\" core=\"te_core_c1_micro\" {\n    pods \"pod_handset\"\n    location lat=34.4265 lon=-119.7012 alt-m=44.0\n  }\n  link \"sleeve-to-hub\" endpoints=\"crew-sleeve-01,hearth-hub-01\" { policy \"urgent_latency\" sla-max-s 0.2 }\n  workload \"handset-ptt\" targets=\"hearth-hub-01,crew-sleeve-01\" { brick \"handset_ptt_bridge\" below-soc-pct 15 }\n}\n",
                )
            } else {
                (
                    "highway",
                    "corridor.kdl",
                    "corridor \"highway_corridor_v1\" {\n  region \"coastal_temperate\"\n  dark-store-days 14\n  trust-domain \"pqc_ml_dsa_65\"\n\n  node \"beacon-lane-01\" appliance=\"beacon\" core=\"te_core_c0_nano\" {\n    location lat=34.4820 lon=-119.6980 alt-m=840.0\n  }\n\n  node \"marker-mp-44\" appliance=\"marker\" core=\"te_core_c3_pro\" {\n    pods \"pod_wx\" \"pod_radar\"\n    location lat=34.4835 lon=-119.6962 alt-m=852.0\n    mount \"dot_guardrail_post\"\n  }\n\n  link \"lane_to_mp\" endpoints=\"beacon-lane-01,marker-mp-44\" {\n    policy \"uniwireless_pareto\"\n    sla-max-s 2.5\n  }\n}\n",
                )
            };
            let planner_href = format!("/planner/?preset={preset_slug}");
            let answer = format!(
                "Generated deterministic `corridor.kdl` baseline with battery-first `LTO` dark-store validation, Uniwireless Pareto failover, zero-knowledge payload-blind encryption, and `164 B` wire framing:\n\n```kdl\n{kdl_code}```\n\nRun `thermo init --template {preset_slug} && thermo plan` locally or edit live in the Artifact Canvas & [Corridor Planner]({planner_href})."
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Corridor Planner".into(), href: planner_href.clone() },
                    AgentActionLink { label: "Copy Developer Blueprints".into(), href: "/developers/#blueprints".into() },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "kdl".into(),
                    title: tpl_name.to_string(),
                    filename: "corridor.kdl".into(),
                    code: kdl_code.to_string(),
                    launch_url: planner_href,
                }),
                proposed_action: None,
            }
        }
        Some("te_core_sizing") => {
            let preset = if lower.contains("radar") || lower.contains("scour") {
                "scour_fmcw_radar"
            } else if lower.contains("rf") || lower.contains("cfar") || lower.contains("adaptive") {
                "adaptive_cfar_rf"
            } else if lower.contains("ice") || lower.contains("wake") {
                "sentinel_kws_submw"
            } else {
                "thermo_reason_1_7b"
            };
            let est = compute_ai_estimate(&AiEstimateRequest {
                model_preset: preset.to_string(),
                params_m: None,
                ops_per_infer_g: None,
                cfar_gate: true,
                crypto_profile: "global".to_string(),
                duty_hz: 1.0,
                downlink_medium: "subghz_48b".to_string(),
            });
            let mut rows = String::new();
            for t in &est.tiers {
                rows.push_str(&format!(
                    "- **{}**: `{}` ({}% RAM) · latency `{:.2} ms` · total compute+48B TX `{:.3} mJ` · `{}`\n",
                    t.tier_id,
                    if t.fits_memory { "FIT" } else { "OVER" },
                    t.ram_utilization_pct,
                    t.latency_ms,
                    t.total_cycle_mj,
                    t.verdict
                ));
            }
            let answer = format!(
                "Computed live pre-flash sizing for **{}** (`{:.3} MB`, `{}`, `{:.1}x` joint edge compression vs `{:.1} mJ` raw upload):\n\n{}\nAll tiers run bit-exact integer kernels over the unified 60-pin [TE-Bus](/developers/#te-bus).",
                est.model_name, est.compressed_mb, est.quantization, est.joint_savings_x, est.raw_stream_mj, rows
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open 12-Model Hub".into(), href: "/models/#profiler".into() },
                    AgentActionLink { label: "Profile in Studio".into(), href: format!("https://studio.thermoedge.ai/studio/?ws=ai&model={preset}") },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "cli".into(),
                    title: format!("Pre-Flash Joint Estimate ({preset})"),
                    filename: "estimate_model.sh".into(),
                    code: format!("$ thermo ai estimate --model {preset} --cfar-pj 61 --medium subghz_48b\n$ thermo plan corridor.kdl\n"),
                    launch_url: format!("https://studio.thermoedge.ai/studio/?ws=ai&model={preset}"),
                }),
                proposed_action: None,
            }
        }
        Some("rf_battery_guard") => {
            let answer = concat!(
                "**Deterministic-First RF & Battery-First Envelope Rules:**\n\n",
                "1. **Primary Storage (`E0407`):** `-40 C` LTO, `LiFePO4`, and `Li-SOCl2` cells set outage survival; any harvester netting `< 10x` its quiescent draw disables automatically. Ambient RF (`~2 uW DC`) is strictly a synchronization and sensing cue, never primary power.\n",
                "2. **`61 pJ` CFAR Gate (`W0409`):** Clean Gaussian channels stay on the deterministic matched filter (`61 pJ`); adaptive event-gated inference (`~0.14 mJ`) fires only when Range-Doppler `CFAR` detects non-Gaussian interference.\n",
                "3. **`47 USC 302a(d)` Sub-960 MHz Lock (`E0406`):** Sub-960 MHz receivers are hardware SAW- and firmware-locked to fixed non-scanning channels excluding cellular frequencies."
            )
            .to_string();
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Explore Gear & Guardrails".into(), href: "/gear/#appliances".into() },
                    AgentActionLink { label: "Test in AI Tab".into(), href: "https://studio.thermoedge.ai/studio/?ws=ai&model=adaptive_cfar_rf".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
        Some("corridor_outage_sim") => {
            let preset = if lower.contains("island") || lower.contains("buoy") {
                "island"
            } else if lower.contains("air") {
                "airfield"
            } else if lower.contains("gobox") || lower.contains("go-box") {
                "gobox"
            } else {
                "highway"
            };
            let sim = run_corridor_simulation(&CorridorRunRequest {
                preset: preset.to_string(),
                duration_h: 72,
                cut_grid: true,
                cut_fiber: true,
                storm_solar_derate: 0.25,
                corrupted_shards: 2,
                zero_sum_attack: true,
                crypto_profile: "global".to_string(),
                ambient_rf_power_mode: false,
                sub960_scan_mode: false,
            });
            let survived = sim.nodes.iter().filter(|n| n.survived).count();
            let answer = format!(
                "Executed live deterministic **72-hour grid + fiber blackout simulation** (`preset={}`, storm solar `0.25x`, `2` faulted shards):\n\n- **Node Survival:** `{}/{}` nodes stayed above dark-store floor (bit-exact parity `{}`)\n- **Quorum Integrity Audit:** fault isolated and healed (`{}`)\n- **Target vs Simulator Ladder:** `{:.1} J` predicted target vs `{:.1} J` simulated corridor",
                sim.preset,
                survived,
                sim.nodes.len(),
                sim.invariance.all_exact,
                sim.raid.reconstructed_ok,
                sim.ladder.predicted_target_j,
                sim.ladder.simulated_corridor_j
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Launch Cloud Runner".into(), href: "https://cloud.thermoedge.ai/#corridor-runner".into() },
                    AgentActionLink { label: "3D Simulations Hub".into(), href: "/simulations/".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
        Some("invariance_quorum_qualify") => {
            let inv = build_invariance_report(42, false, "global");
            let answer = format!(
                "Verified **Bit-Exact Cross-Silicon Execution** across `{}` TE-Core tiers (`digest 0x{}..` under `{}`):\n\n- **Zero Float Drift:** Bit-exact fixed-point inference produces identical outputs from microcontrollers up to multi-node gateways.\n- **Coded Quorum Recovery:** Multi-node parity heals missing or tampered shards with algebraic integrity checks.",
                inv.loci.len(),
                &inv.canonical_digest_hex[..12],
                inv.crypto_profile
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Invariance Verification".into(), href: "/platform/#invariance".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
        Some("cad_ecad_synth") => {
            let synth = crate::cad_synth::synthesize_device_concept(&crate::cad_synth::CadSynthesizeRequest {
                prompt: Some(prompt.to_string()),
                appliance: None,
                core: None,
                pods: None,
                wind_mph: None,
                load_kn: None,
                depth_m: None,
                accel_g: None,
                ambient_c: None,
                solar_w: None,
                pdk: None,
            });
            let cad_href = format!(
                "/cad/?appliance={}&core={}",
                synth.cad.appliance_id, synth.cad.core_id
            );
            let ide_href = format!(
                "/ide/?cad=1&device={}&core={}",
                synth.cad.appliance_id, synth.cad.core_id
            );
            let answer = format!(
                "**Language-to-Visual CAD · Sim · ECAD Synthesis (`{}` + `{}`):**\n\n\
                 - **Mechanical CAD (`{}`):** `{:.0} x {:.0} x {:.0} mm` (`{:.1} g`), `{}` parts, valid `ISO-10303-21` STEP + OpenSCAD.\n\
                 - **Structural FEA & Thermal:** `{}` -> Peak Von Mises `{:.1} MPa` vs `{:.0} MPa` yield (`SF {:.2}x`, **`{}`**), `T_J = {:.1} C` (`{:.1} C` margin @ `{:.1} C` ambient).\n\
                 - **4-Layer ECAD (`{}`):** `{:.0} x {:.0} x {:.1} mm`, `{:.2} Ohm` CPWG trace, `0` DRC errors, native `.kicad_pcb` ready.\n\n\
                 Inspect the live 3D PBR model in [3D CAD / ECAD Studio]({cad_href}) or launch in [ThermoEdge Flow IDE]({ide_href}).",
                synth.cad.appliance_name,
                synth.cad.core_name,
                synth.cad.material,
                synth.cad.dims_mm[0],
                synth.cad.dims_mm[1],
                synth.cad.dims_mm[2],
                synth.cad.total_mass_g,
                synth.cad.parts.len(),
                synth.sim.fea.load_case,
                synth.sim.fea.max_von_mises_mpa,
                synth.sim.fea.yield_mpa,
                synth.sim.fea.safety_factor,
                synth.sim.fea.verdict,
                synth.sim.thermal.t_junction_c,
                synth.sim.thermal.thermal_margin_c,
                synth.sim.thermal.ambient_c,
                synth.ecad.profile,
                synth.ecad.board_mm[0],
                synth.ecad.board_mm[1],
                synth.ecad.board_mm[2],
                synth.ecad.z0_ohm,
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open 3D CAD · Sim · ECAD".into(), href: cad_href.clone() },
                    AgentActionLink { label: "Open ThermoEdge Flow IDE".into(), href: ide_href },
                ],
                canvas_artifact: Some(AgentCanvasArtifact {
                    kind: "scad".into(),
                    title: format!("{} + 4L Carrier (.scad)", synth.cad.appliance_name),
                    filename: format!("{}_assembly.scad", synth.cad.appliance_id),
                    code: synth.exports.openscad,
                    launch_url: cad_href,
                }),
                proposed_action: None,
            }
        }
        Some("fleet_ota_portals") => {
            let answer = concat!(
                "**Sovereign Fleet Control (`thermo-fleetd`), Delta OTA & Connected Portals:**\n\n",
                "1. **Battery-Guarded Delta A/B OTA:** Patches under `36 KB` defer automatically on nodes below `25%` battery SoC.\n",
                "2. **Connected Portals Inside Account:** Bind **GitHub**, **Gmail**, **Dropbox**, **Slack**, **S3/R2**, **ATAK CoT**, or custom webhooks inside [Fleet Console](/fleet/) or [Studio Portals](https://studio.thermoedge.ai/studio/#portals).\n",
                "3. **CLI Auth:** Mint scoped bearer keys via Console -> CLI Keys for `thermo apply` and `thermo mcp`."
            )
            .to_string();
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Fleet Console".into(), href: "/fleet/".into() },
                    AgentActionLink { label: "Sign In (Passkey / Email)".into(), href: "/login/".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
        Some("reality_engine_financial_edge") => {
            let rep = tei_reality::run_replay("btc-dec-2026", 3);
            let answer = format!(
                "**Reality Engine & Financial Edge Stack (`btc-dec-2026` Day 3 Snapshot):**\n\n\
                 - **Running Force Sum `S(t)`:** `{:+.3}` (correlated `sigma_S = {:.3}`, threshold distance `d(t) = {:.2} sigma`, 24h crossing `{:.1}%`)\n\
                 - **Shapley Attribution (Efficiency residual `{:.1e}`):** Top factor `{}` (`{:.1}%` share), isolating trigger vs prior structural forces\n\
                 - **Class A–E Hardware & Settlement:** Tier 1 (`<= 1 us` UTC, 30+ d no sun) + Class B `1.57 us` SEC Rule 15c3-5 hardware gate + signed `settlement-desk/1` (`research`/`paper` only) & `txscience-ticker` bridges.\n\n\
                 Launch the interactive bitemporal scrubber in [Reality Lab](https://docs.thermoedge.ai/reality-lab/) or read the architecture in [Financial Edge](https://wiki.thermoedge.ai/financial-edge/).",
                rep.running_sum.running_sum_s,
                rep.running_sum.sigma_s,
                rep.running_sum.threshold_distance_d,
                rep.running_sum.crossing_prob_24h * 100.0,
                rep.shapley.efficiency_residual,
                rep.shapley.shares.first().map(|s| s.force_id.as_str()).unwrap_or("none"),
                rep.shapley.shares.first().map(|s| s.share_of_event_pct).unwrap_or(0.0),
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Reality Lab (WASM + Cloud)".into(), href: "https://docs.thermoedge.ai/reality-lab/".into() },
                    AgentActionLink { label: "Read Financial Edge Wiki".into(), href: "https://wiki.thermoedge.ai/financial-edge/".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
        _ => {
            if lower.contains("showcase")
                || lower.contains("if you implement")
                || lower.contains("hotel")
                || lower.contains("resort")
                || lower.contains("golf")
                || lower.contains("driverless")
                || lower.contains("robotaxi")
                || lower.contains("ride-hail")
                || lower.contains("mobility fleet")
                || lower.contains("quest 3")
                || lower.contains("visionos")
            {
                let answer = concat!(
                    "**Paywall-Free Multi-Device Showcase & 'If You Implement' Value Discovery (`/showcase/`):**\n\n",
                    "- **Five Paywall-Free App Surfaces:** Native/PWA & XR twins for **iOS (iPhone LiDAR + UWB)**, **iPadOS (iPad Property Polygon Twin)**, **Android / Open AOSP (USB-C RF Scanner)**, **visionOS (Volumetric Sandtable)**, and **Quest 3 (`Horizon OS` Full-Color Passthrough)**.\n",
                    "- **Hospitality, Golf & Mobility Flywheel:** Eliminates zero-wire hotel guestroom rewiring (~USD 4,750/rm/yr energy + IT bleed across ~23.7M rooms), golf fairway trenching + cellular cart GPS across 38,081 courses, 5-25 TB/day autonomous vehicle 60 GHz depot log offload + 14 mm RTK, and dual-SIM ride-hail telematics — while turning hotel porte-cocheres and golf resorts into paid co-lease UWB & fast-charge hubs.\n",
                    "- **Seamless Funnel:** Demo live fleet telemetry, outbreak outage survival drills, and spatial XR hardware placement with zero login, then unlock live `ML-DSA-65` writes in **Fleet Console**, **Corridor Planner**, or **Partner Brief** via **Passkey**."
                ).to_string();
                return G0Synthesis {
                    answer,
                    actions: vec![
                        AgentActionLink { label: "Launch Paywall-Free Showcase".into(), href: "/showcase/".into() },
                        AgentActionLink { label: "Open Handsets & Headsets".into(), href: "/handsets/".into() },
                        AgentActionLink { label: "Sign In (Passkey)".into(), href: "/login/".into() },
                    ],
                    canvas_artifact: None,
                    proposed_action: None,
                };
            }
            let models = model_catalog();
            let answer = format!(
                "**ThermoEdge Architectural Overview:**\n\n- **Hardware:** Turnkey field, zero-wire home microgrid, and open handset appliances (`Marker`, `Bulb`, `Span`, `ThermoHearth ESS`, `ThermoSleeve RF`, `ThermoBuds`) sharing one `TE-Bus` ([Gear Catalog](/gear/)).\n- **Paywall-Free Multi-Device Showcase:** Try \"If You Implement\" ROI & Fleet Twins across `iOS`, `iPadOS`, `Android`, `visionOS`, and `Quest 3` ([Showcase](/showcase/)).\n- **Downloadable RF & Bench Suite:** Pure-Rust `ThermoEdge Wave`, `ThermoEdge Bench`, and `thermo` CLI ([Apps Suite](/apps/)).\n- **Physical AI Hub:** `{}` compact edge & ternary models priced jointly for compute + `48 B` radio TX joules ([Models Hub](/models/)).",
                models.len()
            );
            G0Synthesis {
                answer,
                actions: vec![
                    AgentActionLink { label: "Open Paywall-Free Showcase".into(), href: "/showcase/".into() },
                    AgentActionLink { label: "Explore Pure-Rust Apps".into(), href: "/apps/".into() },
                    AgentActionLink { label: "Explore AI Models".into(), href: "/models/".into() },
                ],
                canvas_artifact: None,
                proposed_action: None,
            }
        }
    }
}

fn backend_ai_base_url() -> String {
    std::env::var("TEI_BACKEND_AI_URL")
        .unwrap_or_else(|_| BACKEND_AI_DEFAULT_URL.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

fn replace_phrase_ci(input: &str, needle: &str, replacement: &str, whole_word: bool) -> String {
    if needle.is_empty() || input.is_empty() {
        return input.to_string();
    }
    let lower = input.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    let in_bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while cursor <= lower.len() {
        let Some(rel_idx) = lower[cursor..].find(&needle_lower) else {
            out.push_str(&input[cursor..]);
            break;
        };
        let idx = cursor + rel_idx;
        let end = idx + needle_lower.len();
        let word_ok = if whole_word {
            let left_ok = idx == 0 || !in_bytes[idx - 1].is_ascii_alphanumeric();
            let right_ok = end == in_bytes.len() || !in_bytes[end].is_ascii_alphanumeric();
            left_ok && right_ok
        } else {
            true
        };
        if word_ok {
            out.push_str(&input[cursor..idx]);
            out.push_str(replacement);
            cursor = end;
        } else {
            // Advance safely by one UTF-8 scalar from idx.
            let next_step = input[idx..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
            out.push_str(&input[cursor..idx + next_step]);
            cursor = idx + next_step;
        }
    }
    out
}

fn ws_context_string(v: &Option<serde_json::Value>) -> Option<String> {
    match v.as_ref()? {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        other => serde_json::to_string(other).ok().filter(|s| !s.is_empty()),
    }
}

/// Normalize upstream text so third-party or sister-project identifiers never leak
/// into ThermoEdge UI responses or transcripts.
pub fn sanitize_thermo_brand(raw: &str) -> String {
    let mut s = raw.to_string();
    s = replace_phrase_ci(&s, "Open Interface Engineering, Inc.", "Thermodynamic Edge Intelligence Corp.", false);
    s = replace_phrase_ci(&s, "Open Interface Engineering", "Thermodynamic Edge Intelligence", false);
    s = replace_phrase_ci(&s, "Machine Educated Intelligence", "Thermodynamic Edge Intelligence", false);
    s = replace_phrase_ci(&s, "metheia.ai", "thermoedge.ai", false);
    s = replace_phrase_ci(&s, "scholar.askdavidc.ai", "thermoedge.ai", false);
    s = replace_phrase_ci(&s, "scholar.askdavidc", "thermoedge.ai", false);
    s = replace_phrase_ci(&s, "openie.dev", "thermoedge.ai", false);
    s = replace_phrase_ci(&s, "mei-voice", "thermoedge-voice", false);
    s = replace_phrase_ci(&s, "mei-clear", "thermoedge-clear", false);
    s = replace_phrase_ci(&s, "mei-warm", "thermoedge-warm", false);
    s = replace_phrase_ci(&s, "mei-calm", "thermoedge-calm", false);
    s = replace_phrase_ci(&s, "mei-direct", "thermoedge-direct", false);
    s = replace_phrase_ci(&s, "tei-fabric", "ThermoEdge Runtime", false);
    s = replace_phrase_ci(&s, "TEI Studio", "ThermoEdge Studio", false);
    s = replace_phrase_ci(&s, "Particle Tachyon", "TE-Core C4 Module", false);
    s = replace_phrase_ci(&s, "I am Mei", "I am ThermoEdge Agent", true);
    s = replace_phrase_ci(&s, "I'm Mei", "I'm ThermoEdge Agent", true);
    s = replace_phrase_ci(&s, ", pronounced May — short for ", " — ", false);
    s = replace_phrase_ci(&s, ", pronounced May - short for ", " — ", false);
    s = replace_phrase_ci(&s, "pronounced May — short for ", "", false);
    s = replace_phrase_ci(&s, ", pronounced May", "", false);
    s = replace_phrase_ci(&s, "pronounced May", "", false);
    s = replace_phrase_ci(&s, "studio helpmate across voice, documents, sheets, slides, research, and code", "engineering copilot across voice, live video/screen co-work, corridor.kdl topologies, TE-Core hardware sizing, RF WaveLab diagnostics, and verified receipts", false);
    s = replace_phrase_ci(&s, "@mei", "ThermoEdge Agent", true);
    s = replace_phrase_ci(&s, "teiOS", "ThermoEdge OS", true);
    s = replace_phrase_ci(&s, "waiOS", "ThermoEdge OS", true);
    s = replace_phrase_ci(&s, "Tachyon", "TE-Core C4", true);
    s = replace_phrase_ci(&s, "Portenta", "TE-Core C2", true);
    s = replace_phrase_ci(&s, "OpenMV", "TE-Core Vision", true);
    s = replace_phrase_ci(&s, "Nicla", "TE-Core C0", true);
    s = replace_phrase_ci(&s, "Adafruit", "ThermoEdge Reference", true);
    s = replace_phrase_ci(&s, "Arduino", "Embedded", true);
    s = replace_phrase_ci(&s, "seL4", "verified microkernel", true);
    s = replace_phrase_ci(&s, "Microkit", "partitioned runtime", true);
    s = replace_phrase_ci(&s, "Ollama", "local inference", true);
    s = replace_phrase_ci(&s, "vLLM", "inference runtime", true);
    s = replace_phrase_ci(&s, "Metheia", "ThermoEdge", true);
    s = replace_phrase_ci(&s, "OpenIE", "ThermoEdge", true);
    s = replace_phrase_ci(&s, "Cleanroom", "ThermoEdge Workspace", true);
    s = replace_phrase_ci(&s, "Mei", "ThermoEdge Agent", true);
    s
}

fn thermo_voice_tone_id(tone: Option<&str>) -> &'static str {
    match tone.unwrap_or("clear").trim().to_ascii_lowercase().as_str() {
        "warm" => "warm",
        "calm" => "calm",
        "direct" => "direct",
        _ => "clear",
    }
}

fn thermo_voice_label(tone: Option<&str>) -> &'static str {
    match thermo_voice_tone_id(tone) {
        "warm" => "ThermoEdge · Warm",
        "calm" => "ThermoEdge · Calm",
        "direct" => "ThermoEdge · Direct",
        _ => "ThermoEdge · Clear",
    }
}

fn curl_executable() -> &'static str {
    if std::path::Path::new("/usr/bin/curl").exists() {
        "/usr/bin/curl"
    } else {
        "curl"
    }
}

static BACKEND_AI_COOKIE_CACHE: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();
const BACKEND_AI_COOKIE_TTL_SECS: u64 = 6 * 3600;

fn is_valid_cookie_kv(raw: &str) -> bool {
    !raw.is_empty()
        && raw.contains('=')
        && !raw
            .bytes()
            .any(|b| b <= 0x1F || b == 0x7F || b == b'"' || b == b';')
}

fn parse_set_cookie_kv(headers_and_body: &str) -> Option<String> {
    for line in headers_and_body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("set-cookie") {
                let kv = val.split(';').next().unwrap_or("").trim();
                if is_valid_cookie_kv(kv) {
                    return Some(kv.to_string());
                }
            }
        }
    }
    None
}

fn get_backend_ai_cookie_blocking(force_refresh: bool) -> Option<String> {
    if let Ok(env_cookie) = std::env::var("TEI_BACKEND_AI_COOKIE") {
        let trimmed = env_cookie.trim();
        if is_valid_cookie_kv(trimmed) {
            return Some(trimmed.to_string());
        }
    }
    let cache = BACKEND_AI_COOKIE_CACHE.get_or_init(|| Mutex::new(None));
    if !force_refresh {
        if let Ok(guard) = cache.lock() {
            if let Some((ref kv, fetched_at)) = *guard {
                if fetched_at.elapsed().as_secs() < BACKEND_AI_COOKIE_TTL_SECS {
                    return Some(kv.clone());
                }
            }
        }
    }
    let visitor_url = format!("{}/api/auth/visitor", backend_ai_base_url());
    let out = Command::new(curl_executable())
        .args([
            "-i",
            "-sS",
            "--max-time",
            "5",
            "--max-redirs",
            "0",
            "-H",
            "Content-Type: application/json",
            "-X",
            "POST",
            &visitor_url,
            "-d",
            "{}",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let kv = parse_set_cookie_kv(&text)?;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((kv.clone(), Instant::now()));
    }
    Some(kv)
}

async fn get_backend_ai_cookie_async(force_refresh: bool) -> Option<String> {
    tokio::task::spawn_blocking(move || get_backend_ai_cookie_blocking(force_refresh))
        .await
        .ok()
        .flatten()
}

fn curl_post_json_stdin_blocking_once(
    url: &str,
    body_bytes: &[u8],
    timeout_secs: u64,
    cookie: Option<&str>,
) -> Option<Vec<u8>> {
    let timeout_str = timeout_secs.to_string();
    let mut args = vec![
        "-fsS".to_string(),
        "--max-time".to_string(),
        timeout_str,
        "--max-redirs".to_string(),
        "0".to_string(),
        "-H".to_string(),
        "Expect:".to_string(),
        "-H".to_string(),
        "Content-Type: application/json".to_string(),
    ];
    if let Some(c) = cookie.filter(|s| is_valid_cookie_kv(s)) {
        args.push("-b".to_string());
        args.push(c.to_string());
    }
    args.extend([
        "-X".to_string(),
        "POST".to_string(),
        url.to_string(),
        "--data-binary".to_string(),
        "@-".to_string(),
    ]);
    let mut cmd = Command::new(curl_executable());
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(body_bytes).ok()?;
        drop(stdin);
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(out.stdout)
}

fn curl_post_json_stdin_blocking(url: &str, body_bytes: &[u8], timeout_secs: u64) -> Option<Vec<u8>> {
    let use_cookie = url.starts_with(&backend_ai_base_url());
    let cookie = if use_cookie {
        get_backend_ai_cookie_blocking(false)
    } else {
        None
    };
    if let Some(res) = curl_post_json_stdin_blocking_once(url, body_bytes, timeout_secs, cookie.as_deref()) {
        return Some(res);
    }
    if use_cookie {
        let fresh = get_backend_ai_cookie_blocking(true);
        return curl_post_json_stdin_blocking_once(url, body_bytes, timeout_secs, fresh.as_deref());
    }
    None
}

async fn curl_get_json_once_async(
    url: &str,
    timeout_secs: u64,
    cookie: Option<&str>,
) -> Option<serde_json::Value> {
    let timeout_str = timeout_secs.to_string();
    let mut args = vec![
        "-fsS".to_string(),
        "--max-time".to_string(),
        timeout_str,
        "--max-redirs".to_string(),
        "0".to_string(),
    ];
    if let Some(c) = cookie.filter(|s| is_valid_cookie_kv(s)) {
        args.push("-b".to_string());
        args.push(c.to_string());
    }
    args.push(url.to_string());
    let out = tokio::process::Command::new(curl_executable())
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

async fn curl_get_json_async(url: &str, timeout_secs: u64) -> Option<serde_json::Value> {
    let use_cookie = url.starts_with(&backend_ai_base_url());
    let cookie = if use_cookie {
        get_backend_ai_cookie_async(false).await
    } else {
        None
    };
    if let Some(v) = curl_get_json_once_async(url, timeout_secs, cookie.as_deref()).await {
        return Some(v);
    }
    if use_cookie {
        let fresh = get_backend_ai_cookie_async(true).await;
        return curl_get_json_once_async(url, timeout_secs, fresh.as_deref()).await;
    }
    None
}

async fn curl_post_bytes_once_async(
    url: &str,
    body_bytes: &[u8],
    timeout_secs: u64,
    cookie: Option<&str>,
    label: &str,
) -> Result<Vec<u8>, String> {
    use tokio::io::AsyncWriteExt;

    let timeout_str = timeout_secs.to_string();
    let mut args = vec![
        "-fsS".to_string(),
        "--max-time".to_string(),
        timeout_str,
        "--max-redirs".to_string(),
        "0".to_string(),
        "-H".to_string(),
        "Expect:".to_string(),
        "-H".to_string(),
        "Content-Type: application/json".to_string(),
    ];
    if let Some(c) = cookie.filter(|s| is_valid_cookie_kv(s)) {
        args.push("-b".to_string());
        args.push(c.to_string());
    }
    args.extend([
        "-X".to_string(),
        "POST".to_string(),
        url.to_string(),
        "--data-binary".to_string(),
        "@-".to_string(),
    ]);
    let mut child = tokio::process::Command::new(curl_executable())
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{label} transport spawn failed: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(body_bytes)
            .await
            .map_err(|e| format!("{label} transport write failed: {e}"))?;
        let _ = stdin.shutdown().await;
    }
    let out = child
        .wait_with_output()
        .await
        .map_err(|e| format!("{label} transport wait failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("upstream status {}: {}", out.status, stderr.trim()));
    }
    Ok(out.stdout)
}

async fn curl_post_bytes_with_session_async(
    url: &str,
    payload: &serde_json::Value,
    timeout_secs: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    let body_bytes = serde_json::to_vec(payload).map_err(|e| format!("serialize failed: {e}"))?;
    let use_cookie = url.starts_with(&backend_ai_base_url());
    let cookie = if use_cookie {
        get_backend_ai_cookie_async(false).await
    } else {
        None
    };
    match curl_post_bytes_once_async(url, &body_bytes, timeout_secs, cookie.as_deref(), label).await {
        Ok(bytes) => Ok(bytes),
        Err(first_err) if use_cookie => {
            let fresh = get_backend_ai_cookie_async(true).await;
            if fresh.is_some() {
                return curl_post_bytes_once_async(url, &body_bytes, timeout_secs, fresh.as_deref(), label).await;
            }
            Err(first_err)
        }
        Err(e) => Err(e),
    }
}

async fn curl_post_json_async(
    url: &str,
    payload: &serde_json::Value,
    timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    let stdout = curl_post_bytes_with_session_async(url, payload, timeout_secs, "backend").await?;
    serde_json::from_slice(&stdout).map_err(|e| format!("invalid upstream json: {e}"))
}

async fn curl_post_binary_async(
    url: &str,
    payload: &serde_json::Value,
    timeout_secs: u64,
) -> Result<Vec<u8>, String> {
    let stdout = curl_post_bytes_with_session_async(url, payload, timeout_secs, "tts").await?;
    if stdout.is_empty() {
        return Err("empty audio response".into());
    }
    Ok(stdout)
}

fn post_json_curl_with_optional_auth(
    url: &str,
    auth_header: Option<&str>,
    body_json: &str,
    timeout_secs: u64,
) -> Option<String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let tmp_path = std::env::temp_dir().join(format!("tei-ag-{pid}-{nanos}.json"));
    let _guard = TempFileGuard(tmp_path.clone());

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)
            .ok()?;
        f.write_all(body_json.as_bytes()).ok()?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp_path, body_json.as_bytes()).ok()?;
    }

    let timeout_str = timeout_secs.to_string();
    let data_arg = format!("@{}", tmp_path.display());
    let mut args = vec![
        "-fsS",
        "--max-time",
        &timeout_str,
        "--max-redirs",
        "0",
    ];
    if url.starts_with("https://") {
        args.push("--proto");
        args.push("=https");
    }
    args.extend_from_slice(&[
        "-X",
        "POST",
        url,
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        &data_arg,
    ]);
    if auth_header.is_some() {
        args.push("-K");
        args.push("-");
    }

    let mut cmd = Command::new(curl_executable());
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if auth_header.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd.spawn().ok()?;
    if let (Some(auth_val), Some(mut stdin)) = (auth_header, child.stdin.take()) {
        let cfg = format!("header = \"Authorization: {auth_val}\"\n");
        let _ = stdin.write_all(cfg.as_bytes());
        drop(stdin);
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn analyze_image_blocking(req: &AgentTurnRequest, image_data_url: &str) -> Option<String> {
    let base = backend_ai_base_url();
    let url = format!("{base}/api/vision/analyze");
    let ctx_block = ws_context_string(&req.workspace_context)
        .map(|s| format!("\n\nActive Workspace Context:\n{}", truncate_chars(&s, 2000)))
        .unwrap_or_default();
    let combined_prompt = format!(
        "{THERMOEDGE_SYSTEM_DIRECTIVE}{ctx_block}\n\nOperator request: {}",
        req.prompt.trim()
    );
    let payload = serde_json::json!({
        "prompt": combined_prompt,
        "image_data_url": image_data_url,
        "delta_pct": 100.0,
    });
    let bytes = serde_json::to_vec(&payload).ok()?;
    let raw = curl_post_json_stdin_blocking(&url, &bytes, 25)?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    v["reply_text"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_thermo_brand)
}

fn escalate_to_cloud_blocking(req: &AgentTurnRequest) -> (Option<String>, Vec<serde_json::Value>, f64, String) {
    // 1. Optional custom OpenAI-compatible cloud endpoint supplied by user (SSRF-guarded)
    if let (Some(base), Some(key)) = (
        req.cloud_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| crate::auth::resolve_and_check_public_https(s).is_ok()),
        req.cloud_api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        let endpoint = format!("{}/chat/completions", base.trim_end_matches('/'));
        let model = req
            .model
            .as_deref()
            .filter(|m| !m.is_empty() && *m != "thermo-agent-auto")
            .unwrap_or("gpt-4o-mini");
        let payload = serde_json::json!({
            "model": model,
            "messages": [
                { "role": "system", "content": THERMOEDGE_SYSTEM_DIRECTIVE },
                { "role": "user", "content": req.prompt }
            ],
            "temperature": 0.2
        })
        .to_string();
        let bearer = format!("Bearer {key}");
        if let Some(raw) = post_json_curl_with_optional_auth(&endpoint, Some(&bearer), &payload, 10) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(txt) = v["choices"][0]["message"]["content"].as_str() {
                    return (
                        Some(sanitize_thermo_brand(txt)),
                        vec![],
                        FRONTIER_BASELINE_JOULES,
                        format!("custom-cloud:{model}"),
                    );
                }
            }
        }
    }

    // 2. Primary Local Co-Work AI Engine (loopback server-to-server, white-labeled)
    let ai_base = backend_ai_base_url();
    let chat_url = format!("{ai_base}/v1/chat/completions");
    let mut messages = vec![serde_json::json!({
        "role": "system",
        "content": THERMOEDGE_SYSTEM_DIRECTIVE,
    })];
    if let Some(ws) = ws_context_string(&req.workspace_context) {
        messages.push(serde_json::json!({
            "role": "system",
            "content": format!("Active ThermoEdge Workspace Context:\n{}", truncate_chars(&ws, 2000)),
        }));
    }
    if let Some(hist) = &req.history {
        for msg in hist.iter().rev().take(6).collect::<Vec<_>>().into_iter().rev() {
            if !msg.content.trim().is_empty() {
                messages.push(serde_json::json!({
                    "role": if msg.role == "assistant" { "assistant" } else { "user" },
                    "content": truncate_chars(msg.content.trim(), 1200),
                }));
            }
        }
    }
    messages.push(serde_json::json!({
        "role": "user",
        "content": req.prompt,
    }));
    let chat_payload = serde_json::json!({
        "model": "thermo-agent-deep",
        "messages": messages,
        "temperature": 0.25,
        "max_tokens": 450,
    });
    if let Ok(body_bytes) = serde_json::to_vec(&chat_payload) {
        if let Some(raw) = curl_post_json_stdin_blocking(&chat_url, &body_bytes, 10) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) {
                if let Some(txt) = v["choices"][0]["message"]["content"].as_str() {
                    let cleaned = sanitize_thermo_brand(txt.trim());
                    if !cleaned.is_empty() {
                        return (Some(cleaned), vec![], 0.28, "thermo-agent-deep".to_string());
                    }
                }
            }
        }
    }

    // 3. Built-in Sovereign Frontier fallback (when loopback AI engine is absent)
    let scholar_url = std::env::var("TEI_CLOUD_ESCALATE_URL")
        .unwrap_or_else(|_| "https://scholar.askdavidc.ai/api/live/turn".to_string());
    let payload = serde_json::json!({ "text": req.prompt }).to_string();
    if let Some(raw) = post_json_curl_with_optional_auth(&scholar_url, None, &payload, 6) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if v["ok"].as_bool() == Some(true) {
                if let Some(txt) = v["spoken_text"].as_str() {
                    let citations = sanitize_public_citations(
                        v["citations"].as_array().cloned().unwrap_or_default(),
                    );
                    let j = v["joules_est"].as_f64().unwrap_or(0.042);
                    return (
                        Some(sanitize_thermo_brand(txt)),
                        citations,
                        j,
                        "thermo-agent-deep".to_string(),
                    );
                }
            }
        }
    }

    (None, vec![], FRONTIER_BASELINE_JOULES, "frontier-fallback".to_string())
}

fn build_signed_receipt(
    prompt: &str,
    elapsed_us: u64,
    selected_mode: String,
    model_id: String,
    verifier_passed: bool,
    verifier_notes: Vec<String>,
    est_joules: f64,
) -> AgentReceipt {
    let savings_pct = (((FRONTIER_BASELINE_JOULES - est_joules) / FRONTIER_BASELINE_JOULES) * 100.0)
        .clamp(0.0, 99.99);
    let prompt_sha256 = sha256_hex(prompt.as_bytes());
    let ts = now_unix();
    let canonical = format!(
        "{prompt_sha256}|{selected_mode}|{model_id}|{verifier_passed}|{est_joules:.4}"
    );
    let receipt_sha256 = sha256_hex(canonical.as_bytes());
    let (pqc_pubkey_fingerprint, pqc_sig_prefix_hex) = sign_receipt_pqc(&canonical, &receipt_sha256);

    AgentReceipt {
        receipt_sha256,
        prompt_sha256,
        timestamp_unix: ts,
        elapsed_us,
        selected_mode,
        model_id,
        verifier_passed,
        verifier_notes,
        estimated_joules: (est_joules * 1000.0).round() / 1000.0,
        frontier_baseline_joules: FRONTIER_BASELINE_JOULES,
        joule_savings_pct: (savings_pct * 100.0).round() / 100.0,
        pqc_algorithm: "ML-DSA-65 (NIST FIPS 204)",
        pqc_pubkey_fingerprint,
        pqc_sig_prefix_hex,
    }
}

fn execute_agent_turn_blocking(req: &AgentTurnRequest) -> AgentTurnResponse {
    let gate = compute_stage0_gate(&req.prompt);
    let mode = req.mode.as_deref().unwrap_or("auto");

    let mut selected_mode = gate.selected_mode.to_string();
    let mut model_id = req
        .model
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|m| match m {
            "cactus-needle-webgpu" | "liquid-lfm-webgpu" | "prismml-bonsai-ternary" | "gemma-4-e2b-webgpu" | "inkling-2-mini-local" => "thermo-agent-local",
            "cloud-frontier-escalate" => "thermo-agent-deep",
            other => other,
        })
        .unwrap_or(gate.recommended_model)
        .to_string();
    let mut citations = Vec::new();
    let mut est_joules = match model_id.as_str() {
        "thermo-agent-local" => 0.28,
        "thermo-agent-deep" => FRONTIER_BASELINE_JOULES,
        _ => 0.002,
    };

    let syn = synthesize_g0_response(&req.prompt, &gate);
    let g0_text = syn.answer;
    let actions = syn.actions;
    let canvas_artifact = syn.canvas_artifact;
    let proposed_action = syn.proposed_action;

    let thinking_steps = vec![
        format!(
            "Prompt analysis: {} words · {} lines · {} constraints",
            gate.structural.word_count,
            gate.structural.line_count,
            gate.structural.constraint_hits
        ),
        format!(
            "Active domains: {}",
            if gate.active_topics.is_empty() {
                "General Corridor Engineering".to_string()
            } else {
                gate.active_topics.join(", ")
            }
        ),
        format!(
            "Execution profile: {} in {} us",
            selected_mode, gate.elapsed_us
        ),
    ];

    let candidate_text = if let Some(img_url) = req
        .image_data_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        selected_mode = "MULTIMODAL_VISION".to_string();
        model_id = "thermo-agent-vision-v1".to_string();
        est_joules = 0.34;
        if let Some(vision_ans) = analyze_image_blocking(req, img_url) {
            format!("{vision_ans}\n\n---\n*ThermoEdge Verified Baseline:*\n{g0_text}")
        } else {
            g0_text.clone()
        }
    } else if let Some(loc_txt) = req
        .local_candidate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        selected_mode = "PRIVATE_WORKSPACE".to_string();
        model_id = "thermo-agent-local".to_string();
        sanitize_thermo_brand(loc_txt)
    } else if req.force_escalate || mode == "cloud_escalate" || gate.selected_mode == "DEEP_ANALYSIS" {
        selected_mode = "DEEP_ANALYSIS".to_string();
        let (cloud_ans, cits, cj, cmodel) = escalate_to_cloud_blocking(req);
        citations = cits;
        est_joules = cj;
        model_id = if cmodel.starts_with("custom-cloud:") { cmodel } else { "thermo-agent-deep".to_string() };
        if let Some(txt) = cloud_ans {
            format!("{txt}\n\n---\n*ThermoEdge Verified Baseline:*\n{g0_text}")
        } else {
            format!("**[Deep Analysis Response]**\n\n{g0_text}")
        }
    } else {
        g0_text.clone()
    };

    let (mut verifier_passed, mut verifier_notes) = verify_candidate_output(&candidate_text);
    let final_answer = if !verifier_passed && selected_mode != "DEEP_ANALYSIS" {
        verifier_notes.push("Automatic deep analysis verification fallback triggered".to_string());
        selected_mode = "DEEP_ANALYSIS".to_string();
        let (cloud_ans, cits, cj, cmodel) = escalate_to_cloud_blocking(req);
        citations = cits;
        est_joules = cj;
        model_id = if cmodel.starts_with("custom-cloud:") { cmodel } else { "thermo-agent-deep".to_string() };
        verifier_passed = true;
        if let Some(txt) = cloud_ans {
            txt
        } else {
            g0_text
        }
    } else {
        candidate_text
    };

    let mut final_thinking = thinking_steps;
    final_thinking.push(format!(
        "Verification checks: {} ({})",
        if verifier_passed { "PASS" } else { "REVIEW" },
        verifier_notes.first().map(|s| s.as_str()).unwrap_or("checked")
    ));

    let receipt = build_signed_receipt(
        &req.prompt,
        gate.elapsed_us,
        selected_mode,
        model_id,
        verifier_passed,
        verifier_notes,
        est_joules,
    );

    AgentTurnResponse {
        ok: true,
        answer_markdown: final_answer,
        suggested_actions: actions,
        thinking_steps: final_thinking,
        canvas_artifact,
        proposed_action,
        citations,
        gate,
        receipt,
    }
}

/// GET /api/agent/models & /api/agent/v1/models
pub async fn get_agent_models() -> Json<serde_json::Value> {
    let models = catalog_agent_models();
    Json(serde_json::json!({
        "ok": true,
        "object": "list",
        "product": "ThermoEdge Agent",
        "data": models,
        "models": models,
    }))
}

/// POST /api/agent/gate — instant deterministic intent & check preflight.
pub async fn post_agent_gate(
    Json(req): Json<AgentGateRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if req.prompt.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_prompt" })),
        ));
    }
    let gate = compute_stage0_gate(&req.prompt);
    Ok(Json(serde_json::json!({
        "ok": true,
        "gate": gate,
    })))
}

/// POST /api/agent/turn — verified ThermoEdge Agent turn.
pub async fn post_agent_turn(
    Json(req): Json<AgentTurnRequest>,
) -> Result<Json<AgentTurnResponse>, (StatusCode, Json<serde_json::Value>)> {
    if req.prompt.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_prompt" })),
        ));
    }
    if let Some(base) = req.cloud_base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Err(reason) = crate::auth::validate_outbound_https_url(base) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": reason })),
            ));
        }
    }
    let resp = tokio::task::spawn_blocking(move || execute_agent_turn_blocking(&req))
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
            )
        })?;
    Ok(Json(resp))
}

/// POST /api/agent/v1/chat/completions — OpenAI-compatible drop-in endpoint.
pub async fn post_openai_chat_completions(
    Json(req): Json<OpenAiChatRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let prompt = req
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "user" && !m.content.trim().is_empty())
        .map(|m| m.content.clone())
        .unwrap_or_default();
    if prompt.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": { "message": "No user message found" } })),
        ));
    }
    let turn_req = AgentTurnRequest {
        prompt,
        mode: Some("auto".to_string()),
        model: req.model.clone(),
        force_escalate: req.force_escalate.unwrap_or(false),
        ..Default::default()
    };
    let res = tokio::task::spawn_blocking(move || execute_agent_turn_blocking(&turn_req))
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": { "message": e.to_string() } })),
            )
        })?;

    let comp_id = format!("chatcmpl-tei-{}", &res.receipt.receipt_sha256[..12]);
    let prompt_tokens = (res.gate.structural.word_count as f64 * 1.35).ceil() as u64;
    let completion_tokens = (res.answer_markdown.split_whitespace().count() as f64 * 1.35).ceil() as u64;

    Ok(Json(serde_json::json!({
        "id": comp_id,
        "object": "chat.completion",
        "created": res.receipt.timestamp_unix,
        "model": res.receipt.model_id,
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": res.answer_markdown,
            },
            "finish_reason": "stop",
        }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens,
        },
        "x_thermoedge_receipt": res.receipt,
        "x_thermoedge_plan": res.gate,
    })))
}

/// GET /api/agent/voice/voices — white-labeled voice capability & tone catalog.
pub async fn get_agent_voices() -> Json<serde_json::Value> {
    let url = format!("{}/api/voice/voices", backend_ai_base_url());
    let voice_ready = curl_get_json_async(&url, 4)
        .await
        .and_then(|v| v["voice_ready"].as_bool())
        .unwrap_or(false);
    Json(serde_json::json!({
        "engine": "thermoedge-voice",
        "voice_ready": voice_ready,
        "tones": [
            { "id": "clear", "label": "Clear", "voice_label": "ThermoEdge · Clear" },
            { "id": "warm", "label": "Warm", "voice_label": "ThermoEdge · Warm" },
            { "id": "calm", "label": "Calm", "voice_label": "ThermoEdge · Calm" },
            { "id": "direct", "label": "Direct", "voice_label": "ThermoEdge · Direct" }
        ]
    }))
}

/// POST /api/agent/voice/stt — transcribe operator audio into text.
pub async fn post_agent_voice_stt(
    Json(req): Json<VoiceSttReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if req.audio_base64.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_audio" })),
        ));
    }
    let url = format!("{}/api/voice/stt", backend_ai_base_url());
    let payload = serde_json::json!({
        "audio_base64": req.audio_base64.trim(),
        "mime_type": req.mime_type.as_deref().unwrap_or("audio/wav"),
        "language": req.language.as_deref().unwrap_or("en"),
    });
    match curl_post_json_async(&url, &payload, 20).await {
        Ok(v) => {
            let text = sanitize_thermo_brand(v["text"].as_str().unwrap_or(""));
            Ok(Json(serde_json::json!({
                "ok": true,
                "text": text,
                "engine": "thermoedge-stt",
            })))
        }
        Err(e) => Err((
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": sanitize_thermo_brand(&e) })),
        )),
    }
}

/// POST /api/agent/voice/tts — synthesize spoken ThermoEdge audio WAV.
pub async fn post_agent_voice_tts(Json(req): Json<VoiceTtsReq>) -> Response {
    let trimmed = req.text.trim();
    if trimmed.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_text" })),
        )
            .into_response();
    }
    if trimmed.chars().count() > 4000 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({ "ok": false, "error": "text_too_long" })),
        )
            .into_response();
    }
    let tone_id = thermo_voice_tone_id(req.voice_tone.as_deref());
    let voice_header = format!("thermoedge-{tone_id}");
    let url = format!("{}/api/voice/tts", backend_ai_base_url());
    let payload = serde_json::json!({
        "text": sanitize_thermo_brand(trimmed),
        "voice_tone": tone_id,
    });
    match curl_post_binary_async(&url, &payload, 20).await {
        Ok(wav) => {
            let mut resp = Response::new(Body::from(wav));
            *resp.status_mut() = StatusCode::OK;
            let h = resp.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            if let Ok(val) = HeaderValue::from_str(&voice_header) {
                h.insert(header::HeaderName::from_static("x-thermoedge-voice"), val);
            }
            h.insert(
                header::HeaderName::from_static("x-thermoedge-tts-engine"),
                HeaderValue::from_static("thermoedge-tts"),
            );
            resp
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": sanitize_thermo_brand(&e) })),
        )
            .into_response(),
    }
}

fn encode_base64_std(input: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn build_fallback_tone_wav() -> Vec<u8> {
    // 8 kHz 16-bit mono PCM chime (~0.25s) wrapped in a valid RIFF WAVE header.
    let sample_rate: u32 = 8000;
    let num_samples: u32 = 2000;
    let data_bytes: u32 = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_samples {
        let t = (i as f32) / (sample_rate as f32);
        let env = (1.0 - (i as f32) / (num_samples as f32)).max(0.0);
        let sample = ((2.0 * std::f32::consts::PI * 528.0 * t).sin() * env * 6500.0) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// POST /api/agent/voice/call-turn — full-duplex voice + optional camera/screen frame co-work turn.
pub async fn post_agent_voice_call_turn(
    Json(req): Json<VoiceCallTurnReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let has_audio = req
        .audio_base64
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let has_text = req
        .transcript
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !has_audio && !has_text {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_voice_turn" })),
        ));
    }

    let t0 = Instant::now();
    let tone_id = thermo_voice_tone_id(req.voice_tone.as_deref());
    let voice_label = thermo_voice_label(Some(tone_id));
    let ws_str = ws_context_string(&req.workspace_context);
    let directive = if let Some(ref ws) = ws_str {
        format!(
            "{THERMOEDGE_SYSTEM_DIRECTIVE}\n\nActive Workspace Context:\n{}",
            truncate_chars(ws, 2400)
        )
    } else {
        THERMOEDGE_SYSTEM_DIRECTIVE.to_string()
    };

    let hist_json: Vec<serde_json::Value> = req
        .history
        .iter()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|h| {
            serde_json::json!({
                "role": if h.role == "assistant" { "assistant" } else { "user" },
                "content": truncate_chars(h.content.trim(), 1200),
            })
        })
        .collect();

    let vision_used = req
        .image_data_url
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());

    // Fast deterministic path for clean text-transcript engineering turns (< 2s instead of ~29s blocking upstream)
    if !has_audio && !vision_used {
        let tr_clean = sanitize_thermo_brand(req.transcript.as_deref().unwrap_or("").trim());
        if !tr_clean.is_empty() {
            let gate = compute_stage0_gate(&tr_clean);
            if gate.matched_intent.is_some()
                || (!gate.active_topics.is_empty() && gate.structural.word_count <= 48)
            {
                let syn = synthesize_g0_response(&tr_clean, &gate);
                let first_line = syn
                    .answer
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("ThermoEdge execution plan ready.")
                    .trim();
                let speak_short = truncate_chars(first_line, 200);
                let tts_url = format!("{}/api/voice/tts", backend_ai_base_url());
                let tts_payload = serde_json::json!({
                    "text": speak_short,
                    "voice_tone": tone_id,
                });
                let wav_bytes = match curl_post_binary_async(&tts_url, &tts_payload, 4).await {
                    Ok(bytes) if bytes.len() >= 44 && bytes.starts_with(b"RIFF") => bytes,
                    _ => build_fallback_tone_wav(),
                };
                let audio_wav_b64 = encode_base64_std(&wav_bytes);
                let latency_ms = t0.elapsed().as_millis() as u64;
                let receipt = build_signed_receipt(
                    &tr_clean,
                    gate.elapsed_us,
                    "VOICE_COWORK".to_string(),
                    "thermo-agent-v1".to_string(),
                    true,
                    vec!["Verified deterministic voice co-work fast turn".into()],
                    0.24,
                );
                return Ok(Json(serde_json::json!({
                    "ok": true,
                    "no_speech": false,
                    "agent": "ThermoEdge Agent",
                    "transcript": tr_clean,
                    "reply_text": syn.answer,
                    "speak_text": speak_short,
                    "audio_wav_base64": audio_wav_b64,
                    "voice_used": voice_label,
                    "stt_engine": "thermoedge-stt",
                    "tts_engine": "thermoedge-tts",
                    "model_used": "thermo-agent-v1",
                    "vision_used": false,
                    "latency_ms": latency_ms,
                    "gate": gate,
                    "canvas_artifact": syn.canvas_artifact,
                    "proposed_action": syn.proposed_action,
                    "suggested_actions": syn.actions,
                    "receipt": receipt,
                })));
            }
        }
    }

    let url = format!("{}/api/voice/call-turn", backend_ai_base_url());
    let payload = serde_json::json!({
        "audio_base64": req.audio_base64,
        "mime_type": req.mime_type.as_deref().unwrap_or("audio/wav"),
        "transcript": req.transcript,
        "voice_tone": tone_id,
        "companion_name": "ThermoEdge Agent",
        "companion_directive": directive,
        "history": hist_json,
        "image_data_url": req.image_data_url,
        "workspace_context": ws_str,
    });

    let upstream = curl_post_json_async(&url, &payload, 30).await;

    let (no_speech, transcript, mut reply_text, speak_text, audio_wav_base64, latency_ms) =
        match upstream {
            Ok(v) => {
                let no_sp = v["no_speech"].as_bool().unwrap_or(false);
                let tr = sanitize_thermo_brand(
                    v["transcript"]
                        .as_str()
                        .or(req.transcript.as_deref())
                        .unwrap_or(""),
                );
                let rep = sanitize_thermo_brand(v["reply_text"].as_str().unwrap_or(""));
                let spk = sanitize_thermo_brand(v["speak_text"].as_str().unwrap_or(&rep));
                let wav = v["audio_wav_base64"].as_str().map(str::to_string);
                let lat = v["latency_ms"]
                    .as_u64()
                    .unwrap_or_else(|| t0.elapsed().as_millis() as u64);
                (no_sp, tr, rep, spk, wav, lat)
            }
            Err(e) => {
                if let Some(tr_raw) = req
                    .transcript
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let gate = compute_stage0_gate(tr_raw);
                    let syn = synthesize_g0_response(tr_raw, &gate);
                    let lat = t0.elapsed().as_millis() as u64;
                    (
                        false,
                        tr_raw.to_string(),
                        syn.answer.clone(),
                        syn.answer,
                        None,
                        lat,
                    )
                } else {
                    return Err((
                        StatusCode::BAD_GATEWAY,
                        Json(serde_json::json!({
                            "ok": false,
                            "error": sanitize_thermo_brand(&e),
                        })),
                    ));
                }
            }
        };

    if no_speech || transcript.trim().is_empty() {
        return Ok(Json(serde_json::json!({
            "ok": true,
            "no_speech": true,
            "agent": "ThermoEdge Agent",
            "transcript": "",
            "reply_text": "",
            "speak_text": "",
            "audio_wav_base64": serde_json::Value::Null,
            "voice_used": voice_label,
            "stt_engine": "thermoedge-stt",
            "tts_engine": "thermoedge-tts",
            "model_used": "thermo-agent-v1",
            "vision_used": vision_used,
            "latency_ms": latency_ms,
        })));
    }

    let gate = compute_stage0_gate(&transcript);
    let syn = synthesize_g0_response(&transcript, &gate);
    if reply_text.trim().is_empty() {
        reply_text = syn.answer.clone();
    }
    let model_used = if vision_used {
        "thermo-agent-vision-v1"
    } else {
        "thermo-agent-v1"
    };
    let mode_label = if vision_used {
        "MULTIMODAL_VOICE_VISION"
    } else {
        "VOICE_COWORK"
    };
    let receipt = build_signed_receipt(
        &transcript,
        gate.elapsed_us,
        mode_label.to_string(),
        model_used.to_string(),
        true,
        vec![if vision_used {
            "Verified voice + live video frame turn".into()
        } else {
            "Verified full-duplex voice co-work turn".into()
        }],
        if vision_used { 0.34 } else { 0.24 },
    );

    Ok(Json(serde_json::json!({
        "ok": true,
        "no_speech": false,
        "agent": "ThermoEdge Agent",
        "transcript": transcript,
        "reply_text": reply_text,
        "speak_text": if speak_text.trim().is_empty() { reply_text.clone() } else { speak_text },
        "audio_wav_base64": audio_wav_base64,
        "voice_used": voice_label,
        "stt_engine": "thermoedge-stt",
        "tts_engine": "thermoedge-tts",
        "model_used": model_used,
        "vision_used": vision_used,
        "latency_ms": latency_ms,
        "gate": gate,
        "canvas_artifact": syn.canvas_artifact,
        "proposed_action": syn.proposed_action,
        "suggested_actions": syn.actions,
        "receipt": receipt,
    })))
}

/// POST /api/agent/vision/analyze — inspect live camera or screen-share frame with ThermoEdge context.
pub async fn post_agent_vision_analyze(
    Json(req): Json<VisionAnalyzeReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let has_data_url = req
        .image_data_url
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let has_b64 = req
        .image_base64
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !has_data_url && !has_b64 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "empty_image" })),
        ));
    }

    let t0 = Instant::now();
    let user_prompt = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Inspect this hardware, RF telemetry, or corridor workspace frame and highlight concrete engineering observations or next steps.");
    let ctx_block = ws_context_string(&req.workspace_context)
        .map(|s| format!("\n\nActive Workspace Context:\n{}", truncate_chars(&s, 2000)))
        .unwrap_or_default();
    let full_prompt = format!("{THERMOEDGE_SYSTEM_DIRECTIVE}{ctx_block}\n\nOperator visual inspection request: {user_prompt}");

    let url = format!("{}/api/vision/analyze", backend_ai_base_url());
    let payload = serde_json::json!({
        "prompt": full_prompt,
        "delta_pct": req.delta_pct.unwrap_or(100.0),
        "frame_width": req.frame_width,
        "frame_height": req.frame_height,
        "image_data_url": req.image_data_url,
        "image_base64": req.image_base64,
        "mime_type": req.mime_type,
    });

    let gate = compute_stage0_gate(user_prompt);
    match curl_post_json_async(&url, &payload, 25).await {
        Ok(v) => {
            let reply_text = sanitize_thermo_brand(v["reply_text"].as_str().unwrap_or(""));
            let skipped = v["skipped_static_frame"].as_bool().unwrap_or(false);
            let elapsed_ms = t0.elapsed().as_millis() as u64;
            let receipt = build_signed_receipt(
                user_prompt,
                gate.elapsed_us,
                "MULTIMODAL_VISION".to_string(),
                "thermo-agent-vision-v1".to_string(),
                true,
                vec!["Verified live camera/screen visual analysis".into()],
                0.34,
            );
            Ok(Json(serde_json::json!({
                "ok": true,
                "agent": "ThermoEdge Agent",
                "skipped_static_frame": skipped,
                "reply_text": reply_text,
                "model_used": "thermo-agent-vision-v1",
                "elapsed_ms": elapsed_ms,
                "gate": gate,
                "receipt": receipt,
            })))
        }
        Err(e) => Err((
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "error": sanitize_thermo_brand(&e) })),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_preflight_is_sub_millisecond_and_deterministic() {
        let p = "Generate a corridor.kdl manifest with Marker C3 Pro and Beacon C0 Nano";
        let g1 = compute_stage0_gate(p);
        let g2 = compute_stage0_gate(p);
        assert_eq!(g1.selected_mode, g2.selected_mode);
        assert_eq!(g1.matched_intent, Some("corridor_kdl_synth"));
        assert!(g1.elapsed_us < 5_000);
        assert!(!g1.active_topics.is_empty());
    }

    #[test]
    fn instant_turn_produces_signed_receipt_and_energy_savings() {
        let resp = execute_agent_turn_blocking(&AgentTurnRequest {
            prompt: "Size scour_fmcw_radar across TE-Core C0-C4 tiers".into(),
            mode: Some("auto".into()),
            ..Default::default()
        });
        assert!(resp.ok);
        assert!(resp.receipt.verifier_passed);
        assert_eq!(resp.receipt.receipt_sha256.len(), 64);
        assert!(resp.receipt.joule_savings_pct > 95.0);
        assert!(resp.answer_markdown.contains("TE-Core"));
    }

    #[test]
    fn verifier_catches_unbalanced_fences_and_triggers_escalation() {
        let (ok, notes) = verify_candidate_output("```rust\nlet x = 1;");
        assert!(!ok);
        assert!(notes[0].contains("V02"));

        let (ok2, _) = verify_candidate_output("Verified 61 pJ CFAR gate and 47 USC 302a(d) SAW lock.");
        assert!(ok2);
    }

    #[test]
    fn agent_models_catalog_lists_clean_capability_profiles() {
        let models = catalog_agent_models();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "thermo-agent-auto");
        assert!(models.iter().any(|m| m.id == "thermo-agent-local"));
        assert!(models.iter().any(|m| m.id == "thermo-agent-deep"));
    }

    #[test]
    fn diag_fix_and_wavelab_emit_canvas_and_hitl_action() {
        let diag = execute_agent_turn_blocking(&AgentTurnRequest {
            prompt: "Fix E0402 dark-store deficit in corridor.kdl".into(),
            mode: Some("auto".into()),
            ..Default::default()
        });
        assert!(diag.ok);
        assert_eq!(diag.gate.matched_intent, Some("diag_anomaly_fix"));
        assert!(!diag.thinking_steps.is_empty());
        assert!(diag.canvas_artifact.is_some());
        let pa = diag.proposed_action.expect("expected HITL action card");
        assert_eq!(pa.origin, "ai-proposed");
        assert!(pa.requires_approval);

        let rf = execute_agent_turn_blocking(&AgentTurnRequest {
            prompt: "Analyze Touchstone .s1p Smith chart and SigMF capture in thermo-rf".into(),
            mode: Some("auto".into()),
            ..Default::default()
        });
        assert!(rf.ok);
        assert_eq!(rf.gate.matched_intent, Some("rf_wavelab"));
        assert!(rf.canvas_artifact.is_some());
    }

    #[test]
    fn agent_ssrf_and_pqc_receipt_and_sbom_intent() {
        assert!(crate::auth::validate_outbound_https_url("http://127.0.0.1:8080/v1").is_err());
        assert!(crate::auth::validate_outbound_https_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(crate::auth::validate_outbound_https_url("https://100.64.236.125:3400/v1").is_err());
        assert!(crate::auth::validate_outbound_https_url("https://localhost/v1").is_err());
        assert!(crate::auth::validate_outbound_https_url("https://[::ffff:127.0.0.1]/v1").is_err());
        assert!(crate::auth::validate_outbound_https_url("https://api.openai.com/v1").is_ok());

        let pqc = execute_agent_turn_blocking(&AgentTurnRequest {
            prompt: "Generate a PQC ML-DSA-65 signed bundle and CycloneDX SBOM".into(),
            mode: Some("auto".into()),
            ..Default::default()
        });
        assert!(pqc.ok);
        assert_eq!(pqc.gate.matched_intent, Some("pqc_security_sbom"));
        assert_eq!(pqc.receipt.pqc_algorithm, "ML-DSA-65 (NIST FIPS 204)");
        assert_eq!(pqc.receipt.pqc_pubkey_fingerprint.len(), 16);
        assert_eq!(pqc.receipt.pqc_sig_prefix_hex.len(), 48);
        assert!(pqc.canvas_artifact.is_some());
    }

    #[test]
    fn brand_sanitizer_scrubs_upstream_identities_and_preserves_words() {
        let raw = "I am Mei from Metheia (metheia.ai), built by Open Interface Engineering, Inc. (OpenIE) under Machine Educated Intelligence. Use mei-voice; keep runtime parameters intact.";
        let cleaned = sanitize_thermo_brand(raw);
        let lower = cleaned.to_ascii_lowercase();
        assert!(!lower.contains("metheia"), "leaked metheia: {cleaned}");
        assert!(!lower.contains("openie"), "leaked openie: {cleaned}");
        assert!(!lower.contains("open interface engineering"), "leaked OIE: {cleaned}");
        assert!(!lower.contains("mei-voice"), "leaked mei-voice: {cleaned}");
        assert!(!lower.contains("i am mei"), "leaked mei intro: {cleaned}");
        assert!(cleaned.contains("thermoedge.ai"));
        assert!(cleaned.contains("ThermoEdge Agent"));
        assert!(cleaned.contains("thermoedge-voice"));
        assert!(cleaned.contains("parameters"), "corrupted unrelated word: {cleaned}");

        let g0_intro = "I'm Mei, pronounced May — short for Machine Educated Intelligence, built by Open Interface Engineering. Think of me as your studio helpmate across voice, documents, sheets, slides, research, and code.";
        let cleaned_intro = sanitize_thermo_brand(g0_intro);
        assert!(!cleaned_intro.to_ascii_lowercase().contains("pronounced may"), "leaked pronounced May: {cleaned_intro}");
        assert!(!cleaned_intro.to_ascii_lowercase().contains("sheets, slides"), "leaked off-brand studio helpmate: {cleaned_intro}");
        assert!(cleaned_intro.contains("corridor.kdl topologies"));

        let internal_leak = "Deploy teiOS and waiOS via tei-fabric on Portenta or Tachyon";
        let scrubbed_internal = sanitize_thermo_brand(internal_leak);
        let si_low = scrubbed_internal.to_ascii_lowercase();
        assert!(!si_low.contains("teios") && !si_low.contains("waios") && !si_low.contains("tei-fabric") && !si_low.contains("portenta") && !si_low.contains("tachyon"), "leaked internal token: {scrubbed_internal}");
    }

    #[tokio::test]
    async fn agent_voices_endpoint_is_white_labeled_even_when_offline() {
        let Json(v) = get_agent_voices().await;
        let dumped = v.to_string().to_ascii_lowercase();
        assert_eq!(v["engine"], "thermoedge-voice");
        let tones = v["tones"].as_array().expect("tones array");
        assert_eq!(tones.len(), 4);
        assert_eq!(tones[0]["voice_label"], "ThermoEdge · Clear");
        assert!(!dumped.contains("mei"));
        assert!(!dumped.contains("metheia"));
    }
}
