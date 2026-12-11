#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ledger::BranchNode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchEvidence {
    pub event_label: String,
    pub likelihoods: BTreeMap<String, f64>, // branch_id -> P(E | b)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HorizonFan {
    pub p10_pct: f64,
    pub p25_pct: f64,
    pub p50_pct: f64,
    pub p75_pct: f64,
    pub p90_pct: f64,
    pub active_branch_count: usize,
    pub pruned_branch_count: usize,
    pub parent_weight_sums_ok: bool,
    pub dominant_branch_id: String,
    pub dominant_branch_label: String,
    pub dominant_weight: f64,
}

/// Applies Bayes' rule per sibling group under every parent, prunes below `prune_floor`,
/// and guarantees active sibling weights under every parent sum strictly to 1.0 (while preserving pruned branches in the ledger).
pub fn update_and_normalize_branches(
    branches: &mut [BranchNode],
    evidences: &[BranchEvidence],
    prune_floor: f64,
) -> HorizonFan {
    for ev in evidences {
        for b in branches.iter_mut() {
            if b.pruned {
                continue;
            }
            if let Some(&lik) = ev.likelihoods.get(&b.id) {
                b.weight *= lik.max(0.0);
            }
        }
        renormalize_parents(branches);
    }

    // Prune branches under active threshold while keeping them in the ledger for replay audit.
    let mut parent_ids: Vec<String> = branches
        .iter()
        .map(|b| b.parent_id.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    parent_ids.sort();

    for pid in &parent_ids {
        let active_idxs: Vec<usize> = branches
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.pruned && &b.parent_id == pid)
            .map(|(idx, _)| idx)
            .collect();
        if active_idxs.len() > 1 {
            for &idx in &active_idxs {
                if branches[idx].weight < prune_floor {
                    branches[idx].pruned = true;
                    branches[idx].weight = 0.0;
                }
            }
        }
    }
    renormalize_parents(branches);
    summarize_horizon_fan(branches)
}

pub fn renormalize_parents(branches: &mut [BranchNode]) {
    let mut sums: BTreeMap<String, f64> = BTreeMap::new();
    for b in branches.iter() {
        if !b.pruned {
            *sums.entry(b.parent_id.clone()).or_insert(0.0) += b.weight.max(0.0);
        }
    }
    for b in branches.iter_mut() {
        if !b.pruned {
            let z = *sums.get(&b.parent_id).unwrap_or(&0.0);
            if z > 1e-12 {
                b.weight = b.weight.max(0.0) / z;
            }
        }
    }
}

pub fn summarize_horizon_fan(branches: &[BranchNode]) -> HorizonFan {
    let mut active: Vec<&BranchNode> = branches.iter().filter(|b| !b.pruned).collect();
    let pruned_branch_count = branches.len().saturating_sub(active.len());

    let mut parent_sums: BTreeMap<&str, f64> = BTreeMap::new();
    for b in &active {
        *parent_sums.entry(b.parent_id.as_str()).or_insert(0.0) += b.weight;
    }
    let parent_weight_sums_ok = parent_sums
        .values()
        .all(|s| (*s - 1.0).abs() < 1e-6);

    active.sort_by(|a, b| {
        a.expected_shift_pct
            .partial_cmp(&b.expected_shift_pct)
            .unwrap_or(core::cmp::Ordering::Equal)
    });

    let dominant = active
        .iter()
        .max_by(|a, b| a.weight.partial_cmp(&b.weight).unwrap_or(core::cmp::Ordering::Equal))
        .copied();

    let total_w: f64 = active.iter().map(|b| b.weight).sum::<f64>().max(1e-9);
    let quantile = |q: f64| -> f64 {
        if active.is_empty() {
            return 0.0;
        }
        let target_w = q * total_w;
        let mut acc = 0.0;
        for b in &active {
            acc += b.weight;
            if acc >= target_w {
                return b.expected_shift_pct;
            }
        }
        active.last().map(|b| b.expected_shift_pct).unwrap_or(0.0)
    };

    HorizonFan {
        p10_pct: quantile(0.10),
        p25_pct: quantile(0.25),
        p50_pct: quantile(0.50),
        p75_pct: quantile(0.75),
        p90_pct: quantile(0.90),
        active_branch_count: active.len(),
        pruned_branch_count,
        parent_weight_sums_ok,
        dominant_branch_id: dominant.map(|b| b.id.clone()).unwrap_or_default(),
        dominant_branch_label: dominant.map(|b| b.label.clone()).unwrap_or_default(),
        dominant_weight: dominant.map(|b| b.weight).unwrap_or(0.0),
    }
}
