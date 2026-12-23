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
}

/// Limits a grid charge to the breaker headroom. Call [`Self::reset`] whenever no force charge
/// runs, so the next one starts low again.
#[derive(Debug, Clone, Copy, Default)]
pub struct BreakerLimiter {
    running: Option<Running>,
}

impl BreakerLimiter {
    pub fn reset(&mut self) {
        self.running = None;
    }

    /// Charge power (W, ≥ 0) allowed now for a wanted charge of `wanted_w`. `headroom` is from the
    /// read at `read_at`; `None` (unknown or old) allows nothing. `ramp`: a grid-funded force
    /// charge that starts low and is held; otherwise the wanted charge is cut only when over
    /// the limit. A change of `ramp` starts anew.
    pub fn step(
        &mut self,
        wanted_w: i32,
        headroom: Option<f32>,
        read_at: DateTime<Utc>,
        now: DateTime<Utc>,
        ramp: bool,
    ) -> i32 {
        let wanted_w = wanted_w.max(0);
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
            });
            return allowed_w;
        };
        run.allowed_w = run.allowed_w.min(wanted_w);
        // A read from before the last change says nothing about it
        if read_at <= run.changed_at {
            return run.allowed_w;
        }
        let since = now - run.changed_at;
        if headroom < 0.0 {
            if run.allowed_w > 0 && (!run.cut || since >= Duration::seconds(CUT_SETTLE_SECS)) {
                run.allowed_w = round_down(run.allowed_w as f32 + headroom);
                run.changed_at = now;
                run.cut = true;
            }
        } else if headroom >= DEADBAND_W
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
/// balance import − export + PV − house load when the house load reads (it counts the batteries of
/// a parallel pair's slave, which `battery_power_w` leaves out), else its battery power with the
/// read-only parallel units'; the other inverters add their battery power. A read older than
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
                .filter(|(s, _)| !std::ptr::eq(*s, m))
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
        assert_eq!(l.step(30_000, None, t(0), t(0), true), 0);
        assert_eq!(l.step(30_000, Some(33_000.0), t(0), t(0), true), START_W);
        assert_eq!(
            l.step(30_000, Some(33_000.0), t(0), t(MAX_READ_AGE_SECS + 1), true),
            0
        );
        // Back: it starts low again
        assert_eq!(l.step(30_000, Some(33_000.0), t(70), t(70), true), START_W);
    }

    #[test]
    fn a_small_wanted_charge_is_kept() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(2_000, Some(33_000.0), t(0), t(0), true), 2_000);
        assert_eq!(l.step(2_000, Some(29_000.0), t(200), t(200), true), 2_000);
    }

    #[test]
    fn no_charge_starts_without_headroom() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(-500.0), t(0), t(0), true), 0);
        assert_eq!(l.step(30_000, Some(-500.0), t(300), t(300), true), 0);
        assert_eq!(l.step(30_000, Some(2_050.0), t(400), t(400), true), 2_000);
    }

    /// A PV-funded charge (curtailment) starts as wanted, is cut only over the limit and raised
    /// back without the start hold
    #[test]
    fn a_pv_funded_charge_is_only_cut() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(1_000.0), t(0), t(0), false), 30_000);
        // A cloud: the grid tops up the charge, 4 kW over
        assert_eq!(l.step(30_000, Some(-4_000.0), t(5), t(5), false), 26_000);
        // Not raised again within the settle time, then by one step
        assert_eq!(l.step(30_000, Some(9_000.0), t(30), t(30), false), 26_000);
        assert_eq!(l.step(30_000, Some(9_000.0), t(50), t(50), false), 29_000);
        // Already over the limit at the start: no charge
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(-100.0), t(0), t(0), false), 0);
    }

    /// A curtailment charge followed by a force charge starts low again (and back)
    #[test]
    fn a_change_between_ramped_and_cut_only_starts_anew() {
        let mut l = BreakerLimiter::default();
        assert_eq!(l.step(30_000, Some(20_000.0), t(0), t(0), false), 30_000);
        assert_eq!(l.step(30_000, Some(20_000.0), t(5), t(5), true), START_W);
        assert_eq!(l.step(30_000, Some(20_000.0), t(10), t(10), false), 30_000);
    }

    /// Closed loop with the plant measured on 2026-12-22: the meter is polled every 15 s, a command
    /// acts after 5 s on the master's half, the slave starts 90 s after the first command and then
    /// follows. Returns (time, import) every 5 s and the last allowed charge.
    fn simulate(load: impl Fn(i64) -> f32, until: i64) -> (Vec<(i64, f32)>, i32) {
        let mut limiter = BreakerLimiter::default();
        let mut pipe: VecDeque<i32> = [0].into();
        let mut meter = (load(0), 0);
        let mut trace = Vec::new();
        let mut allowed = 0;
        for at in (0..until).step_by(5) {
            let applied = pipe.pop_front().unwrap_or(allowed);
            let share = if at < 90 { 0.5 } else { 1.0 };
            let import = load(at) + applied as f32 * share;
            if at % 15 == 0 {
                meter = (import, at);
            }
            // FluxION reads HA every 5 s, so its read time moves although the value may be older
            allowed = limiter.step(
                30_000,
                headroom_w(50.0, Some(meter.0), None),
                t(at),
                t(at),
                true,
            );
            pipe.push_back(allowed);
            trace.push((at, import));
        }
        (trace, allowed)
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
}
