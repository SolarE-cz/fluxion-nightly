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

//! The control path of this run (direct VPP, EEPROM mode writes or off) and a count of the
//! EEPROM writes the add-on sends. Every work mode, manual mode, charger use mode, Back Up
//! minimum SOC, export limit and HotStandBy write lands in the inverter flash, which wears; the
//! owner's direction is that every site runs direct VPP. The fleet reporter reads both from
//! `sensor.fluxion_control_path`.

use crate::vpp::ModePath;
use bevy_ecs::prelude::Resource;
use chrono::{DateTime, Duration, Utc};
use fluxion_types::config::ControlConfig;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use tracing::{debug, warn};

/// File of the write counts in the add-on's persistent storage
pub const DEFAULT_PATH: &str = "/data/eeprom_writes.json";

/// Window of [`WriteCounts::eeprom_writes_24h`]
pub const RECENT_WINDOW_HOURS: i64 = 24;

/// Write times older than this (from the newest write) are dropped. Far wider than the 24 h
/// window, so a wall clock that jumps forward and back by up to a few days loses no write.
pub const KEEP_DAYS: i64 = 7;

/// Most write times kept; older ones are dropped first. A site that writes more than this in a
/// day is far past any warning threshold; [`WriteCounts::eeprom_writes_24h_capped`] says so.
pub const MAX_RECENT: usize = 4096;

/// A direct VPP write time is saved at most this often (a keep-alive runs every minute)
const VPP_SAVE_EVERY_MINUTES: i64 = 10;

/// Largest file read at startup (the file holds at most [`MAX_RECENT`] times)
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// What is kept in the file
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    total: u64,
    #[serde(default)]
    recent: VecDeque<DateTime<Utc>>,
    #[serde(default)]
    last_eeprom_write: Option<DateTime<Utc>>,
    #[serde(default)]
    last_vpp_write: Option<DateTime<Utc>>,
    /// Since when the total counts: the first start, or the start after both files were lost
    #[serde(default)]
    counting_since: Option<DateTime<Utc>>,
}

impl Persisted {
    /// Drops write times older than [`KEEP_DAYS`] before the newest one (not before `now`: a
    /// clock that jumped forward must not erase them) and keeps at most [`MAX_RECENT`].
    fn prune(&mut self) {
        if let Some(newest) = self.recent.iter().max().copied() {
            let start = newest - Duration::days(KEEP_DAYS);
            self.recent.retain(|t| *t > start);
        }
        while self.recent.len() > MAX_RECENT {
            self.recent.pop_front();
        }
    }
}

/// The counts at one moment
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteCounts {
    pub eeprom_writes_24h: u64,
    /// The 24 h count hit [`MAX_RECENT`]: the real count is at least this
    pub eeprom_writes_24h_capped: bool,
    pub eeprom_writes_total: u64,
    pub last_eeprom_write: Option<DateTime<Utc>>,
    pub last_vpp_write: Option<DateTime<Utc>>,
    pub counting_since: Option<DateTime<Utc>>,
}

/// The file writer: one background thread saves the newest snapshot, in order, off the
/// command path
#[derive(Debug)]
struct Persister {
    path: PathBuf,
    save_lock: Arc<Mutex<()>>,
    wake: Mutex<Option<mpsc::Sender<()>>>,
    vpp_saved: Mutex<Option<DateTime<Utc>>>,
}

/// Whether the latest inverter state read worked, for `sensor.fluxion_control_path`. A read that
/// fails (inverter dead, Modbus dongle unplugged, integration offline) leaves FluxION unable to
/// control the site. Reporting only: no control decision reads it.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InverterReadHealth {
    /// `None` before the first read completed; `Some(true)` when the latest read of every
    /// configured inverter worked, `Some(false)` when the latest read of any inverter failed
    pub live: Option<bool>,
    /// Time of the first failed read of the current unbroken run of failures; `None` while live
    /// or before the first read
    pub not_live_since: Option<DateTime<Utc>>,
}

impl InverterReadHealth {
    /// Record one read cycle: `all_ok` when every configured inverter read worked, at `now`.
    /// A failure keeps the start of a run that is already going; a success clears it.
    pub fn record(&mut self, all_ok: bool, now: DateTime<Utc>) {
        if all_ok {
            self.not_live_since = None;
        } else if self.live != Some(false) {
            self.not_live_since = Some(now);
        }
        self.live = Some(all_ok);
    }
}

/// EEPROM and direct VPP writes of this add-on. Shared by the inverter adapter, the HotStandBy
/// system and the entity publisher; the counts survive restarts in [`DEFAULT_PATH`].
#[derive(Resource, Debug, Clone, Default)]
pub struct ControlWriteLog {
    inner: Arc<Mutex<Persisted>>,
    persister: Option<Arc<Persister>>,
}

impl ControlWriteLog {
    /// A log kept in memory only (tests, a run without `/data`)
    #[must_use]
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// A log persisted in `path`, starting from its content, or from the backup of the previous
    /// save when the file is unreadable. With neither, it counts from zero and says since when
    /// (`counting_since`).
    #[must_use]
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let backup = backup_path(&path);
        let persisted = match read_file(&path) {
            Ok(Some(persisted)) => Some(persisted),
            Ok(None) => read_file(&backup).ok().flatten(),
            Err(e) => match read_file(&backup) {
                Ok(Some(persisted)) => {
                    warn!(
                        "⚠️ EEPROM write counts in {:?} not readable ({e}); using the backup",
                        path
                    );
                    Some(persisted)
                }
                _ => {
                    warn!(
                        "⚠️ EEPROM write counts in {:?} not readable ({e}); counting from zero",
                        path
                    );
                    None
                }
            },
        };
        let mut persisted = persisted.unwrap_or_default();
        if persisted.counting_since.is_none() {
            persisted.counting_since = Some(Utc::now());
        }
        let inner = Arc::new(Mutex::new(persisted));
        let save_lock = Arc::new(Mutex::new(()));
        let (tx, rx) = mpsc::channel::<()>();
        {
            let inner = Arc::clone(&inner);
            let save_lock = Arc::clone(&save_lock);
            let path = path.clone();
            let spawned = std::thread::Builder::new()
                .name("eeprom-write-log".to_owned())
                .spawn(move || {
                    // Ends when every log handle is gone (the sender drops)
                    while rx.recv().is_ok() {
                        while rx.try_recv().is_ok() {}
                        save_now(&inner, &save_lock, &path);
                    }
                });
            if let Err(e) = spawned {
                warn!("⚠️ No EEPROM write-count saver ({e}); saving on the caller");
            }
        }
        Self {
            inner,
            persister: Some(Arc::new(Persister {
                path,
                save_lock,
                wake: Mutex::new(Some(tx)),
                vpp_saved: Mutex::new(None),
            })),
        }
    }

    /// The default file when `/data` exists, else in memory
    #[must_use]
    pub fn for_addon() -> Self {
        if Path::new("/data").is_dir() {
            Self::load(DEFAULT_PATH)
        } else {
            Self::in_memory()
        }
    }

    /// One EEPROM write was sent (`what`: the entity, for the debug log)
    pub fn record_eeprom(&self, now: DateTime<Utc>, what: &str) {
        self.record_eeprom_n(now, what, 1);
    }

    /// `n` EEPROM writes may have reached the inverter (a retried request can land more than
    /// once; an unanswered one may have landed). Counting high is the safe side for wear.
    pub fn record_eeprom_n(&self, now: DateTime<Utc>, what: &str, n: u32) {
        if n == 0 {
            return;
        }
        {
            let mut inner = self.inner.lock();
            inner.total = inner.total.saturating_add(u64::from(n));
            for _ in 0..n {
                inner.recent.push_back(now);
            }
            inner.last_eeprom_write = Some(now);
            inner.prune();
            debug!("💾 EEPROM write {} x{} ({} total)", what, n, inner.total);
        }
        self.request_save();
    }

    /// One direct VPP write was acknowledged (volatile; only its time is kept, saved at most
    /// every [`VPP_SAVE_EVERY_MINUTES`])
    pub fn record_vpp(&self, now: DateTime<Utc>) {
        self.inner.lock().last_vpp_write = Some(now);
        let Some(persister) = &self.persister else {
            return;
        };
        let due = {
            let mut saved = persister.vpp_saved.lock();
            let due = saved
                .is_none_or(|t| now - t >= Duration::minutes(VPP_SAVE_EVERY_MINUTES) || now < t);
            if due {
                *saved = Some(now);
            }
            due
        };
        if due {
            self.request_save();
        }
    }

    /// The counts at `now`. Does not drop anything: a clock that is wrong for a while changes
    /// only what is reported, not what is kept.
    #[must_use]
    pub fn counts(&self, now: DateTime<Utc>) -> WriteCounts {
        let inner = self.inner.lock();
        let start = now - Duration::hours(RECENT_WINDOW_HOURS);
        let recent = inner.recent.iter().filter(|t| **t > start).count();
        WriteCounts {
            eeprom_writes_24h: recent as u64,
            eeprom_writes_24h_capped: recent >= MAX_RECENT,
            eeprom_writes_total: inner.total,
            last_eeprom_write: inner.last_eeprom_write,
            last_vpp_write: inner.last_vpp_write,
            counting_since: inner.counting_since,
        }
    }

    /// Saves now on the calling thread, after any save in progress (shutdown, tests)
    pub fn flush(&self) {
        if let Some(p) = &self.persister {
            save_now(&self.inner, &p.save_lock, &p.path);
        }
    }

    fn request_save(&self) {
        let Some(p) = &self.persister else {
            return;
        };
        let sent = p.wake.lock().as_ref().is_some_and(|tx| tx.send(()).is_ok());
        if !sent {
            save_now(&self.inner, &p.save_lock, &p.path);
        }
    }
}

/// Takes the snapshot under the save lock, so saves land in order and the newest wins
fn save_now(inner: &Mutex<Persisted>, save_lock: &Mutex<()>, path: &Path) {
    let _order = save_lock.lock();
    let snapshot = inner.lock().clone();
    if let Err(e) = write_file(path, &snapshot) {
        warn!("⚠️ Cannot save EEPROM write counts to {:?}: {e}", path);
    }
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn read_file(path: &Path) -> std::io::Result<Option<Persisted>> {
    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Err(std::io::Error::other(format!(
            "{} bytes, over {MAX_FILE_BYTES}",
            metadata.len()
        )));
    }
    let text = std::fs::read_to_string(path)?;
    let mut persisted: Persisted = serde_json::from_str(&text).map_err(std::io::Error::other)?;
    persisted.prune();
    Ok(Some(persisted))
}

/// Writes a synced temporary file, keeps the previous file as the backup and renames the new one
/// in; a crash leaves the file, the backup or both readable
fn write_file(path: &Path, persisted: &Persisted) -> std::io::Result<()> {
    let text = serde_json::to_string(persisted).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    if path.exists() {
        std::fs::rename(path, backup_path(path))?;
    }
    std::fs::rename(&tmp, path)
}

/// State of `sensor.fluxion_control_path`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlPath {
    /// Direct VPP drives the modes (volatile writes; the one allowed basic work mode switch
    /// still counts as an EEPROM write)
    DirectVpp,
    /// The EEPROM mode writes drive the modes
    Eeprom,
    /// No mode writes: mode control off, or the startup check has not decided yet
    Off,
}

impl ControlPath {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectVpp => "direct_vpp",
            Self::Eeprom => "eeprom",
            Self::Off => "off",
        }
    }
}

/// The control path of this run with its description and the reason when it is not direct VPP
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPathReport {
    pub path: ControlPath,
    /// As in `/api/config` (`control.vpp_direct_path`)
    pub description: String,
    /// `mode_8` or `modes_1_7` on direct VPP, else `None`
    pub vpp_modes: Option<&'static str>,
    /// Inverters that run modes 1–7 only
    pub no_mode8: Vec<String>,
    pub reason: Option<String>,
}

/// The control path from the config and the decided mode path (`None`: no path state, the
/// path follows the config as in [`crate::vpp::active_path`]).
#[must_use]
pub fn control_path_report(control: &ControlConfig, path: Option<&ModePath>) -> ControlPathReport {
    let off_or_eeprom = |path: ControlPath, reason: &str| ControlPathReport {
        path,
        description: match path {
            ControlPath::Off => format!("no mode writes ({reason})"),
            _ => format!("EEPROM mode writes ({reason})"),
        },
        vpp_modes: None,
        no_mode8: Vec::new(),
        reason: Some(reason.to_owned()),
    };
    if !control.mode_control_enabled {
        return off_or_eeprom(
            ControlPath::Off,
            "mode control is off (control.mode_control_enabled)",
        );
    }
    if !control.vpp_direct_enabled {
        return off_or_eeprom(
            ControlPath::Eeprom,
            "direct VPP is off (control.vpp_direct_enabled)",
        );
    }
    let path = path
        .cloned()
        .unwrap_or_else(|| ModePath::Direct { no_mode8: vec![] });
    match &path {
        ModePath::Pending => ControlPathReport {
            path: ControlPath::Off,
            description: path.describe(),
            vpp_modes: None,
            no_mode8: Vec::new(),
            reason: Some("the direct VPP startup check has not decided yet".to_owned()),
        },
        ModePath::Direct { no_mode8 } => ControlPathReport {
            path: ControlPath::DirectVpp,
            description: path.describe(),
            vpp_modes: Some(if no_mode8.is_empty() {
                "mode_8"
            } else {
                "modes_1_7"
            }),
            no_mode8: no_mode8.clone(),
            reason: None,
        },
        ModePath::Eeprom(reason) => ControlPathReport {
            path: ControlPath::Eeprom,
            description: path.describe(),
            vpp_modes: None,
            no_mode8: Vec::new(),
            reason: Some(reason.clone()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverter_read_health_transitions() {
        let at = |s: &str| -> DateTime<Utc> { s.parse().unwrap() };
        let mut h = InverterReadHealth::default();
        assert_eq!((h.live, h.not_live_since), (None, None));
        h.record(true, at("2026-12-19T10:00:00Z"));
        assert_eq!((h.live, h.not_live_since), (Some(true), None));
        h.record(false, at("2026-12-19T10:00:05Z"));
        assert_eq!(h.live, Some(false));
        assert_eq!(h.not_live_since, Some(at("2026-12-19T10:00:05Z")));
        h.record(false, at("2026-12-19T10:00:10Z"));
        assert_eq!(h.not_live_since, Some(at("2026-12-19T10:00:05Z")));
        h.record(true, at("2026-12-19T10:00:15Z"));
        assert_eq!((h.live, h.not_live_since), (Some(true), None));
        h.record(false, at("2026-12-19T10:00:20Z"));
        assert_eq!(h.not_live_since, Some(at("2026-12-19T10:00:20Z")));
    }

    #[test]
    fn inverter_read_health_first_read_failing_sets_since() {
        let now: DateTime<Utc> = "2026-12-19T10:00:00Z".parse().unwrap();
        let mut h = InverterReadHealth::default();
        h.record(false, now);
        assert_eq!((h.live, h.not_live_since), (Some(false), Some(now)));
    }

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-16T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + Duration::minutes(minutes)
    }

    fn control(mode_control: bool, vpp: bool) -> ControlConfig {
        ControlConfig {
            mode_control_enabled: mode_control,
            vpp_direct_enabled: vpp,
            ..ControlConfig::default()
        }
    }

    #[test]
    fn counts_eeprom_writes_in_24_hours_and_in_total() {
        let log = ControlWriteLog::in_memory();
        log.record_eeprom(at(0), "select.a");
        log.record_eeprom(at(60), "select.b");
        log.record_vpp(at(61));
        let counts = log.counts(at(61));
        assert_eq!(counts.eeprom_writes_24h, 2);
        assert_eq!(counts.eeprom_writes_total, 2);
        assert_eq!(counts.last_eeprom_write, Some(at(60)));
        assert_eq!(counts.last_vpp_write, Some(at(61)));

        // The first write leaves the window, the total keeps it
        let counts = log.counts(at(24 * 60 + 1));
        assert_eq!(counts.eeprom_writes_24h, 1);
        assert_eq!(counts.eeprom_writes_total, 2);
    }

    #[test]
    fn recent_writes_are_bounded() {
        let log = ControlWriteLog::in_memory();
        for i in 0..(MAX_RECENT + 10) {
            log.record_eeprom(at(0) + Duration::seconds(i as i64), "x");
        }
        let counts = log.counts(at(0) + Duration::seconds((MAX_RECENT + 10) as i64));
        assert_eq!(counts.eeprom_writes_24h, MAX_RECENT as u64);
        assert!(counts.eeprom_writes_24h_capped);
        assert_eq!(counts.eeprom_writes_total, (MAX_RECENT + 10) as u64);
    }

    #[test]
    fn counts_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        let log = ControlWriteLog::load(&path);
        log.record_vpp(at(0));
        log.record_eeprom(at(1), "number.export_limit");
        log.record_eeprom(at(2), "select.work_mode");
        log.flush();

        let restarted = ControlWriteLog::load(&path);
        let counts = restarted.counts(at(3));
        assert_eq!(counts.eeprom_writes_total, 2);
        assert_eq!(counts.eeprom_writes_24h, 2);
        assert_eq!(counts.last_eeprom_write, Some(at(2)));
        assert_eq!(counts.last_vpp_write, Some(at(0)));
    }

    #[test]
    fn unreadable_file_counts_from_zero_and_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        std::fs::write(&path, "not json").unwrap();
        let log = ControlWriteLog::load(&path);
        assert_eq!(log.counts(at(0)).eeprom_writes_total, 0);
        log.record_eeprom(at(0), "x");
        log.flush();
        assert_eq!(
            ControlWriteLog::load(&path)
                .counts(at(0))
                .eeprom_writes_total,
            1
        );
    }

    #[test]
    fn oversized_file_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        std::fs::write(&path, " ".repeat(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert_eq!(
            ControlWriteLog::load(&path)
                .counts(at(0))
                .eeprom_writes_total,
            0
        );
    }

    #[test]
    fn concurrent_writes_never_roll_the_saved_total_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        let log = ControlWriteLog::load(&path);
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for i in 0..50 {
                        log.record_eeprom(at(i), "x");
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        log.flush();
        let restarted = ControlWriteLog::load(&path);
        assert_eq!(restarted.counts(at(60)).eeprom_writes_total, 400);
    }

    #[test]
    fn a_clock_jump_loses_no_recent_write() {
        let log = ControlWriteLog::in_memory();
        log.record_eeprom(at(0), "a");
        // The clock jumps two days ahead: reading and writing there drops nothing
        let ahead = at(2 * 24 * 60);
        assert_eq!(log.counts(ahead).eeprom_writes_24h, 0);
        log.record_eeprom(ahead, "b");
        // The clock is corrected: both writes are still counted
        let counts = log.counts(at(1));
        assert_eq!(counts.eeprom_writes_24h, 2);
        assert_eq!(counts.eeprom_writes_total, 2);
    }

    #[test]
    fn a_broken_file_recovers_from_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        let log = ControlWriteLog::load(&path);
        log.record_eeprom(at(0), "a");
        log.flush();
        log.record_eeprom(at(1), "b");
        log.flush();
        std::fs::write(&path, "{broken").unwrap();
        // The backup holds the save before the newest (the saver thread may have saved the
        // newest twice): never zero
        let restarted = ControlWriteLog::load(&path);
        let total = restarted.counts(at(2)).eeprom_writes_total;
        assert!((1..=2).contains(&total), "{total}");
    }

    #[test]
    fn counting_since_is_set_on_a_fresh_start_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        let log = ControlWriteLog::load(&path);
        let since = log.counts(at(0)).counting_since;
        assert!(since.is_some());
        log.record_eeprom(at(0), "a");
        log.flush();
        assert_eq!(
            ControlWriteLog::load(&path).counts(at(0)).counting_since,
            since
        );
    }

    #[test]
    fn a_vpp_time_alone_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eeprom_writes.json");
        let log = ControlWriteLog::load(&path);
        log.record_vpp(at(0));
        log.flush();
        assert_eq!(
            ControlWriteLog::load(&path).counts(at(2)).last_vpp_write,
            Some(at(0))
        );
    }

    #[test]
    fn direct_path_reports_its_vpp_modes() {
        let report = control_path_report(
            &control(true, true),
            Some(&ModePath::Direct { no_mode8: vec![] }),
        );
        assert_eq!(report.path.as_str(), "direct_vpp");
        assert_eq!(report.vpp_modes, Some("mode_8"));
        assert_eq!(report.reason, None);

        let report = control_path_report(
            &control(true, true),
            Some(&ModePath::Direct {
                no_mode8: vec!["ultra".to_owned()],
            }),
        );
        assert_eq!(report.path, ControlPath::DirectVpp);
        assert_eq!(report.vpp_modes, Some("modes_1_7"));
        assert_eq!(report.no_mode8, vec!["ultra".to_owned()]);
        assert_eq!(
            report.description,
            "direct VPP (modes 1-7, no mode 8: ultra)"
        );
    }

    #[test]
    fn fallback_reports_eeprom_with_its_reason() {
        let report = control_path_report(
            &control(true, true),
            Some(&ModePath::Eeprom(
                "solax_modbus 2026.9.2 too old".to_owned(),
            )),
        );
        assert_eq!(report.path.as_str(), "eeprom");
        assert_eq!(
            report.reason.as_deref(),
            Some("solax_modbus 2026.9.2 too old")
        );
        assert_eq!(report.vpp_modes, None);
    }

    #[test]
    fn config_fixes_the_path_before_the_decided_one() {
        let direct = ModePath::Direct { no_mode8: vec![] };
        let off = control_path_report(&control(false, true), Some(&direct));
        assert_eq!(off.path, ControlPath::Off);
        assert!(off.reason.unwrap().contains("mode_control_enabled"));

        let eeprom = control_path_report(&control(true, false), Some(&direct));
        assert_eq!(eeprom.path, ControlPath::Eeprom);
        assert!(eeprom.reason.unwrap().contains("vpp_direct_enabled"));

        let pending = control_path_report(&control(true, true), Some(&ModePath::Pending));
        assert_eq!(pending.path, ControlPath::Off);
        assert!(pending.reason.is_some());

        let unset = control_path_report(&control(true, true), None);
        assert_eq!(unset.path, ControlPath::DirectVpp);
    }
}
