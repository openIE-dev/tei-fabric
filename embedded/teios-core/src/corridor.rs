//! `teios_core::corridor` — Zero-allocation `#![no_std]` bridge between the
//! TEI Embedded ledger (`tei-ledger`) and Uniwireless Draft 0 (`corridor-core`).
//!
//! Maps `tei_ledger::JoulesSource` directly onto `corridor_core::report::Stamped`
//! (`measured: true` only when an `INA228` or on-board PMIC ADC actually read the
//! supply rail; `measured: false` for cycle-proxy/table), prices the MCU's cell
//! reserve under both primary-source rules (`Equinox` `arXiv:2604.19958v1` and
//! `Lyapunov` `arXiv:1012.1945`), scores candidate radio egress links via
//! `best_no_alloc`, places work across local/remote chips via `place_step`, and
//! emits a `\n`-free `"type":"corridor"` JSON object guaranteed to fit within
//! [`crate::LINE_CAP`].

use core::fmt::{self, Write};

use corridor_core::placement::{ChipCandidate, PlacementDecision, StepSpec, place_step};
use corridor_core::price::{Equinox, Lyapunov, NodeLoad, PriceRule};
use corridor_core::report::{CellReport, ChipReport, Directions, Health, LinkReport, Stamped};
use corridor_core::score::{Cost, best_no_alloc};
use tei_ledger::{CostTable, JoulesSource};

use crate::{BoardConfig, COST_CAPACITY, joules_source_str};

/// Live cell state observed on an embedded MCU board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellTelemetry {
    /// Joules currently stored above the board's reserve floor.
    pub stored_j: f64,
    /// Full usable store above reserve floor (joules).
    pub full_j: f64,
    /// Mean incoming harvest power over the last window (watts).
    pub harvest_w: f64,
    /// Die or enclosure temperature (°C).
    pub temp_c: f64,
    /// Number of deferred items waiting in the local queue.
    pub queue_len: usize,
    /// True iff `stored_j` / `harvest_w` were read from hardware rail telemetry.
    pub measured_power: bool,
    /// Monotonic observation timestamp (seconds).
    pub now_s: f64,
    /// Metric validity horizon (seconds).
    pub valid_s: f64,
    /// Number of ADC / meter samples backing the observation (`>= 1` if measured).
    pub samples: u32,
    /// Whether this cell currently relays traffic / offloads for neighbors.
    pub relaying: bool,
}

impl CellTelemetry {
    /// Stamp a value with honest `measured` vs `estimated` provenance.
    pub fn stamp(&self, value: f64) -> Stamped {
        if self.measured_power {
            Stamped::measured(value, self.now_s, self.valid_s, self.samples.max(1))
        } else {
            Stamped::estimated(value, self.now_s, self.valid_s)
        }
    }

    /// Build a Draft 0 [`CellReport`] priced by `price`.
    pub fn to_cell_report(&self, price: f64) -> CellReport {
        CellReport {
            stored_j: self.stamp(self.stored_j),
            harvest_w: self.stamp(self.harvest_w),
            price,
            relaying: self.relaying,
        }
    }
}

/// Static die parameters complementing a `CostTable` entry (`j_per_op`) so a
/// substrate can emit a complete 6-field Uniwireless [`ChipReport`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubstrateSpec {
    /// Substrate identifier matching `CostEntry::substrate` (e.g. `"crca"`).
    pub substrate: &'static str,
    /// Seconds to execute one step of the primitive on this substrate.
    pub time_per_step_s: f64,
    /// One-off joules to wake this substrate if rail-gated (`0.0` if awake).
    pub wake_j: f64,
    /// Seconds to wake this substrate (`0.0` if awake).
    pub wake_s: f64,
    /// Idle standing power while powered (watts).
    pub standing_w: f64,
    /// Free working SRAM available to this substrate (bytes).
    pub memory_free_bytes: u64,
}

/// Helper to construct a Draft 0 17-field [`LinkReport`] for an on-board or
/// shield radio (BLE 5.0, LoRa, Wi-Fi HaLow, LTE Cat.M1/NB-IoT, etc.).
#[allow(clippy::too_many_arguments)]
pub fn radio_link_report(
    energy_send_j_per_bit: f64,
    energy_recv_j_per_bit: f64,
    standing_w: f64,
    wake_j: f64,
    wake_s: f64,
    rate_bps: f64,
    delay_s: f64,
    peak_send_w: f64,
    money_per_bit: f64,
    largest_piece: u32,
    now_s: f64,
    valid_s: f64,
) -> LinkReport {
    let est = |v: f64| Stamped::estimated(v, now_s, valid_s);
    LinkReport {
        energy_send: est(energy_send_j_per_bit),
        energy_recv: est(energy_recv_j_per_bit),
        standing_w: est(standing_w),
        wake_j: est(wake_j),
        wake_s: est(wake_s),
        rate_bps: est(rate_bps),
        delay_s: est(delay_s),
        delay_slow_s: est(delay_s * 1.5),
        delivery: est(0.98),
        largest_piece,
        money_per_bit: est(money_per_bit),
        airtime_left_s: None,
        next_contact_s: est(0.0),
        peak_send_w: est(peak_send_w),
        directions: Directions::Both,
        operator_since_day: if money_per_bit > 0.0 { Some(19_000) } else { None },
        health: Health::default(),
        transmit_allowed: true,
    }
}

/// Allocation-free Uniwireless evaluation result emitted by an embedded MCU.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorridorVerdict {
    /// Primary-source Equinox marginal price $p_c \ge 1$ (`arXiv:2604.19958v1`).
    pub price_equinox: f64,
    /// Primary-source Lyapunov ESA marginal price $p_c \ge 1$ (`arXiv:1012.1945`).
    pub price_lyapunov: f64,
    /// Winning substrate name selected by `corridor_core::placement::place_step`.
    pub chosen_substrate: &'static str,
    /// Whether `place_step` admitted the work (`true` = `Run`, `false` = `Hold`).
    pub admitted: bool,
    /// Normalized Draft 0 placement score $S(c, x)$ of the winning substrate.
    pub placement_score: f64,
    /// Priced energy of the winning substrate (`p_c * E_run + E_move`), priced J.
    pub priced_energy_j: f64,
    /// Index of the lowest-score egress link from `best_no_alloc`, if any.
    pub best_link_idx: Option<usize>,
    /// Score $S(P)$ of the winning egress link, if any.
    pub best_link_score: f64,
    /// Provenance tier of the winning substrate's energy figure.
    pub joules_source: JoulesSource,
}

/// Evaluate `Equinox` + `Lyapunov` self-pricing, zero-alloc radio link selection,
/// and `place_step` across all substrates priced for `primitive_id` in `table`.
pub fn evaluate_board_corridor<const N: usize>(
    table: &CostTable<N>,
    specs: &[SubstrateSpec],
    primitive_id: u32,
    tel: &CellTelemetry,
    step: &StepSpec,
    egress_links: &[Cost],
    remote_peer: Option<ChipCandidate>,
) -> Option<CorridorVerdict> {
    let health = Health::default();
    let load = NodeLoad {
        temp_c: tel.temp_c,
        queue_len: tel.queue_len,
    };
    let eq = Equinox::default();
    let ly = Lyapunov::default();
    let price_equinox = eq.price_with_load(tel.stored_j, tel.full_j, tel.harvest_w, &health, load);
    let price_lyapunov = ly.price_with_load(tel.stored_j, tel.full_j, tel.harvest_w, &health, load);

    let (best_link_idx, best_link_score, best_out_cost) =
        match best_no_alloc(egress_links, step.result_bits.max(1.0), step.kind, step.m0) {
            Some((idx, sc)) => (Some(idx), sc, egress_links[idx]),
            None => (None, 0.0, Cost::default()),
        };

    let local_cell = tel.to_cell_report(price_equinox);
    let mut candidates = [ChipCandidate {
        cell_id: 0,
        chip_id: 0,
        cell: local_cell,
        chip: ChipReport {
            energy_per_step_j: tel.stamp(0.0),
            time_per_step_s: tel.stamp(0.0),
            wake_j: tel.stamp(0.0),
            wake_s: tel.stamp(0.0),
            standing_w: tel.stamp(0.0),
            memory_free_bytes: 0,
        },
        is_local: true,
        move_in: Cost::default(),
        move_out: Cost::default(),
    }; COST_CAPACITY + 1];
    let mut names: [&'static str; COST_CAPACITY + 1] = [""; COST_CAPACITY + 1];
    let mut sources: [JoulesSource; COST_CAPACITY + 1] = [JoulesSource::Table; COST_CAPACITY + 1];
    let mut count = 0usize;

    for entry in table.for_primitive(primitive_id) {
        if count >= COST_CAPACITY {
            break;
        }
        let Some(spec) = specs.iter().find(|s| s.substrate == entry.substrate) else {
            continue;
        };
        let stamp_entry = |v: f64| match entry.source {
            JoulesSource::Measured => {
                Stamped::measured(v, tel.now_s, tel.valid_s, tel.samples.max(1))
            }
            JoulesSource::CyclesProxy | JoulesSource::Table => {
                Stamped::estimated(v, tel.now_s, tel.valid_s)
            }
        };
        candidates[count] = ChipCandidate {
            cell_id: 0,
            chip_id: count,
            cell: local_cell,
            chip: ChipReport {
                energy_per_step_j: stamp_entry(entry.j_per_op),
                time_per_step_s: Stamped::estimated(spec.time_per_step_s, tel.now_s, tel.valid_s),
                wake_j: Stamped::estimated(spec.wake_j, tel.now_s, tel.valid_s),
                wake_s: Stamped::estimated(spec.wake_s, tel.now_s, tel.valid_s),
                standing_w: Stamped::estimated(spec.standing_w, tel.now_s, tel.valid_s),
                memory_free_bytes: spec.memory_free_bytes,
            },
            is_local: true,
            move_in: Cost::default(),
            move_out: best_out_cost,
        };
        names[count] = entry.substrate;
        sources[count] = entry.source;
        count += 1;
    }

    if let Some(peer) = remote_peer {
        if count < candidates.len() {
            candidates[count] = peer;
            names[count] = "remote-peer";
            sources[count] = if peer.chip.energy_per_step_j.measured {
                JoulesSource::Measured
            } else {
                JoulesSource::Table
            };
            count += 1;
        }
    }

    if count == 0 {
        return None;
    }

    match place_step(&candidates[..count], step, tel.now_s) {
        PlacementDecision::Run { index, eval } => Some(CorridorVerdict {
            price_equinox,
            price_lyapunov,
            chosen_substrate: names[index],
            admitted: true,
            placement_score: eval.score,
            priced_energy_j: eval.priced_energy,
            best_link_idx,
            best_link_score,
            joules_source: sources[index],
        }),
        PlacementDecision::HoldForWorth { best_index, best_eval } => Some(CorridorVerdict {
            price_equinox,
            price_lyapunov,
            chosen_substrate: names[best_index],
            admitted: false,
            placement_score: best_eval.score,
            priced_energy_j: best_eval.priced_energy,
            best_link_idx,
            best_link_score,
            joules_source: sources[best_index],
        }),
        PlacementDecision::HoldNoCandidate => None,
    }
}

/// Emit a `\n`-free `"type":"corridor"` JSON line reporting the MCU's live
/// Uniwireless pricing, chosen substrate, admission verdict, and egress link.
pub fn write_corridor_line<W: Write>(
    w: &mut W,
    board: &BoardConfig,
    v: &CorridorVerdict,
) -> fmt::Result {
    let verdict_str = if v.admitted { "run" } else { "hold" };
    write!(
        w,
        "{{\"type\":\"corridor\",\"board_id\":\"{}\",\"chosen\":\"{}\",\"verdict\":\"{}\",\"price_equinox\":{:.4},\"price_lyapunov\":{:.4},\"priced_energy_j\":{:e},\"placement_score\":{:.4}",
        board.board_id,
        v.chosen_substrate,
        verdict_str,
        v.price_equinox,
        v.price_lyapunov,
        v.priced_energy_j,
        v.placement_score,
    )?;
    if let Some(idx) = v.best_link_idx {
        write!(
            w,
            ",\"best_link_idx\":{idx},\"best_link_score\":{:.4}",
            v.best_link_score
        )?;
    }
    write!(
        w,
        ",\"joules_source\":\"{}\"}}",
        joules_source_str(v.joules_source)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LINE_CAP, PRIMITIVE_HASH};
    use corridor_core::score::Kind;
    use serde_json::Value;
    use tei_ledger::CostEntry;

    const TEST_BOARD: BoardConfig = BoardConfig {
        board_id: "portenta-c33",
        firmware: "teios-ra6m5/0.1.0",
    };

    #[test]
    fn corridor_bridge_prices_scarcity_and_fits_line_cap() {
        let mut table = CostTable::<COST_CAPACITY>::new();
        table
            .upsert(CostEntry {
                primitive_id: PRIMITIVE_HASH,
                substrate: "cpu-m33@200mhz",
                j_per_op: 8.0e-5,
                source: JoulesSource::Measured,
            })
            .unwrap();
        table
            .upsert(CostEntry {
                primitive_id: PRIMITIVE_HASH,
                substrate: "crca",
                j_per_op: 5.0e-6,
                source: JoulesSource::Measured,
            })
            .unwrap();

        let specs = [
            SubstrateSpec {
                substrate: "cpu-m33@200mhz",
                time_per_step_s: 0.0033,
                wake_j: 0.0,
                wake_s: 0.0,
                standing_w: 0.042,
                memory_free_bytes: 393_216,
            },
            SubstrateSpec {
                substrate: "crca",
                time_per_step_s: 0.0004,
                wake_j: 0.0,
                wake_s: 0.0,
                standing_w: 0.002,
                memory_free_bytes: 393_216,
            },
        ];

        let full_tel = CellTelemetry {
            stored_j: 450.0,
            full_j: 500.0,
            harvest_w: 0.025,
            temp_c: 29.0,
            queue_len: 0,
            measured_power: true,
            now_s: 10.0,
            valid_s: 60.0,
            samples: 4,
            relaying: true,
        };
        let low_tel = CellTelemetry {
            stored_j: 15.0,
            ..full_tel
        };

        let lora = radio_link_report(
            1.8e-5, 4.0e-6, 0.002, 0.005, 0.010, 5_400.0, 0.080, 0.396, 0.0, 222, 10.0, 60.0,
        );
        let links = [Cost::hop(&lora, 1.0, 1.0)];
        let step = StepSpec {
            worth: 0.05,
            steps: 1.0,
            input_bits: 0.0,
            result_bits: 104.0,
            rebuild_bits: 512.0,
            rebuild_steps: 1.0,
            memory_needed_bytes: 65_536,
            deadline_left_s: Some(0.500),
            kind: Kind::Urgent,
            m0: 1.0e-4,
        };

        let v_full =
            evaluate_board_corridor(&table, &specs, PRIMITIVE_HASH, &full_tel, &step, &links, None)
                .expect("full verdict");
        let v_low =
            evaluate_board_corridor(&table, &specs, PRIMITIVE_HASH, &low_tel, &step, &links, None)
                .expect("low verdict");

        assert_eq!(v_full.chosen_substrate, "crca");
        assert!(v_full.admitted);
        assert!(v_low.price_equinox > v_full.price_equinox);
        assert!(v_low.price_lyapunov > v_full.price_lyapunov);

        let mut line = std::string::String::new();
        write_corridor_line(&mut line, &TEST_BOARD, &v_full).unwrap();
        assert!(line.len() <= LINE_CAP, "len {} > {LINE_CAP}", line.len());
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["type"], "corridor");
        assert_eq!(parsed["board_id"], "portenta-c33");
        assert_eq!(parsed["chosen"], "crca");
        assert_eq!(parsed["verdict"], "run");
        assert_eq!(parsed["joules_source"], "measured");
    }
}
