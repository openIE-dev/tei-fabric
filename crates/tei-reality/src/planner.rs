#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::ledger::{ActionLogEntry, BitemporalLedger, NodeSigner, sha256_hex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannerPolicy {
    pub human_approved: bool,
    pub kill_switch_armed: bool,
    pub lawful_source_verified: bool,
    pub max_joule_budget: f64,
}

impl Default for PlannerPolicy {
    fn default() -> Self {
        Self {
            human_approved: false,
            kill_switch_armed: false,
            lawful_source_verified: true,
            max_joule_budget: 5.0,
        }
    }
}

/// Deterministic `data != control` planner gate:
/// models can analyze, propose forces, and draft recommendations, NEVER mutate state without a signed,
/// logged tool action and NEVER execute live trades/hedges without explicit human approval + kill switch clear.
pub fn execute_planner_tool(
    ledger: &mut BitemporalLedger,
    signer: &NodeSigner,
    tool_name: &str,
    target: &str,
    rationale: &str,
    payload: &str,
    known_time_s: i64,
    policy: &PlannerPolicy,
) -> ActionLogEntry {
    let step_seq = (ledger.actions.len() as u64) + 1;
    let payload_hash = sha256_hex(payload);

    let mut allowed = policy.lawful_source_verified && !policy.kill_switch_armed;
    let approved_by = if tool_name == "recommend_trade_execution" || tool_name == "execute_hedge" {
        if !policy.human_approved || policy.kill_switch_armed {
            allowed = false;
            "DENIED_HUMAN_APPROVAL_REQUIRED".into()
        } else {
            "HUMAN_STEWARD_SIGNED".into()
        }
    } else if !policy.lawful_source_verified {
        allowed = false;
        "DENIED_LAWFUL_SOURCE_MISSING".into()
    } else if policy.kill_switch_armed {
        allowed = false;
        "DENIED_KILL_SWITCH_TRIPPED".into()
    } else {
        "JCP_CAPABILITY_GRANT".into()
    };

    let sig_msg = format!(
        "ACT|{}|{}|{}|{}|{}|{}",
        step_seq, tool_name, target, payload_hash, known_time_s, allowed
    );
    let entry = ActionLogEntry {
        step_seq,
        tool_name: tool_name.into(),
        target: target.into(),
        rationale: rationale.into(),
        payload_hash,
        data_control_isolated: true,
        approved_by,
        known_time_s,
        allowed,
        signature_hex: signer.sign_canonical(&sig_msg),
    };
    ledger.record_action(entry.clone());
    entry
}
