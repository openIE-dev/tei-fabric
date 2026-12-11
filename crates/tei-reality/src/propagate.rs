#![forbid(unsafe_code)]

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::ledger::PropagationLink;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropagatedImpact {
    pub market: String,
    pub signed_impact: f64,
    pub arrival_time_s: i64,
    pub lag_from_source_s: i64,
    pub hops: usize,
    pub path: Vec<String>,
    pub mechanism: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhysicalProjection {
    pub entity_id: String,
    pub entity_kind: String,
    pub current_level: f64,
    pub projected_level: f64,
    pub capacity: f64,
    pub fill_pct: f64,
    pub net_rate_per_hour: f64,
    pub horizon_hours: f64,
    pub eta_to_limit_hours: Option<f64>,
    pub conservation_law: String,
}

/// Propagates a source shock across the directed cross-market lag graph (many-worlds projection).
pub fn propagate_shock(
    source_market: &str,
    shock_magnitude: f64,
    t0_s: i64,
    links: &[PropagationLink],
    max_hops: usize,
) -> Vec<PropagatedImpact> {
    #[derive(Clone)]
    struct State {
        market: String,
        impact: f64,
        lag_s: i64,
        hops: usize,
        path: Vec<String>,
        mechanism: String,
    }

    let mut queue = VecDeque::new();
    queue.push_back(State {
        market: source_market.to_string(),
        impact: shock_magnitude,
        lag_s: 0,
        hops: 0,
        path: vec![source_market.to_string()],
        mechanism: "origin_shock".to_string(),
    });

    let mut best_by_market: BTreeMap<String, PropagatedImpact> = BTreeMap::new();

    while let Some(cur) = queue.pop_front() {
        if cur.hops >= max_hops {
            continue;
        }
        for link in links {
            if link.source_market != cur.market {
                continue;
            }
            if cur.path.contains(&link.target_market) {
                continue;
            }
            let next_impact = cur.impact * link.sign * link.strength;
            let next_lag = cur.lag_s + link.typical_lag_s;
            let mut next_path = cur.path.clone();
            next_path.push(link.target_market.clone());

            let candidate = PropagatedImpact {
                market: link.target_market.clone(),
                signed_impact: next_impact,
                arrival_time_s: t0_s + next_lag,
                lag_from_source_s: next_lag,
                hops: cur.hops + 1,
                path: next_path.clone(),
                mechanism: link.mechanism.clone(),
            };

            let replace = match best_by_market.get(&link.target_market) {
                None => true,
                Some(prev) => {
                    candidate.lag_from_source_s < prev.lag_from_source_s
                        || (candidate.lag_from_source_s == prev.lag_from_source_s
                            && candidate.signed_impact.abs() > prev.signed_impact.abs())
                }
            };
            if replace {
                best_by_market.insert(link.target_market.clone(), candidate);
            }

            if cur.hops + 1 < max_hops && next_impact.abs() > 1e-4 {
                queue.push_back(State {
                    market: link.target_market.clone(),
                    impact: next_impact,
                    lag_s: next_lag,
                    hops: cur.hops + 1,
                    path: next_path,
                    mechanism: link.mechanism.clone(),
                });
            }
        }
    }

    let mut out: Vec<PropagatedImpact> = best_by_market.into_values().collect();
    out.sort_by_key(|p| p.lag_from_source_s);
    out
}

/// Projects mass-conserved physical stock/flow state forward over `horizon_hours`.
pub fn project_physical_state(
    entity_id: &str,
    entity_kind: &str,
    current_level: f64,
    inflow_per_hour: f64,
    outflow_per_hour: f64,
    capacity: f64,
    horizon_hours: f64,
) -> PhysicalProjection {
    let cap = capacity.max(1e-6);
    let net_rate = inflow_per_hour - outflow_per_hour;
    let raw_proj = current_level + net_rate * horizon_hours;
    let projected_level = raw_proj.clamp(0.0, cap);
    let fill_pct = (projected_level / cap) * 100.0;

    let eta_to_limit_hours = if net_rate > 1e-9 && current_level < cap {
        Some((cap - current_level) / net_rate)
    } else if net_rate < -1e-9 && current_level > 0.0 {
        Some(current_level / (-net_rate))
    } else {
        None
    };

    PhysicalProjection {
        entity_id: entity_id.into(),
        entity_kind: entity_kind.into(),
        current_level,
        projected_level,
        capacity: cap,
        fill_pct,
        net_rate_per_hour: net_rate,
        horizon_hours,
        eta_to_limit_hours,
        conservation_law: format!(
            "dV/dt = inflow ({inflow_per_hour:.2}/h) - outflow ({outflow_per_hour:.2}/h) clamped to [0, {cap:.1}]"
        ),
    }
}
