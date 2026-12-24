// Copyright (c) 2025 SOLARE S.R.O.
//
// This file is part of FluxION.
//
// Licensed under the Creative Commons Attribution-NonCommercial-NoDerivatives 4.0 International
// (CC BY-NC-ND 4.0). You may use and share this file for non-commercial purposes only and you may not
// create derivatives. See <https://creativecommons.org/licenses/by-nc-nd/4.0/>.
//
// This software is provided "AS IS", without warranty of any kind.
//
// For commercial licensing, please contact: info@solare.cz

//! Main breaker protection for a direct VPP force charge (`control.main_breaker_a`).
//!
//! Under a direct VPP command a SolaX inverter pushes the exact battery power and ignores its own
//! `main_breaker_current_limit`, so a force charge on top of car charging trips the breaker
//! (Jakub's site, 2026-12-22: 30 kW battery + 30 kW cars and house = 60 kW, 88 A per phase on a
//! 50 A breaker, tripped after 7 min).
//!
//! The limiter is a feedback loop on the grid meter alone. The house load sensor is not used: on a
//! parallel pair it counts only the master's battery. Battery power is not used either: a slave
//! follows its master up to 90 s late. So the charge starts low, is held until the slave has
//! joined, then rises in steps; over the limit it is cut at once by the whole excess.
//!
//! A charge that PV is expected to fund (export curtailment on mode 8) is not ramped: it starts at
//! the wanted power and is only cut when the meter goes over the limit (a cloud, a car starting),
//! then raised back in the same steps.
//!
//! A grid-funded force charge also uses the measured charge of the batteries it commands (a
//! parallel pair's total), when that reading is live (it moved within [`BATTERY_FRESH_SECS`]).
//! The battery may take less than allowed: a BMS taper, a slave that lags, a SOC near full. Jakub's
//! site, 2026-12-24 03:25: allowed 29.3 kW, the pair drew 27.2 kW, a 4.7 kW house load started; a
//! cut of the 2 kW excess from the allowance gave 27.2 kW, what the battery already drew, and the
//! import stayed at 35 kW for 75 s. So a cut starts from the lower of the allowance and the
//! measured charge; once a fresh read shows the cut in the battery and the import is still over,
//! the next cut follows at once; and the allowance decays toward the measured charge while the
//! battery does not take it, so raises start from what the battery really draws.

use chrono::{DateTime, Duration, Utc};

/// Watts per ampere of breaker current on one phase (owner ruling, D. H., 2026-12-23): the limit
/// is phases × breaker A × 220 V, with no derating and no measured voltages. 3 × 50 A is
/// 33 000 W, the import Jakub's site ran at for months without a trip; 32 A is 21 120 W.
pub const WATTS_PER_AMP: f32 = 220.0;
/// Charge power a force charge starts with (W)
pub const START_W: i32 = 3000;
/// No raise for this long after the start: a parallel slave joins up to 90 s later (measured)
pub const START_HOLD_SECS: i64 = 120;
/// Largest single raise (W)
pub const RAISE_STEP_W: i32 = 3000;
/// Time between a change and the next raise: write, inverter ramp and a 15 s meter poll
pub const RAISE_SETTLE_SECS: i64 = 45;
/// Time between two cuts: the first must show in the meter before the next is computed
pub const CUT_SETTLE_SECS: i64 = 30;
/// Headroom below which the charge is not raised (no hunting around the limit)
const DEADBAND_W: f32 = 500.0;
/// A grid read older than this is not trusted: no charge push. State reads come every 5 s, so
/// this is several failed reads in a row (a full charge stays blind at most this long)
pub const MAX_READ_AGE_SECS: i64 = 30;
/// Step of the VPP power fields (W)
const POWER_STEP_W: i32 = 100;
/// A battery reading that has not moved for this long is not live (an inverter's own register
/// freezes under direct VPP mode 8): the limiter then works on the grid meter alone. A live
/// reading moves every solax_modbus poll (15 s)
pub const BATTERY_FRESH_SECS: i64 = 60;
/// A cut from the measured charge aims this far under the limit (W), so a load that is still
/// rising at the read does not take the import over again at the next one. The limit itself
/// (phases × A × 220 V) is unchanged
const CUT_MARGIN_W: f32 = 300.0;
/// A read shows the last cut once the measured charge is within this of the allowance (W)
const CUT_SHOWN_W: f32 = 300.0;
/// The allowance decays when the battery takes this much less (W) ...
const DECAY_TRIGGER_W: i32 = 1500;
/// ... down to the measured charge plus this (W)
const DECAY_MARGIN_W: i32 = 1000;
/// No decay for this long after a change: the battery (a slave) needs time to follow a raise
const DECAY_SETTLE_SECS: i64 = 60;
/// No raise while the battery takes more than this (W) less than allowed: it would change nothing
/// now and come in all at once later
const RAISE_DEFICIT_W: i32 = 700;

/// Import headroom (W, three-phase total) below the limit of a three-phase breaker of `breaker_a`
/// amps; negative when over. Each phase may import `breaker_a` × [`WATTS_PER_AMP`]. The battery
/// charge is symmetric, so the phase with the least room decides (× 3); a phase's import is its
/// own reading, but never less than a third of the total (all that is used when the phases do
/// not read). `None` without the total import.
#[must_use]
pub fn headroom_w(
    breaker_a: f32,
    import_w: Option<f32>,
    phase_import_w: Option<[f32; 3]>,
) -> Option<f32> {
    let import = import_w.filter(|w| w.is_finite())?;
    // In three-phase totals (× 3), so whole watts stay whole
    let worst = (0..3)
        .map(|i| {
            phase_import_w
                .map(|p| p[i])
                .filter(|w| w.is_finite())
                .map_or(import, |w| (3.0 * w).max(import))
        })
        .fold(f32::NEG_INFINITY, f32::max);
    Some(3.0 * breaker_a * WATTS_PER_AMP - worst)
}

/// The running charge of one inverter (or parallel pair) during a force charge
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Running {
    allowed_w: i32,
    started_at: DateTime<Utc>,
    changed_at: DateTime<Utc>,
    /// The last change was a cut
    cut: bool,
    /// Started low and held (a grid-funded force charge); otherwise cut-only
    ramp: bool,
    /// The read (headroom, measured charge) the last cut was computed from: a later cut needs
    /// another one
    cut_from: Option<(u32, u32)>,
}

/// The last battery reading and when it last moved
#[derive(Debug, Clone, Copy, PartialEq)]
struct BatteryRead {
    w: f32,
    moved_at: Option<DateTime<Utc>>,
}

/// Limits a grid charge to the breaker headroom. Call [`Self::reset`] whenever no force charge
/// runs, so the next one starts low again.
#[derive(Debug, Clone, Copy, Default)]
pub struct BreakerLimiter {
    running: Option<Running>,
    /// Kept across charges: whether the battery reading is live
    battery: Option<BatteryRead>,
}

impl BreakerLimiter {
    pub fn reset(&mut self) {
        self.running = None;
    }

    /// The measured charge (W, positive = charge) when the reading is live: it moved within
    /// [`BATTERY_FRESH_SECS`] of `read_at` (a first reading is not live until it moves)
    fn live_battery(&mut self, battery_w: Option<f32>, read_at: DateTime<Utc>) -> Option<f32> {
        let Some(w) = battery_w.filter(|w| w.is_finite()) else {
            self.battery = None;
            return None;
        };
        let read = match self.battery {
            Some(last) if last.w == w => last,
            Some(_) => BatteryRead {
                w,
                moved_at: Some(read_at),
            },
            None => BatteryRead { w, moved_at: None },
        };
        self.battery = Some(read);
        read.moved_at
            .filter(|at| read_at - *at <= Duration::seconds(BATTERY_FRESH_SECS))
            .map(|_| w)
    }

    /// Charge power (W, ≥ 0) allowed now for a wanted charge of `wanted_w`. `headroom` is from the
    /// read at `read_at`; `None` (unknown or old) allows nothing. `battery_w`: the measured charge
    /// of the batteries this charge commands (positive = charge) from the same read, `None` when
    /// it does not read; used by a ramped charge while it is live. `ramp`: a grid-funded force
    /// charge that starts low and is held; otherwise the wanted charge is cut only when over the
    /// limit. A change of `ramp` starts anew.
    pub fn step(
        &mut self,
        wanted_w: i32,
        headroom: Option<f32>,
        battery_w: Option<f32>,
        read_at: DateTime<Utc>,
        now: DateTime<Utc>,
        ramp: bool,
    ) -> i32 {
        let wanted_w = wanted_w.max(0);
        let measured = self.live_battery(battery_w, read_at);
        let Some(headroom) =
            headroom.filter(|_| now - read_at <= Duration::seconds(MAX_READ_AGE_SECS))
        else {
            self.running = None;
            return 0;
        };
        if self.running.is_some_and(|run| run.ramp != ramp) {
            self.running = None;
        }
        let Some(run) = self.running.as_mut() else {
            // The import before the start hides what the battery was covering: start low. A
            // PV-funded charge starts as wanted unless the meter is already over the limit.
            let allowed_w = if ramp {
                round_down(headroom).min(START_W)
            } else if headroom >= 0.0 {
                wanted_w
            } else {
                0
            }
            .min(wanted_w);
            self.running = Some(Running {
                allowed_w,
                started_at: now,
                changed_at: now,
                cut: false,
                ramp,
                cut_from: None,
            });
            return allowed_w;
        };
        run.allowed_w = run.allowed_w.min(wanted_w);
        // A read from before the last change says nothing about it
        if read_at <= run.changed_at {
            return run.allowed_w;
        }
        let since = now - run.changed_at;
        // The measured charge counts for a ramped charge only (a curtailment charge's PV limit
        // falls with its push)
        let measured = measured.filter(|_| run.ramp);
        let read = (headroom.to_bits(), measured.unwrap_or(f32::NAN).to_bits());
        if headroom < 0.0 {
            // The last cut shows in a new read and the import is still over: cut again now
            let cut_shown = run.cut
                && run.cut_from != Some(read)
                && measured.is_some_and(|w| w <= run.allowed_w as f32 + CUT_SHOWN_W);
            if run.allowed_w > 0
                && (!run.cut || cut_shown || since >= Duration::seconds(CUT_SETTLE_SECS))
            {
                run.allowed_w = match measured {
                    Some(w) => round_down(w.min(run.allowed_w as f32) + headroom - CUT_MARGIN_W)
                        .min(run.allowed_w),
                    None => round_down(run.allowed_w as f32 + headroom),
                };
                run.changed_at = now;
                run.cut = true;
                run.cut_from = Some(read);
            }
            return run.allowed_w;
        }
        // The battery takes less than allowed (a taper, a lagging slave): the allowance follows
        // it down, so the next raise starts from what the battery draws
        if let Some(w) = measured
            && read_at - run.changed_at >= Duration::seconds(DECAY_SETTLE_SECS)
            && now - run.started_at >= Duration::seconds(START_HOLD_SECS)
            && (w as i32) + DECAY_TRIGGER_W < run.allowed_w
        {
            run.allowed_w = round_down(w + DECAY_MARGIN_W as f32).min(run.allowed_w);
        }
        let taking = measured.is_none_or(|w| (w as i32) + RAISE_DEFICIT_W >= run.allowed_w);
        if headroom >= DEADBAND_W
            && taking
            && run.allowed_w < wanted_w
            && since >= Duration::seconds(RAISE_SETTLE_SECS)
            && (!run.ramp || now - run.started_at >= Duration::seconds(START_HOLD_SECS))
        {
            let raise = round_down(headroom).min(RAISE_STEP_W);
            run.allowed_w = (run.allowed_w + raise).min(wanted_w);
            run.changed_at = now;
            run.cut = false;
        }
        run.allowed_w
    }
}

/// Import cap (kW, three-phase total) of a three-phase main breaker of `breaker_a` amps
#[must_use]
pub fn import_cap_kw(breaker_a: f32) -> f32 {
    3.0 * breaker_a * WATTS_PER_AMP / 1000.0
}

/// Main breaker limit (A) the planner plans with: `control.main_breaker_a` when > 0, else the
/// inverter's own `main_breaker_current_limit` when it reads (set at commissioning, the normal
/// source). `None`: no limit known, grid charges are planned at full power.
#[must_use]
pub fn planner_breaker_a(configured_a: Option<u32>, inverter_a: Option<f32>) -> Option<f32> {
    match configured_a.filter(|a| *a > 0) {
        Some(a) => Some(a as f32),
        None => inverter_a.filter(|a| a.is_finite() && *a > 0.0),
    }
}

/// Load of the site without the batteries (W) as the guard sees it: the import of the worst phase
/// × 3 (see [`headroom_w`]) less the battery charge (`battery_charge_w`, positive = charge, every
/// battery on the meter). The battery charge is symmetric, so this is what the breaker leaves no
/// room for. `None` without the total import.
#[must_use]
pub fn measured_net_load_w(
    breaker_a: f32,
    import_w: Option<f32>,
    phase_import_w: Option<[f32; 3]>,
    battery_charge_w: f32,
) -> Option<f32> {
    let headroom = headroom_w(breaker_a, import_w, phase_import_w)?;
    let battery_charge_w = if battery_charge_w.is_finite() {
        battery_charge_w
    } else {
        0.0
    };
    Some(3.0 * breaker_a * WATTS_PER_AMP - headroom - battery_charge_w)
}

/// The site's grid import limit for the planner, from the configuration and the last state reads
/// (`(inverter state, read at)` per inverter). The limit and the grid meter come from the first
/// inverter that has a limit (one meter per site). The battery charge behind that meter is the
/// balance import − export + PV − house load when the house load reads (the adapter's house load
/// of a parallel pair is the whole pair's, see `battery_power_is_parallel_total`), else its battery
/// power with the read-only parallel units'. The other inverters add their battery power, except
/// the meter inverter's parallel units (`parallel_units`): the balance already has their battery,
/// and their own battery power stops updating under direct VPP mode 8. A read older than
/// [`MAX_READ_AGE_SECS`] measures nothing.
pub fn planner_grid_limit<'a>(
    configured_a: Option<u32>,
    states: impl IntoIterator<Item = (&'a crate::GenericInverterState, DateTime<Utc>)>,
    now: DateTime<Utc>,
) -> Option<fluxion_types::GridImportLimit> {
    let states: Vec<_> = states.into_iter().collect();
    let (breaker_a, meter) = match planner_breaker_a(configured_a, None) {
        Some(a) => (a, states.first().copied()),
        None => states.iter().find_map(|(state, at)| {
            planner_breaker_a(None, state.main_breaker_limit_a).map(|a| (a, Some((*state, *at))))
        })?,
    };
    let own_battery_w = |s: &crate::GenericInverterState| {
        s.battery_power_w + s.extra_battery_power_w.unwrap_or_default()
    };
    let measured_net_load_kw = meter
        .filter(|(_, at)| now - *at <= Duration::seconds(MAX_READ_AGE_SECS))
        .and_then(|(m, _)| {
            let behind_meter_w = match m.house_load_w.filter(|w| w.is_finite()) {
                Some(house_w) => {
                    m.grid_import_or_net_w() - m.grid_export_or_net_w() + m.pv_power_w - house_w
                }
                None => own_battery_w(m),
            };
            let others_w: f32 = states
                .iter()
                .filter(|(s, _)| !std::ptr::eq(*s, m) && !m.parallel_units.contains(&s.inverter_id))
                .map(|(s, _)| own_battery_w(s))
                .sum();
            measured_net_load_w(
                breaker_a,
                m.grid_import_w,
                m.grid_phase_import_w,
                behind_meter_w + others_w,
            )
        })
        .map(|w| w / 1000.0);
    log_planner_limit(breaker_a, configured_a.is_some_and(|a| a > 0));
    Some(fluxion_types::GridImportLimit {
        cap_kw: import_cap_kw(breaker_a),
        measured_net_load_kw,
    })
}

/// INFO when the planner's breaker limit or its source changes (the inverter's setting is the
/// normal source, owner 2026-12-23: no WARN)
fn log_planner_limit(breaker_a: f32, configured: bool) {
    static LOGGED: parking_lot::Mutex<Option<(u32, bool)>> = parking_lot::Mutex::new(None);
    let key = (breaker_a.to_bits(), configured);
    let mut logged = LOGGED.lock();
    if *logged != Some(key) {
        *logged = Some(key);
        tracing::info!(
            "Planner: grid charges planned under the main breaker, {} A from {} = {:.2} kW less the expected load",
            breaker_a,
            if configured {
                "control.main_breaker_a"
            } else {
                "the inverter's main_breaker_current_limit"
            },
            import_cap_kw(breaker_a)
        );
    }
}

fn round_down(w: f32) -> i32 {
    let w = w.max(0.0) as i32;
    w - w % POWER_STEP_W
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn t(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap()
    }

    #[test]
    fn planner_limit_prefers_the_option_then_the_inverter() {
        assert_eq!(planner_breaker_a(None, None), None);
        assert_eq!(planner_breaker_a(Some(0), Some(f32::NAN)), None);
        assert_eq!(planner_breaker_a(Some(0), Some(32.0)), Some(32.0));
        assert_eq!(planner_breaker_a(Some(50), Some(32.0)), Some(50.0));
        assert!((import_cap_kw(50.0) - 33.0).abs() < 1e-4);
        assert!((import_cap_kw(32.0) - 21.12).abs() < 1e-4);
    }

    #[test]
    fn measured_net_load_is_the_worst_phase_less_the_battery() {
        // 20 kW import, 12 kW of it on L1 (36 kW worst × 3); the battery charges 9 kW
        let load = measured_net_load_w(
            50.0,
            Some(20_000.0),
            Some([12_000.0, 4_000.0, 4_000.0]),
            9_000.0,
        );
        assert_eq!(load, Some(27_000.0));
        // No phases: the total
        assert_eq!(
            measured_net_load_w(50.0, Some(20_000.0), None, 9_000.0),
            Some(11_000.0)
        );
        assert_eq!(measured_net_load_w(50.0, None, None, 0.0), None);
    }

    #[test]
    fn planner_grid_limit_reads_the_meter_of_the_limited_inverter() {
        let now = t(1000);
        let state = crate::GenericInverterState {
            main_breaker_limit_a: Some(50.0),
            grid_import_w: Some(25_000.0),
            battery_power_w: 10_000.0,
            ..Default::default()
        };
        let limit = planner_grid_limit(None, [(&state, t(990))], now).unwrap();
        assert!((limit.cap_kw - 33.0).abs() < 1e-4);
        assert_eq!(limit.measured_net_load_kw, Some(15.0));
        // A pair: the master's battery power is its half; the house load (with the slave's
        // battery counted) gives the whole charge by the balance: 25 kW import, 5 kW house
        let pair = crate::GenericInverterState {
            house_load_w: Some(5_000.0),
            grid_export_w: Some(0.0),
            ..state.clone()
        };
        let limit = planner_grid_limit(None, [(&pair, t(990))], now).unwrap();
        assert_eq!(limit.measured_net_load_kw, Some(5.0));
        // An old read measures nothing; the limit stays
        let limit = planner_grid_limit(None, [(&state, t(900))], now).unwrap();
        assert_eq!(limit.measured_net_load_kw, None);
        // The option wins
        let limit = planner_grid_limit(Some(32), [(&state, t(990))], now).unwrap();
        assert!((limit.cap_kw - 21.12).abs() < 1e-4);
        // No limit anywhere
        let unlimited = crate::GenericInverterState::default();
        assert_eq!(planner_grid_limit(None, [(&unlimited, t(990))], now), None);
        assert_eq!(
            planner_grid_limit(Some(0), [(&unlimited, t(990))], now),
            None
        );
    }

    /// Jakub's Ultra pair on direct VPP mode 8 (2026-12-23, nightly 0.2.88): the pair charges
    /// 30 kW from the grid with 2.7 kW of house load and no car. The adapter gives the pair's
    /// battery total and the house load by the balance; the slave, also read as an inverter, has
    /// its frozen own register (191 W). The measured load is the house's, not 16.7 kW.
    #[test]
    fn planner_grid_limit_counts_a_pair_once() {
        let now = t(1000);
        let master = crate::GenericInverterState {
            inverter_id: "solax_80".into(),
            main_breaker_limit_a: Some(50.0),
            grid_import_w: Some(32_750.0),
            grid_export_w: Some(0.0),
            grid_phase_import_w: Some([10_916.0, 10_917.0, 10_917.0]),
            battery_power_w: 29_999.0,
            battery_power_is_parallel_total: true,
            house_load_w: Some(2_751.0),
            parallel_units: vec!["solax_81".into()],
            ..Default::default()
        };
        let slave = crate::GenericInverterState {
            inverter_id: "solax_81".into(),
            battery_power_w: 191.0,
            house_load_w: Some(-14_116.0),
            ..Default::default()
        };
        let limit = planner_grid_limit(None, [(&master, t(995)), (&slave, t(995))], now).unwrap();
        let load = limit.measured_net_load_kw.unwrap();
        assert!((load - 2.75).abs() < 0.01, "{load}");
        // An inverter that is not one of the pair's units still adds its battery
        let other = crate::GenericInverterState {
            inverter_id: "goodwe".into(),
            battery_power_w: 1_000.0,
            ..Default::default()
        };
        let limit = planner_grid_limit(None, [(&master, t(995)), (&other, t(995))], now).unwrap();
        let load = limit.measured_net_load_kw.unwrap();
        assert!((load - 1.75).abs() < 0.01, "{load}");
    }

    #[test]
    fn headroom_takes_the_worst_phase() {
        // 50 A: 11 000 W per phase, 33 000 W in total; 32 A: 21 120 W
        assert_eq!(headroom_w(50.0, Some(0.0), None), Some(33_000.0));
        assert_eq!(headroom_w(32.0, Some(0.0), None), Some(21_120.0));
        assert_eq!(headroom_w(50.0, Some(63_000.0), None), Some(-30_000.0));
        // 12 kW in total but 10 000 W of it on L1: 1 kW left there, so 3 kW symmetric
        assert_eq!(
            headroom_w(50.0, Some(12_000.0), Some([10_000.0, 1_000.0, 1_000.0])),
            Some(3_000.0)
        );
        // An exporting phase never counts for less than a third of the total import
        assert_eq!(
            headroom_w(50.0, Some(3_000.0), Some([-2_000.0, 2_500.0, 2_500.0])),
            Some(3.0 * (11_000.0 - 2_500.0))
        );
        assert_eq!(headroom_w(50.0, None, Some([0.0; 3])), None);
        assert_eq!(headroom_w(50.0, Some(f32::NAN), None), None);
    }

    #[test]
    fn unknown_or_old_import_stops_the_charge() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, None, None, t(0), t(0), true), 0);
        assert_eq!(
            l.step(30_000, Some(33_000.0), None, t(0), t(0), true),
            START_W
        );
        assert_eq!(
            l.step(
                30_000,
                Some(33_000.0),
                None,
                t(0),
                t(MAX_READ_AGE_SECS + 1),
                true
            ),
            0
        );
        // Back: it starts low again
        assert_eq!(
            l.step(30_000, Some(33_000.0), None, t(70), t(70), true),
            START_W
        );
    }

    #[test]
    fn a_small_wanted_charge_is_kept() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(2_000, Some(33_000.0), None, t(0), t(0), true), 2_000);
        assert_eq!(
            l.step(2_000, Some(29_000.0), None, t(200), t(200), true),
            2_000
        );
    }

    #[test]
    fn no_charge_starts_without_headroom() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(-500.0), None, t(0), t(0), true), 0);
        assert_eq!(l.step(30_000, Some(-500.0), None, t(300), t(300), true), 0);
        assert_eq!(
            l.step(30_000, Some(2_050.0), None, t(400), t(400), true),
            2_000
        );
    }

    /// A PV-funded charge (curtailment) starts as wanted, is cut only over the limit and raised
    /// back without the start hold
    #[test]
    fn a_pv_funded_charge_is_only_cut() {
        let mut l = BreakerLimiter::default();
        assert_eq!(
            l.step(30_000, Some(1_000.0), None, t(0), t(0), false),
            30_000
        );
        // A cloud: the grid tops up the charge, 4 kW over
        assert_eq!(
            l.step(30_000, Some(-4_000.0), None, t(5), t(5), false),
            26_000
        );
        // Not raised again within the settle time, then by one step
        assert_eq!(
            l.step(30_000, Some(9_000.0), None, t(30), t(30), false),
            26_000
        );
        assert_eq!(
            l.step(30_000, Some(9_000.0), None, t(50), t(50), false),
            29_000
        );
        // Already over the limit at the start: no charge
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(-100.0), None, t(0), t(0), false), 0);
    }

    /// A curtailment charge followed by a force charge starts low again (and back)
    #[test]
    fn a_change_between_ramped_and_cut_only_starts_anew() {
        let mut l = BreakerLimiter::default();
        assert_eq!(
            l.step(30_000, Some(20_000.0), None, t(0), t(0), false),
            30_000
        );
        assert_eq!(
            l.step(30_000, Some(20_000.0), None, t(5), t(5), true),
            START_W
        );
        assert_eq!(
            l.step(30_000, Some(20_000.0), None, t(10), t(10), false),
            30_000
        );
    }

    /// Closed loop with the plant measured on 2026-12-22: the meter is polled every 15 s, a command
    /// acts after 5 s on the master's half, the slave starts 90 s after the first command and then
    /// follows. Returns (time, import) every 5 s and the last allowed charge.
    fn simulate(load: impl Fn(i64) -> f32, until: i64) -> (Vec<(i64, f32)>, i32) {
        let plant = Plant {
            measured: false,
            ..Plant::default()
        };
        plant.run(load, |_| f32::INFINITY, until)
    }

    /// The simulated site of [`simulate`], with options
    struct Plant {
        /// The limiter gets the batteries' measured charge (a live reading)
        measured: bool,
        /// Grid meter (and battery reading) poll period (s): solax_modbus `scan_interval_fast`
        meter_period: i64,
        wanted_w: i32,
    }

    impl Default for Plant {
        fn default() -> Self {
            Self {
                measured: true,
                meter_period: 15,
                wanted_w: 30_000,
            }
        }
    }

    impl Plant {
        /// `cap(at)`: the most the batteries take (a BMS taper)
        fn run(
            &self,
            load: impl Fn(i64) -> f32,
            cap: impl Fn(i64) -> f32,
            until: i64,
        ) -> (Vec<(i64, f32)>, i32) {
            let mut limiter = BreakerLimiter::default();
            let mut pipe: VecDeque<i32> = [0].into();
            let mut meter = (load(0), 0.0);
            let mut trace = Vec::new();
            let mut allowed = 0;
            for at in (0..until).step_by(5) {
                let applied = pipe.pop_front().unwrap_or(allowed);
                let share = if at < 90 { 0.5 } else { 1.0 };
                let battery = (applied as f32 * share).min(cap(at));
                let import = load(at) + battery;
                if at % self.meter_period == 0 {
                    // A live reading moves by a few watts from poll to poll
                    meter = (import, battery + (at / self.meter_period % 3) as f32);
                }
                // FluxION reads HA every 5 s, so its read time moves although the value may be
                // older
                allowed = limiter.step(
                    self.wanted_w,
                    headroom_w(50.0, Some(meter.0), None),
                    self.measured.then_some(meter.1),
                    t(at),
                    t(at),
                    true,
                );
                pipe.push_back(allowed);
                trace.push((at, import));
            }
            (trace, allowed)
        }
    }

    /// Longest time (s) in a row above the 50 A limit, 33 kW
    fn longest_over(trace: &[(i64, f32)]) -> i64 {
        let (mut longest, mut run) = (0, 0);
        for (_, import) in trace {
            run = if *import > 33_000.0 { run + 5 } else { 0 };
            longest = longest.max(run);
        }
        longest
    }

    /// The night that tripped the breaker: cars and house take 30 kW during the whole block
    #[test]
    fn cars_already_charging_never_exceed_the_breaker() {
        let (trace, allowed) = simulate(|_| 30_000.0, 900);
        assert_eq!(longest_over(&trace), 0, "{trace:?}");
        assert!(allowed <= 3_000, "{allowed}");
    }

    /// Without cars the charge reaches the limit and stays there
    #[test]
    fn a_quiet_house_charges_up_to_the_limit() {
        let (trace, allowed) = simulate(|_| 2_000.0, 1_200);
        assert_eq!(longest_over(&trace), 0, "{trace:?}");
        let last = trace.last().unwrap().1;
        assert!((30_000.0..=33_000.0).contains(&last), "{last}");
        assert!(allowed >= 27_000, "{allowed}");
    }

    /// A car (22 kW) starts while the battery charges at the limit: cut within half a minute, and
    /// the charge comes back when the car is done
    #[test]
    fn a_car_starting_cuts_the_charge_and_its_end_restores_it() {
        let car = |at: i64| {
            if (901..1_800).contains(&at) {
                24_000.0
            } else {
                2_000.0
            }
        };
        let (trace, allowed) = simulate(car, 3_000);
        assert!(longest_over(&trace) <= 30, "{}", longest_over(&trace));
        let during = trace.iter().find(|(at, _)| *at == 1_700).unwrap().1;
        assert!((30_000.0..=33_000.0).contains(&during), "{during}");
        assert!(allowed >= 27_000, "{allowed}");
    }

    /// The longest time over the limit counted in meter reads: `period`-second polls that read
    /// over 33 kW in a row (what an HA automation on the meter entity sees)
    fn reads_over(trace: &[(i64, f32)], period: i64) -> usize {
        let (mut longest, mut run) = (0, 0);
        for (at, import) in trace.iter().filter(|(at, _)| at % period == 0) {
            let _ = at;
            run = if *import > 33_000.0 { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        longest
    }

    /// Jakub's site, 2026-12-24 03:25 (nightly 0.2.88): the guard allowed 29.3 kW, the pair drew
    /// 27.2 kW (BMS taper), a 4.7 kW house load started. The read at 03:25:37: 34 972 W, L1
    /// 11 668 W. The cut must take the import under 33 kW at the next read, even with the
    /// 03:25:52 load (35 275 W with the battery unchanged)
    #[test]
    fn event_2_the_first_cut_clears_the_overshoot() {
        let replay = |battery: Option<[f32; 2]>| {
            let mut l = BreakerLimiter {
                running: Some(Running {
                    allowed_w: 29_300,
                    started_at: t(0),
                    changed_at: t(500),
                    cut: false,
                    ramp: true,
                    cut_from: None,
                }),
                battery: None,
            };
            // The reading has been live: it moved at the read before
            let _ = l.step(
                29_300,
                Some(2_700.0),
                battery.map(|b| b[0]),
                t(985),
                t(985),
                true,
            );
            let phases = [11_668.0, 11_652.0, 11_652.0];
            let headroom = headroom_w(50.0, Some(34_972.0), Some(phases));
            l.step(
                29_300,
                headroom,
                battery.map(|b| b[1]),
                t(1000),
                t(1002),
                true,
            )
        };
        let allowed = replay(Some([27_246.0, 27_245.0]));
        // From the measured charge: 27 245 − 2 004 − 300
        assert_eq!(allowed, 24_900);
        let cut = 27_245.0 - allowed as f32;
        assert!(34_972.0 - cut < 33_000.0, "{cut}");
        assert!(35_275.0 - cut < 33_000.0, "{cut}");
        // Today's cut, from the allowance: 27.2 kW, what the battery already draws
        assert_eq!(replay(None), 27_200);
    }

    /// The same in the closed loop: charge at the cap, the battery tapers to 27.2 kW, then a
    /// 4.7 kW house load. With the measured charge the import is under 33 kW by the second meter
    /// read after the step (the site owner's automation acts after 30 s over); without it, as in
    /// 0.2.88, it stays over for a minute and more
    #[test]
    fn a_tapered_battery_and_a_load_step_stay_within_two_reads() {
        let load = |at: i64| {
            if at >= 1_500 {
                3_050.0 + 4_700.0
            } else {
                3_050.0
            }
        };
        let taper = |at: i64| if at >= 1_000 { 27_200.0 } else { f32::INFINITY };
        let plant = Plant {
            wanted_w: 29_300,
            ..Plant::default()
        };
        let (trace, allowed) = plant.run(load, taper, 2_400);
        assert!(reads_over(&trace, 15) <= 2, "{trace:?}");
        assert!(longest_over(&trace) <= 30, "{}", longest_over(&trace));
        // Back near the limit after the step
        let last = trace.last().unwrap().1;
        assert!((30_000.0..=33_000.0).contains(&last), "{last}");
        assert!(allowed >= 24_000, "{allowed}");
        let old = Plant {
            measured: false,
            ..plant
        };
        let (trace, _) = old.run(load, taper, 2_400);
        assert!(reads_over(&trace, 15) >= 4, "{}", reads_over(&trace, 15));
    }

    /// The allowance follows a tapering battery down, and no raise is pushed into a battery that
    /// does not take it
    #[test]
    fn the_allowance_decays_to_what_the_battery_takes() {
        let taper = |at: i64| if at >= 1_000 { 27_200.0 } else { f32::INFINITY };
        let (trace, allowed) = Plant::default().run(|_| 2_000.0, taper, 1_600);
        assert_eq!(longest_over(&trace), 0, "{trace:?}");
        assert!((27_200..=28_200).contains(&allowed), "{allowed}");
        // The taper ends: the charge rises back to the limit
        let taper = |at: i64| {
            if (1_000..1_600).contains(&at) {
                27_200.0
            } else {
                f32::INFINITY
            }
        };
        let (trace, allowed) = Plant::default().run(|_| 2_000.0, taper, 2_400);
        assert_eq!(longest_over(&trace), 0, "{trace:?}");
        assert!(allowed >= 30_000, "{allowed}");
    }

    /// Event 1 (2026-12-24 03:04): the battery took the whole allowance at the cap and a 4.6 kW
    /// load started. It still clears within two reads, with and without the measured charge
    #[test]
    fn event_1_a_load_step_at_the_cap() {
        let load = |at: i64| {
            if at >= 1_500 {
                3_300.0 + 4_600.0
            } else {
                3_300.0
            }
        };
        for measured in [true, false] {
            let plant = Plant {
                measured,
                wanted_w: 29_700,
                ..Plant::default()
            };
            let (trace, _) = plant.run(load, |_| f32::INFINITY, 2_400);
            assert!(reads_over(&trace, 15) <= 2, "{measured}: {trace:?}");
            assert!(longest_over(&trace) <= 30, "{measured}: {trace:?}");
        }
    }

    /// A battery reading that does not move (an inverter's own register frozen under mode 8) is
    /// not used: the limiter works as without it
    #[test]
    fn a_frozen_battery_reading_is_not_used() {
        let mut frozen = BreakerLimiter::default();
        let mut none = BreakerLimiter::default();
        for at in (0..2_000).step_by(5) {
            let headroom = Some(if (1_000..1_100).contains(&at) {
                -3_000.0
            } else {
                4_000.0
            });
            let a = frozen.step(30_000, headroom, Some(191.0), t(at), t(at), true);
            let b = none.step(30_000, headroom, None, t(at), t(at), true);
            assert_eq!(a, b, "{at}");
        }
        // A reading that stopped moving for longer than BATTERY_FRESH_SECS is dropped too
        let mut l = BreakerLimiter::default();
        assert_eq!(l.live_battery(Some(1_000.0), t(0)), None);
        assert_eq!(l.live_battery(Some(1_001.0), t(15)), Some(1_001.0));
        assert_eq!(
            l.live_battery(Some(1_001.0), t(15 + BATTERY_FRESH_SECS)),
            Some(1_001.0)
        );
        assert_eq!(
            l.live_battery(Some(1_001.0), t(16 + BATTERY_FRESH_SECS)),
            None
        );
        assert_eq!(l.live_battery(None, t(100)), None);
    }

    /// Worst time over the cap (s, and meter reads) after a 4.7 kW load step on a tapered battery,
    /// for a 15 s and a 5 s meter poll (solax_modbus `scan_interval_fast`); printed for the owner
    #[test]
    fn response_time_by_meter_period() {
        for (period, measured) in [(15, true), (5, true), (15, false), (5, false)] {
            let mut worst = (0, 0);
            // Every phase of the step against the poll and the read
            for offset in 0..15 {
                let step = 1_500 + offset * 5;
                let load = move |at: i64| if at >= step { 7_750.0 } else { 3_050.0 };
                let taper = |at: i64| if at >= 1_000 { 27_200.0 } else { f32::INFINITY };
                let plant = Plant {
                    meter_period: period,
                    wanted_w: 29_300,
                    measured,
                };
                let (trace, _) = plant.run(load, taper, 2_400);
                worst.0 = worst.0.max(longest_over(&trace));
                worst.1 = worst.1.max(reads_over(&trace, period));
            }
            println!(
                "meter period {period} s, measured charge {measured}: worst {} s over, {} reads",
                worst.0, worst.1
            );
            if measured {
                assert!(worst.1 <= 2, "{period}: {worst:?}");
            }
        }
    }
}
