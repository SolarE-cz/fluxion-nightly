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

use super::AppConfig;
use super::web_shape;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// Configuration metadata for tracking changes
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigMetadata {
    /// When the configuration was last modified
    pub last_modified: DateTime<Utc>,
    /// Source of modification (web_ui, startup, migration, etc.)
    pub modified_by: String,
    /// Configuration format version
    pub version: String,
}

impl Default for ConfigMetadata {
    fn default() -> Self {
        Self {
            last_modified: Utc::now(),
            modified_by: "startup".to_string(),
            version: "1.0.0".to_string(),
        }
    }
}

/// Configuration with metadata wrapper
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedConfig {
    pub config: AppConfig,
    pub metadata: ConfigMetadata,
}

/// Configuration persistence manager
pub struct ConfigPersistence {
    /// Primary config file path (/data/config.json)
    config_path: PathBuf,
}

impl ConfigPersistence {
    /// Create a new config persistence manager
    pub fn new(config_path: impl Into<PathBuf>) -> Self {
        let config_path = config_path.into();

        Self { config_path }
    }

    /// Default persistence manager for production (/data/config.json)
    pub fn default_production() -> Self {
        Self::new("/data/config.json")
    }

    /// Load configuration from persistent storage, strictly in the add-on shape (tests; start-up
    /// uses [`Self::load_over`])
    ///
    /// # Errors
    /// Returns error if file cannot be read or parsed
    #[cfg(test)]
    pub fn load(&self) -> Result<PersistedConfig> {
        let contents = fs::read_to_string(&self.config_path).context(format!(
            "Failed to read config from {}",
            self.config_path.display()
        ))?;

        let persisted: PersistedConfig =
            serde_json::from_str(&contents).context("Failed to parse config JSON")?;

        info!(
            "✅ Loaded configuration from {}",
            self.config_path.display()
        );
        Ok(persisted)
    }

    /// Save configuration to persistent storage
    ///
    /// # Errors
    /// Returns error if file cannot be written
    pub fn save(&self, config: &AppConfig, modified_by: &str) -> Result<()> {
        // Validate before saving
        config.validate()?;

        let persisted = PersistedConfig {
            config: config.clone(),
            metadata: ConfigMetadata {
                last_modified: Utc::now(),
                modified_by: modified_by.to_string(),
                version: "1.0.0".to_string(),
            },
        };

        // Ensure parent directory exists
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent).context(format!(
                "Failed to create config directory {}",
                parent.display()
            ))?;
        }

        let json = serde_json::to_string_pretty(&persisted)?;
        let temp_path = self.config_path.with_extension("bak");
        fs::write(&temp_path, json).context(format!(
            "Failed to write config to {}",
            self.config_path.display()
        ))?;
        fs::rename(&temp_path, &self.config_path)?;

        info!(
            "✅ Saved configuration to {} (modified by: {modified_by})",
            self.config_path.display()
        );
        Ok(())
    }
    /// Check if persistent config exists
    pub fn exists(&self) -> bool {
        self.config_path.exists()
    }

    /// The `config` object of the stored file, in whatever shape it was written
    ///
    /// # Errors
    /// When the file cannot be read, is not JSON or has no `config` object
    pub fn load_raw(&self) -> Result<serde_json::Value> {
        let contents = fs::read_to_string(&self.config_path).context(format!(
            "Failed to read config from {}",
            self.config_path.display()
        ))?;
        let mut file: serde_json::Value =
            serde_json::from_str(&contents).context("Failed to parse config JSON")?;
        match file.get_mut("config").map(serde_json::Value::take) {
            Some(config @ serde_json::Value::Object(_)) => Ok(config),
            _ => anyhow::bail!("config JSON has no \"config\" object"),
        }
    }

    /// The stored config (either shape, or a mix; keys it lacks taken from `base`), and whether
    /// the file should be written again in the add-on shape. Logs what it migrated.
    ///
    /// # Errors
    /// When the file cannot be used: not JSON, or a value of the wrong type
    pub fn load_over(&self, base: &AppConfig) -> Result<(AppConfig, bool)> {
        let stored = self.load_raw()?;
        let base_json = serde_json::to_value(base)?;
        let missing = web_shape::missing_keys(&base_json, &stored);
        let (config, mapped) = web_shape::merge_over(base, &stored)
            .context("Stored config has a value of the wrong type")?;
        if !missing.is_empty() {
            warn!(
                "Web UI config {} lacks {} keys (written by an older version); taken from the add-on options: {}",
                self.config_path.display(),
                missing.len(),
                missing.join(", ")
            );
        }
        if !mapped.renamed.is_empty() || !mapped.not_stored.is_empty() {
            warn!(
                "Web UI config {} has keys of the web API shape; migrated: {}",
                self.config_path.display(),
                mapped
                    .renamed
                    .iter()
                    .chain(&mapped.not_stored)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !mapped.unknown.is_empty() {
            warn!(
                "Web UI config {} has unknown keys, ignored: {:?}",
                self.config_path.display(),
                mapped.unknown
            );
        }
        let rewrite = !missing.is_empty()
            || !mapped.renamed.is_empty()
            || !mapped.not_stored.is_empty()
            || !mapped.unknown.is_empty();
        Ok((config, rewrite))
    }

    /// Keep the stored file as `<name>.<tag>-<timestamp>`: moved away when `keep` is false,
    /// copied when it is true
    ///
    /// # Errors
    /// When the file cannot be renamed or copied
    pub fn back_up(&self, tag: &str, keep: bool) -> Result<PathBuf> {
        let mut name = self.config_path.as_os_str().to_owned();
        name.push(format!(".{tag}-{}", Utc::now().format("%Y%m%dT%H%M%SZ")));
        let mut backup = PathBuf::from(&name);
        // Never over an earlier backup of the same second
        for n in 1..100 {
            if !backup.exists() {
                break;
            }
            let mut numbered = name.clone();
            numbered.push(format!("-{n}"));
            backup = PathBuf::from(numbered);
        }
        if keep {
            fs::copy(&self.config_path, &backup)?;
        } else {
            fs::rename(&self.config_path, &backup)?;
        }
        Ok(backup)
    }
}

/// Stored keys a web change never sets
const WEB_NEVER_WRITES: &[&[&str]] = &[
    &["system", "ha_base_url"],
    &["system", "ha_token"],
    &["server_heartbeat"],
];

/// Saves web UI changes to `/data/config.json` in the add-on shape that start-up reads (#731)
pub struct WebConfigStore {
    persistence: ConfigPersistence,
    /// The config of this run: the base when the stored file cannot be used
    running: AppConfig,
}

impl WebConfigStore {
    #[must_use]
    pub fn new(persistence: ConfigPersistence, running: AppConfig) -> Self {
        Self {
            persistence,
            running,
        }
    }

    /// Map `changes` (web API shape) onto the stored config and save it in the add-on shape
    ///
    /// # Errors
    /// When the result is not a valid config or cannot be written
    pub fn save(&self, changes: &serde_json::Value) -> Result<Vec<String>> {
        let stored = if self.persistence.exists() {
            match self.persistence.load_over(&self.running) {
                Ok((stored, _)) => stored,
                Err(e) => {
                    // Never written over in another shape: kept aside, then saved afresh
                    let backup = self.persistence.back_up("bad", false)?;
                    warn!(
                        "Web UI config unusable ({e:#}); kept as {} and saved afresh from the running config",
                        backup.display()
                    );
                    self.running.clone()
                }
            }
        } else {
            self.running.clone()
        };
        // The web API never writes connection settings or credentials (findings 34, 37); its
        // filter drops them already, and they are taken out here once more
        let mut changes = changes.clone();
        let mut refused = Vec::new();
        for path in WEB_NEVER_WRITES {
            let (last, parent) = path.split_last().unwrap_or((&"", &[]));
            if let Some(fields) = parent
                .iter()
                .try_fold(&mut changes, |v, key| v.get_mut(key))
                .and_then(serde_json::Value::as_object_mut)
                && fields.remove(*last).is_some()
            {
                refused.push(path.join("."));
            }
        }
        let mut app = serde_json::to_value(&stored)?;
        let mapped = web_shape::apply(&mut app, &changes);
        let config: AppConfig =
            serde_json::from_value(app).context("Web change does not fit the stored config")?;
        self.persistence.save(&config, "web_ui")?;
        Ok(refused
            .into_iter()
            .chain(mapped.unknown)
            .chain(mapped.not_stored)
            .collect())
    }
}

impl fluxion_web::ConfigStore for WebConfigStore {
    fn save_changes(&self, changes: &serde_json::Value) -> Result<Vec<String>, String> {
        self.save(changes).map_err(|e| format!("{e:#}"))
    }
}

/// Load configuration with fallback logic
///
/// 1. The add-on options (`/data/options.json`; `config.toml`, `config.json` or defaults in
///    development) are the base
/// 2. The web UI config (`/data/config.json`) over them; keys it lacks keep the base value. A file
///    of the web API shape (or a mix) is migrated; one that cannot be used is kept aside as
///    `config.json.bad-<ts>` and written afresh (#731)
///
/// # Errors
/// Returns error if configuration is invalid
pub fn load_config_with_fallback() -> Result<AppConfig> {
    let persistence = ConfigPersistence::default_production();
    let base = AppConfig::load();

    if persistence.exists() {
        let merge_base = match &base {
            Ok(base) => base.clone(),
            Err(e) => {
                warn!("Add-on options unusable ({e:#}); the web UI config goes over the defaults");
                AppConfig::default()
            }
        };
        if let Some(config) = load_persisted(&persistence, Path::new(HA_OPTIONS_PATH), &merge_base)
        {
            return config;
        }
    }

    let config = base?;

    // Save to persistent storage for future web UI edits
    if !persistence.exists() {
        info!("💾 Creating initial web UI config from loaded configuration");
        if let Err(e) = persistence.save(&config, "initial") {
            warn!("Failed to save initial web UI config: {e}");
        }
    }

    Ok(config)
}

/// The web UI config of `persistence` over `base`, with the add-on options of `options_path` over
/// it (`None` when it cannot be used: it is then moved aside as `config.json.bad-<ts>`). A
/// migrated file is written again in the add-on shape (the original is kept as
/// `config.json.migrated-<ts>`). A changed `battery_extras_dropped` is saved back too: a restart
/// without the add-on options then still treats that inverter's SOC as an estimate.
fn load_persisted(
    persistence: &ConfigPersistence,
    options_path: &Path,
    base: &AppConfig,
) -> Option<Result<AppConfig>> {
    let loaded = persistence.load_over(base).and_then(|(stored, rewrite)| {
        let config = with_addon_options(stored.clone(), options_path)?;
        Ok((stored, rewrite, config))
    });
    let (mut saved, rewrite, config) = match loaded {
        Ok(loaded) => loaded,
        Err(e) => {
            match persistence.back_up("bad", false) {
                Ok(backup) => warn!(
                    "Web UI config unusable ({e:#}); kept as {}, starting from the add-on options and saving afresh",
                    backup.display()
                ),
                Err(backup_error) => warn!(
                    "Web UI config unusable ({e:#}) and not moved aside ({backup_error}); starting from the add-on options"
                ),
            }
            return None;
        }
    };
    info!("✅ Loaded configuration from web UI persistent storage");
    let mut changed = false;
    for inverter in &mut saved.inverters {
        // Also while the pair's valid settings exist only in the add-on options: the saved
        // config alone (a start without them) does not stand for the pair
        let dropped = config
            .inverters
            .iter()
            .rev()
            .find(|c| c.id.trim() == inverter.id.trim())
            .is_some_and(|c| {
                c.battery_extras_dropped
                    || (!c.battery_extra_prefixes.is_empty()
                        && (c.battery_extra_prefixes != inverter.battery_extra_prefixes
                            || c.battery_extra_capacities_kwh
                                != inverter.battery_extra_capacities_kwh))
            });
        if inverter.battery_extras_dropped != dropped {
            inverter.battery_extras_dropped = dropped;
            changed = true;
        }
    }
    if rewrite {
        match persistence.back_up("migrated", true) {
            Ok(backup) => info!(
                "💾 Web UI config migrated to the current layout (original kept as {})",
                backup.display()
            ),
            Err(e) => warn!("Web UI config original not kept before the migration: {e}"),
        }
    }
    if (changed || rewrite)
        && let Err(e) = persistence.save(
            &saved,
            if rewrite {
                "migration"
            } else {
                "battery_extras_dropped"
            },
        )
    {
        warn!("Failed to save the web UI config: {e}");
    }
    Some(Ok(config))
}

/// A web-UI-saved configuration with the add-on-only options of `options_path` laid over it.
/// Invalid `battery_extra_*` are dropped with a WARN rather than stop the add-on (PR #647 N5).
pub fn with_addon_options(mut config: AppConfig, options_path: &Path) -> Result<AppConfig> {
    overlay_addon_options_file(&mut config, options_path);
    config.drop_invalid_battery_extras();
    config.validate()?;
    Ok(config)
}

/// The add-on options written by the HA Supervisor
pub const HA_OPTIONS_PATH: &str = "/data/options.json";

/// Add-on options that only the add-on UI sets (the web UI has no field for them). On an existing
/// install `/data/config.json` wins over `options.json`, so without this overlay a change of
/// these in the add-on UI would never apply (H33, H34, H35, H37, EEPROM HOLD routing, peak export
/// floor, direct VPP). Each entry is the key's path from the root of the options.
pub const ADDON_ONLY_OPTIONS: &[&[&str]] = &[
    &["control", "battery_wear_cost_czk_per_kwh"],
    &["control", "battery_efficiency"],
    &["solar_forecast", "pv_forecast_correction_enabled"],
    &["solar_forecast", "provider"],
    &["pricing", "ote_fallback_enabled"],
    &["pricing", "price_alert_notification"],
    &["pricing", "tomorrow_prices_check_time"],
    &["control", "mode_control_enabled"],
    &["control", "hold_pv_to_battery"],
    &["strategies", "winter_reserve", "export_floor_until_cheap"],
    &["strategies", "winter_reserve", "low_tariff_fill_months"],
    &[
        "strategies",
        "winter_reserve",
        "direction_reversal_cost_czk",
    ],
    &[
        "strategies",
        "winter_reserve",
        "export_window_continuity_pct",
    ],
    &["strategies", "winter_reserve", "export_selection"],
    &["strategies", "winter_reserve", "daily_export_hours"],
    &["control", "vpp_direct_enabled"],
    &["control", "main_breaker_a"],
];

/// Per-inverter add-on-only options (brief H36, pair SOC), applied to the inverter of
/// `config.json` with the same `id` as the add-on option's inverter, with the value a missing key
/// stands for (the Supervisor drops an empty `str?` or list)
pub const ADDON_ONLY_INVERTER_OPTIONS: &[(&str, EmptyAs)] = &[
    ("control_entity_prefix", EmptyAs::String),
    ("battery_extra_prefixes", EmptyAs::List),
    ("battery_extra_capacities_kwh", EmptyAs::List),
];

/// The value of a per-inverter add-on option the Supervisor dropped because it was empty
#[derive(Debug, Clone, Copy)]
pub enum EmptyAs {
    String,
    List,
}

impl EmptyAs {
    fn value(self) -> serde_json::Value {
        match self {
            EmptyAs::String => serde_json::Value::String(String::new()),
            EmptyAs::List => serde_json::Value::Array(Vec::new()),
        }
    }

    /// The add-on option sets something: a non-blank string or a non-empty list
    fn is_set(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Array(items) => !items.is_empty(),
            _ => false,
        }
    }
}

fn inverter_option_names() -> String {
    ADDON_ONLY_INVERTER_OPTIONS
        .iter()
        .map(|(key, _)| *key)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Apply the add-on-only options of `path` (HA `options.json`) over `config`; a missing or
/// unreadable file changes nothing
pub fn overlay_addon_options_file(config: &mut AppConfig, path: &Path) {
    let options = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            warn!("Add-on options {} unreadable: {e}", path.display());
            return;
        }
    };
    match serde_json::from_str::<serde_json::Value>(&options) {
        Ok(options) => {
            overlay_addon_options(config, &options);
        }
        Err(e) => warn!("Add-on options {} invalid: {e}", path.display()),
    }
}

/// Set each of [`ADDON_ONLY_OPTIONS`] present in `options` on `config`; returns the keys that
/// changed. Other keys keep the precedence of `config.json`.
pub fn overlay_addon_options(config: &mut AppConfig, options: &serde_json::Value) -> Vec<String> {
    let mut current = match serde_json::to_value(&*config) {
        Ok(value) => value,
        Err(e) => {
            warn!("Add-on options not applied: {e}");
            return Vec::new();
        }
    };
    let mut changed = Vec::new();
    for path in ADDON_ONLY_OPTIONS {
        let Some(value) = path.iter().try_fold(options, |v, key| v.get(key)) else {
            continue;
        };
        let Some(slot) = path.iter().try_fold(&mut current, |v, key| v.get_mut(key)) else {
            continue;
        };
        if slot != value {
            *slot = value.clone();
            changed.push(path.join("."));
        }
    }
    for warning in overlay_inverter_options(&mut current, options, &mut changed) {
        warn!("⚠️ {warning}");
    }
    if changed.is_empty() {
        return changed;
    }
    match serde_json::from_value::<AppConfig>(current) {
        Ok(updated) => {
            info!(
                "⚙️ Add-on options applied over the web UI config: {}",
                changed.join(", ")
            );
            *config = updated;
            changed
        }
        Err(e) => {
            warn!("Add-on options not applied ({}): {e}", changed.join(", "));
            Vec::new()
        }
    }
}

/// Set each of [`ADDON_ONLY_INVERTER_OPTIONS`] of the add-on's inverters on the `config` inverter
/// with the same `id`. A key missing from a matched add-on inverter resets to `""` or `[]`: the
/// Supervisor drops empty `str?` keys and lists, so that is how clearing it in the add-on UI arrives.
/// An add-on inverter without a match in `config.json` is left alone; when it sets a non-empty
/// key, the returned warnings name it and the ids that `config.json` has.
fn overlay_inverter_options(
    current: &mut serde_json::Value,
    options: &serde_json::Value,
    changed: &mut Vec<String>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let Some(option_inverters) = options.get("inverters").and_then(|v| v.as_array()) else {
        return warnings;
    };
    let Some(inverters) = current.get_mut("inverters").and_then(|v| v.as_array_mut()) else {
        return warnings;
    };
    for option_inverter in option_inverters {
        let Some(id) = option_inverter.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let config_ids: Vec<String> = inverters
            .iter()
            .filter_map(|inv| inv.get("id").and_then(|v| v.as_str()).map(str::to_owned))
            .collect();
        // The last entry with this id, compared trimmed: the control map takes the last one too,
        // so both consumers agree when ids repeat (scan #15)
        let Some(inverter) = inverters
            .iter_mut()
            .rev()
            .find(|inv| {
                inv.get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .is_some_and(|config_id| config_id == id.trim())
            })
            .and_then(|inv| inv.as_object_mut())
        else {
            // Only an add-on inverter that sets one of the keys (non-empty) has something that
            // is not applied; one without them is the usual add-on default and stays quiet
            let sets_a_key = ADDON_ONLY_INVERTER_OPTIONS
                .iter()
                .any(|(key, _)| option_inverter.get(*key).is_some_and(EmptyAs::is_set));
            if !sets_a_key {
                continue;
            }
            warnings.push(format!(
                "Add-on inverter '{}' has no match in the web UI config (inverter ids there: {}); its {} not applied",
                id,
                config_ids.join(", "),
                inverter_option_names()
            ));
            continue;
        };
        // The add-on options set this inverter's extras afresh: validated again after the overlay
        if inverter
            .remove("battery_extras_dropped")
            .is_some_and(|v| v == serde_json::Value::Bool(true))
        {
            changed.push(format!("inverters[{id}].battery_extras_dropped"));
        }
        for (key, empty) in ADDON_ONLY_INVERTER_OPTIONS {
            let value = option_inverter
                .get(*key)
                .cloned()
                .unwrap_or_else(|| empty.value());
            if inverter.get(*key) != Some(&value) {
                inverter.insert((*key).to_owned(), value);
                changed.push(format!("inverters[{id}].{key}"));
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_test_persistence() -> (ConfigPersistence, TempDir) {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("config.json");
        let persistence = ConfigPersistence::new(config_path);
        (persistence, temp_dir)
    }

    #[test]
    fn test_save_and_load() {
        let (persistence, _temp_dir) = create_test_persistence();
        let config = AppConfig::default();

        // Save
        persistence.save(&config, "test").unwrap();
        assert!(persistence.exists());

        // Load
        let loaded = persistence.load().unwrap();
        assert_eq!(loaded.metadata.modified_by, "test");
        assert_eq!(loaded.config.system.debug_mode, config.system.debug_mode);
    }

    /// H33/H34/H35: on an existing install the add-on UI's values of the add-on-only options
    /// apply over `/data/config.json`; other keys keep the precedence of `config.json`
    #[test]
    fn addon_only_options_override_the_web_ui_config() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.pricing.spot_price_entity = "sensor.from_web_ui".to_owned();
        saved.pricing.buy_price_entity = Some("sensor.buy_from_web_ui".to_owned());
        saved.strategies.winter_reserve.direction_reversal_cost_czk = 0.5;
        saved.strategies.winter_reserve.export_window_continuity_pct = 1.0;
        saved.strategies.winter_reserve.daily_export_hours = 3;
        saved.strategies.winter_reserve.mode_switch_min_benefit_czk = 1.5;
        saved.solar_forecast.provider = "forecast_solar".to_owned();
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "strategies": {"winter_reserve": {
                    "direction_reversal_cost_czk": 3.5,
                    "export_window_continuity_pct": 10.0,
                    "export_selection": "daily_top_n",
                    "daily_export_hours": 8,
                    "mode_switch_min_benefit_czk": 1.0
                }},
                "pricing": {
                    "spot_price_entity": "sensor.from_addon_ui",
                    "ote_fallback_enabled": false,
                    "price_alert_notification": false,
                    "tomorrow_prices_check_time": "15:10"
                },
                "control": {
                    "battery_wear_cost_czk_per_kwh": 0.42,
                    "battery_efficiency": 0.9,
                    "min_battery_soc": 55.0,
                    "hold_pv_to_battery": true
                },
                "solar_forecast": {
                    "pv_forecast_correction_enabled": false,
                    "provider": "open_meteo_solar_forecast,forecast_solar"
                }
            })
            .to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);

        assert!(!config.pricing.ote_fallback_enabled);
        assert!(!config.pricing.price_alert_notification);
        assert_eq!(config.pricing.tomorrow_prices_check_time, "15:10");
        assert!((config.control.battery_wear_cost_czk_per_kwh - 0.42).abs() < 1e-6);
        assert!((config.control.battery_efficiency - 0.9).abs() < 1e-6);
        assert!(config.control.hold_pv_to_battery);
        assert!(!config.solar_forecast.pv_forecast_correction_enabled);
        // The add-on provider list wins over the saved web UI value
        assert_eq!(
            config.solar_forecast.provider,
            "open_meteo_solar_forecast,forecast_solar"
        );
        assert!((config.strategies.winter_reserve.direction_reversal_cost_czk - 3.5).abs() < 1e-6);
        assert!(
            (config
                .strategies
                .winter_reserve
                .export_window_continuity_pct
                - 10.0)
                .abs()
                < 1e-6
        );
        assert_eq!(
            config.strategies.winter_reserve.export_selection,
            fluxion_core::ExportSelection::DailyTopN
        );
        assert_eq!(config.strategies.winter_reserve.daily_export_hours, 8);
        // Other keys: config.json still wins, also beside an add-on-only key of the same section
        assert!((config.strategies.winter_reserve.mode_switch_min_benefit_czk - 1.5).abs() < 1e-6);
        assert_eq!(config.pricing.spot_price_entity, "sensor.from_web_ui");
        assert_eq!(
            config.pricing.buy_price_entity.as_deref(),
            Some("sensor.buy_from_web_ui")
        );
        assert!((config.control.min_battery_soc - saved.control.min_battery_soc).abs() < 1e-6);
        config.validate().unwrap();
    }

    /// H37: `control.mode_control_enabled` from the add-on UI applies over `config.json`, both
    /// ways; options without the key keep the saved value
    #[test]
    fn addon_mode_control_enabled_overrides_the_web_ui_config() {
        let (persistence, dir) = create_test_persistence();
        let saved = AppConfig::default();
        assert!(saved.control.mode_control_enabled);
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({"control": {"mode_control_enabled": false}}).to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);
        assert!(!config.control.mode_control_enabled);
        config.validate().unwrap();

        let changed = overlay_addon_options(
            &mut config,
            &serde_json::json!({"control": {"mode_control_enabled": true}}),
        );
        assert_eq!(changed, vec!["control.mode_control_enabled".to_owned()]);
        assert!(config.control.mode_control_enabled);

        config.control.mode_control_enabled = false;
        assert!(overlay_addon_options(&mut config, &serde_json::json!({"control": {}})).is_empty());
        assert!(!config.control.mode_control_enabled);
    }

    /// `control.vpp_direct_enabled` from the add-on UI applies over `config.json`, both ways;
    /// options without the key keep the saved value (default on)
    #[test]
    fn addon_vpp_direct_enabled_overrides_the_web_ui_config() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        assert!(saved.control.vpp_direct_enabled);
        // A config.json saved with the option off
        saved.control.vpp_direct_enabled = false;
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({"control": {"vpp_direct_enabled": true}}).to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);
        assert!(config.control.vpp_direct_enabled);
        config.validate().unwrap();

        let changed = overlay_addon_options(
            &mut config,
            &serde_json::json!({"control": {"vpp_direct_enabled": false}}),
        );
        assert_eq!(changed, vec!["control.vpp_direct_enabled".to_owned()]);
        assert!(!config.control.vpp_direct_enabled);

        config.control.vpp_direct_enabled = true;
        assert!(overlay_addon_options(&mut config, &serde_json::json!({"control": {}})).is_empty());
        assert!(config.control.vpp_direct_enabled);
    }

    /// `control.main_breaker_a` from the add-on UI applies over `config.json`
    #[test]
    fn addon_main_breaker_overrides_the_web_ui_config() {
        let mut config = AppConfig::default();
        assert_eq!(config.control.main_breaker_a, None);
        overlay_addon_options(
            &mut config,
            &serde_json::json!({"control": {"main_breaker_a": 50}}),
        );
        assert_eq!(config.control.main_breaker_a, Some(50));
        let system: fluxion_core::SystemConfig = config.into();
        assert_eq!(system.control_config.main_breaker_a, Some(50));
    }

    /// H36: the add-on UI's `inverters[].control_entity_prefix` applies over `config.json`,
    /// matched by inverter id; other inverter keys keep the precedence of `config.json`
    #[test]
    fn addon_control_entity_prefix_overrides_the_web_ui_config() {
        let (persistence, dir) = create_test_persistence();
        let saved = AppConfig::default();
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;
        let id = config.inverters[0].id.clone();

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "inverters": [
                    {"id": id, "vendor": "solax", "entity_prefix": "from_addon",
                     "topology": "independent", "control_entity_prefix": "solax_inverter"},
                    {"id": "not_configured", "control_entity_prefix": "other"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);

        assert_eq!(config.inverters.len(), 1);
        assert_eq!(config.inverters[0].control_entity_prefix, "solax_inverter");
        assert_eq!(
            config.inverters[0].entity_prefix,
            saved.inverters[0].entity_prefix
        );
        config.validate().unwrap();
    }

    /// Review nit 1: the Supervisor drops an empty `str?` key, so a matched add-on inverter
    /// without `control_entity_prefix` clears the value a web UI save wrote into config.json
    #[test]
    fn addon_inverter_without_control_entity_prefix_clears_it() {
        let mut config = AppConfig::default();
        config.inverters[0].control_entity_prefix = "solax_inverter".to_owned();
        let id = config.inverters[0].id.clone();

        let changed = overlay_addon_options(
            &mut config,
            &serde_json::json!({"inverters": [
                {"id": id, "vendor": "solax", "entity_prefix": "solax", "topology": "independent"}
            ]}),
        );

        assert_eq!(
            changed,
            vec![format!("inverters[{id}].control_entity_prefix")]
        );
        assert_eq!(config.inverters[0].control_entity_prefix, "");
        assert_eq!(config.inverters[0].control_prefix_override(), None);
    }

    /// Review F1 of #647: the nested `strategies.winter_reserve.export_floor_until_cheap` and the
    /// per-inverter pair-SOC lists from the add-on UI apply over `config.json`
    #[test]
    fn addon_peak_export_and_pair_soc_options_override_the_web_ui_config() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;
        assert!(!config.strategies.winter_reserve.export_floor_until_cheap);
        let id = config.inverters[0].id.clone();

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "strategies": {"winter_reserve": {"export_floor_until_cheap": true}},
                "inverters": [
                    {"id": id, "vendor": "solax", "entity_prefix": "from_addon",
                     "topology": "independent",
                     "battery_extra_prefixes": ["solax_81"],
                     "battery_extra_capacities_kwh": [30.0]}
                ]
            })
            .to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);

        assert!(config.strategies.winter_reserve.export_floor_until_cheap);
        assert_eq!(config.inverters[0].battery_extra_prefixes, vec!["solax_81"]);
        assert_eq!(config.inverters[0].battery_extra_capacities_kwh, vec![30.0]);
        // Other inverter keys: config.json still wins
        assert_eq!(
            config.inverters[0].entity_prefix,
            saved.inverters[0].entity_prefix
        );
        config.validate().unwrap();

        // Cleared in the add-on UI: the Supervisor drops the lists, and they clear here too
        let changed =
            overlay_addon_options(&mut config, &serde_json::json!({"inverters": [{"id": id}]}));
        assert!(changed.contains(&format!("inverters[{id}].battery_extra_prefixes")));
        assert!(config.inverters[0].battery_extra_prefixes.is_empty());
        assert!(config.inverters[0].battery_extra_capacities_kwh.is_empty());
        // A missing nested key leaves the saved value alone
        assert!(config.strategies.winter_reserve.export_floor_until_cheap);
    }

    /// The low-tariff fill months default to none, round-trip through the saved config and are
    /// set by the add-on options over it
    #[test]
    fn low_tariff_fill_months_round_trip_and_follow_the_addon_options() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        assert!(
            saved
                .strategies
                .winter_reserve
                .low_tariff_fill_months
                .is_empty()
        );
        saved.strategies.winter_reserve.low_tariff_fill_months = vec![1, 2, 12];
        persistence.save(&saved, "web_ui").unwrap();
        let mut config = persistence.load().unwrap().config;
        assert_eq!(
            config.strategies.winter_reserve.low_tariff_fill_months,
            vec![1, 2, 12]
        );

        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "strategies": {"winter_reserve": {"low_tariff_fill_months": [6]}}
            })
            .to_string(),
        )
        .unwrap();
        overlay_addon_options_file(&mut config, &options);
        assert_eq!(
            config.strategies.winter_reserve.low_tariff_fill_months,
            vec![6]
        );
    }

    /// PR #647 N5 / R3-4: on an install with a web-UI config, add-on options with invalid
    /// extras (lengths differ) load: the extras are dropped with one WARN, the rest applies
    #[test]
    fn addon_options_with_invalid_battery_extras_start_without_them() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        persistence.save(&saved, "web_ui").unwrap();
        let config = persistence.load().unwrap().config;
        let id = config.inverters[0].id.clone();
        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "strategies": {"winter_reserve": {"export_floor_until_cheap": true}},
                "inverters": [
                    {"id": id, "battery_extra_prefixes": ["solax_81"],
                     "battery_extra_capacities_kwh": []}
                ]
            })
            .to_string(),
        )
        .unwrap();

        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = Some(with_addon_options(config, &options));
        });
        let config = loaded.unwrap().expect("the add-on starts");
        assert!(config.inverters[0].battery_extra_prefixes.is_empty());
        assert!(config.strategies.winter_reserve.export_floor_until_cheap);
        assert_eq!(
            logs.matches("ignored, the SOC is the inverter's own")
                .count(),
            1,
            "{logs}"
        );
    }

    /// Startup with a saved web UI config and invalid add-on extras: the flag is saved, so a
    /// second start without the add-on options still treats the SOC as an estimate
    #[test]
    fn startup_saves_the_dropped_battery_extras_flag() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        persistence.save(&saved, "web_ui").unwrap();
        let id = saved.inverters[0].id.clone();
        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "inverters": [
                    {"id": id, "battery_extra_prefixes": ["solax_81", "solax_81"],
                     "battery_extra_capacities_kwh": [10.0, 20.0]}
                ]
            })
            .to_string(),
        )
        .unwrap();

        let first = load_persisted(&persistence, &options, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(first.inverters[0].battery_extras_dropped);
        let missing = dir.path().join("no-options.json");
        let second = load_persisted(&persistence, &missing, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(second.inverters[0].battery_extras_dropped);

        // Corrected in the add-on options: the pair runs on them, but the saved config alone still
        // does not stand for the pair, so a start without the options keeps the estimate
        fs::write(
            &options,
            serde_json::json!({
                "inverters": [
                    {"id": id, "battery_extra_prefixes": ["solax_81"],
                     "battery_extra_capacities_kwh": [30.0]}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let fixed = load_persisted(&persistence, &options, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(!fixed.inverters[0].battery_extras_dropped);
        let third = load_persisted(&persistence, &missing, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(third.inverters[0].battery_extras_dropped);
    }

    /// The saved config holds older valid extras, the add-on options corrected ones: a start
    /// without the add-on options does not trust the older weights
    #[test]
    fn older_valid_extras_in_the_saved_config_do_not_clear_the_flag() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        saved.inverters[0].battery_extra_prefixes = vec!["solax_81".to_owned()];
        saved.inverters[0].battery_extra_capacities_kwh = vec![20.0];
        persistence.save(&saved, "web_ui").unwrap();
        let id = saved.inverters[0].id.clone();
        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "inverters": [
                    {"id": id, "battery_extra_prefixes": ["solax_81"],
                     "battery_extra_capacities_kwh": [30.0]}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let corrected = load_persisted(&persistence, &options, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(!corrected.inverters[0].battery_extras_dropped);
        assert_eq!(
            corrected.inverters[0].battery_extra_capacities_kwh,
            vec![30.0]
        );

        let missing = dir.path().join("no-options.json");
        let without = load_persisted(&persistence, &missing, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!(without.inverters[0].battery_extras_dropped);
    }

    /// Dropped invalid extras survive a restart from the saved web UI config without add-on
    /// options (the SOC stays an estimate); add-on options that set the inverter's extras again
    /// decide afresh
    #[test]
    fn dropped_battery_extras_flag_survives_a_reload_until_the_extras_are_set_again() {
        let (persistence, dir) = create_test_persistence();
        let mut saved = AppConfig::default();
        saved.control.battery_capacity_kwh = 80.0;
        saved.inverters[0].battery_extra_prefixes = vec!["solax_81".to_owned()];
        saved.inverters[0].battery_extra_capacities_kwh = vec![];
        saved.drop_invalid_battery_extras();
        assert!(saved.inverters[0].battery_extras_dropped);
        persistence.save(&saved, "initial").unwrap();

        let missing = dir.path().join("no-options.json");
        let reloaded = with_addon_options(persistence.load().unwrap().config, &missing).unwrap();
        assert!(reloaded.inverters[0].battery_extras_dropped);

        let id = reloaded.inverters[0].id.clone();
        let options = dir.path().join("options.json");
        fs::write(
            &options,
            serde_json::json!({
                "inverters": [
                    {"id": id, "battery_extra_prefixes": ["solax_81"],
                     "battery_extra_capacities_kwh": [30.0]}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let fixed = with_addon_options(reloaded.clone(), &options).unwrap();
        assert!(!fixed.inverters[0].battery_extras_dropped);
        // Removed in the add-on UI (the Supervisor drops the empty lists): no pair, no estimate
        fs::write(
            &options,
            serde_json::json!({"inverters": [{"id": id}]}).to_string(),
        )
        .unwrap();
        let removed = with_addon_options(reloaded, &options).unwrap();
        assert!(!removed.inverters[0].battery_extras_dropped);
        assert!(removed.inverters[0].battery_extra_prefixes.is_empty());
    }

    /// Scan #15: two inverters with one id (the second written with a space): the add-on overlay
    /// and the control map both use the last entry, and startup validation logs and carries on
    #[test]
    fn duplicate_inverter_ids_overlay_and_control_map_pick_the_same_entry() {
        let mut config = AppConfig::default();
        config.inverters[0].control_entity_prefix = "solax_first".to_owned();
        let mut second = config.inverters[0].clone();
        second.id = format!(" {}", second.id);
        second.control_entity_prefix = "solax_second".to_owned();
        config.inverters.push(second);
        let id = config.inverters[0].id.clone();
        let options = serde_json::json!({
            "inverters": [{"id": id, "control_entity_prefix": "solax_addon"}]
        });

        let mut overlaid = config.clone();
        overlay_addon_options(&mut overlaid, &options);

        assert_eq!(overlaid.inverters[0].control_entity_prefix, "solax_first");
        assert_eq!(overlaid.inverters[1].control_entity_prefix, "solax_addon");
        assert_eq!(overlaid.control_prefixes().resolve(&id), "solax_addon");
    }

    /// Scan #15: startup with duplicate ids logs the id and still starts
    #[test]
    fn duplicate_inverter_ids_do_not_stop_startup() {
        let dir = TempDir::new().unwrap();
        let options = dir.path().join("options.json");
        fs::write(&options, "{}").unwrap();
        let mut config = AppConfig::default();
        let mut second = config.inverters[0].clone();
        second.id = config.inverters[0].id.clone();
        config.inverters.push(second);
        let id = config.inverters[0].id.clone();

        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = Some(with_addon_options(config, &options));
        });

        assert!(loaded.unwrap().is_ok());
        assert!(
            logs.contains(&format!(
                "Inverter id \"{id}\" is used by more than one inverter"
            )),
            "{logs}"
        );
    }

    /// Review nit 2: an add-on inverter whose id is not in config.json changes nothing
    #[test]
    fn addon_inverter_without_a_match_changes_nothing() {
        let mut config = AppConfig::default();
        config.inverters[0].control_entity_prefix = "solax_inverter".to_owned();
        let before = serde_json::to_value(&config).unwrap();

        let options =
            serde_json::json!({"inverters": [{"id": "renamed", "control_entity_prefix": "x"}]});
        let mut current = before.clone();
        let mut changed = Vec::new();
        let warnings = overlay_inverter_options(&mut current, &options, &mut changed);
        assert_eq!(
            warnings,
            vec![format!(
                "Add-on inverter 'renamed' has no match in the web UI config (inverter ids there: {}); its {} not applied",
                config.inverters[0].id,
                inverter_option_names()
            )]
        );
        assert!(changed.is_empty());
        assert_eq!(current, before);

        assert!(overlay_addon_options(&mut config, &options).is_empty());
        assert_eq!(serde_json::to_value(&config).unwrap(), before);

        // H36 review: an unmatched add-on inverter without the key, or with it empty, has
        // nothing to apply and does not warn
        for options in [
            serde_json::json!({"inverters": [{"id": "renamed"}]}),
            serde_json::json!({"inverters": [{"id": "renamed", "control_entity_prefix": " "}]}),
        ] {
            let mut current = before.clone();
            let mut changed = Vec::new();
            assert!(overlay_inverter_options(&mut current, &options, &mut changed).is_empty());
            assert!(changed.is_empty());
            assert_eq!(current, before);
        }
    }

    #[test]
    fn missing_or_invalid_addon_options_change_nothing() {
        let (_, dir) = create_test_persistence();
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).unwrap();

        overlay_addon_options_file(&mut config, &dir.path().join("absent.json"));
        let garbage = dir.path().join("options.json");
        fs::write(&garbage, "{not json").unwrap();
        overlay_addon_options_file(&mut config, &garbage);
        // Keys absent from the options keep the config value; a wrong type is not applied
        let changed = overlay_addon_options(
            &mut config,
            &serde_json::json!({"pricing": {"ote_fallback_enabled": "maybe"}}),
        );
        assert!(changed.is_empty());
        assert_eq!(serde_json::to_value(&config).unwrap(), before);
    }

    // ---- #731: web UI config shapes, migration and the web save round trip ----

    /// The add-on options of the #731 tests: values that differ from the code defaults
    fn options_base() -> AppConfig {
        let mut base = AppConfig::default();
        base.pricing.fixed_buy_prices = vec![3.3; 24];
        base.pricing.fixed_sell_prices = vec![1.1; 24];
        base.pricing.spot_buy_fee = 0.7;
        base.control.min_battery_soc = 25.0;
        base
    }

    /// Write `config` as the stored file's `config` object
    fn write_stored(persistence: &ConfigPersistence, config: &serde_json::Value) {
        fs::write(
            &persistence.config_path,
            serde_json::json!({"config": config, "metadata": {"last_modified": "2026-01-01T00:00:00Z", "modified_by": "web_ui", "version": "1.0.0"}})
                .to_string(),
        )
        .unwrap();
    }

    /// The stored file parses strictly in the add-on shape (what 0.2.82 start-up required)
    fn strict(persistence: &ConfigPersistence) -> Result<PersistedConfig> {
        Ok(serde_json::from_str(&fs::read_to_string(
            &persistence.config_path,
        )?)?)
    }

    /// Files next to the stored config whose name starts with `config.json.<tag>`
    fn backups(dir: &TempDir, tag: &str) -> usize {
        fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("config.json.{tag}"))
            })
            .count()
    }

    /// The ECS shape of `config`, as the web API holds and (before 0.2.72) saved it
    fn ecs(config: &AppConfig) -> serde_json::Value {
        serde_json::to_value(fluxion_core::SystemConfig::from(config.clone())).unwrap()
    }

    /// An older add-on-shape file lacking keys: the missing keys come from the add-on options (not
    /// the code defaults), the stored ones are kept, and the file is written again complete
    #[test]
    fn older_stored_file_takes_missing_keys_from_the_addon_options() {
        let (persistence, dir) = create_test_persistence();
        let mut stored = AppConfig::default();
        stored.control.max_battery_soc = 88.0;
        stored.pricing.spot_sell_fee = 0.3;
        let mut old = serde_json::to_value(&stored).unwrap();
        let pricing = old["pricing"].as_object_mut().unwrap();
        pricing.remove("fixed_buy_prices");
        pricing.remove("spot_buy_fee");
        old["control"]
            .as_object_mut()
            .unwrap()
            .remove("min_battery_soc");
        write_stored(&persistence, &old);
        let err = strict(&persistence).unwrap_err();
        assert!(format!("{err:#}").contains("missing field"), "{err:#}");

        let missing = dir.path().join("no-options.json");
        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = load_persisted(&persistence, &missing, &options_base());
        });
        let config = loaded.unwrap().unwrap();
        assert_eq!(config.pricing.fixed_buy_prices, vec![3.3; 24]);
        assert!((config.pricing.spot_buy_fee - 0.7).abs() < 1e-6);
        assert!((config.control.min_battery_soc - 25.0).abs() < 1e-6);
        assert!((config.control.max_battery_soc - 88.0).abs() < 1e-6);
        assert!((config.pricing.spot_sell_fee - 0.3).abs() < 1e-6);
        assert!(logs.contains("pricing.fixed_buy_prices"), "{logs}");
        assert!(logs.contains("control.min_battery_soc"), "{logs}");
        assert!(!logs.contains("Failed to load web UI config"), "{logs}");

        // Written again in the add-on shape, the original kept; the next start is clean
        let rewritten = strict(&persistence).unwrap().config;
        assert_eq!(rewritten.pricing.fixed_buy_prices, vec![3.3; 24]);
        assert_eq!(backups(&dir, "migrated"), 1);
        let again = load_persisted(&persistence, &missing, &options_base())
            .unwrap()
            .unwrap();
        assert!((again.control.max_battery_soc - 88.0).abs() < 1e-6);
        assert_eq!(
            backups(&dir, "migrated"),
            1,
            "a clean file was migrated again"
        );
    }

    /// The owner's file (#731): a web save before 0.2.72 wrote the whole ECS shape, and 0.2.72+
    /// saves merged into it. 0.2.82 refused it (`missing field fixed_buy_prices`); now it migrates
    /// with every value it holds.
    #[test]
    fn web_api_shaped_file_migrates_without_losing_values() {
        let (persistence, dir) = create_test_persistence();
        // One independent inverter, as on the owner's site: the error 0.2.82 logged
        write_stored(&persistence, &ecs(&AppConfig::default()));
        let err = strict(&persistence).unwrap_err();
        assert!(
            format!("{err:#}").contains("missing field `fixed_buy_prices`"),
            "{err:#}"
        );

        let mut site = AppConfig::default();
        site.inverters[0].topology = "master".to_owned();
        site.inverters[0].slaves = Some(vec!["slave_inv".to_owned()]);
        let mut slave = site.inverters[0].clone();
        slave.id = "slave_inv".to_owned();
        slave.entity_prefix = "solax_2".to_owned();
        slave.topology = "slave".to_owned();
        slave.slaves = None;
        slave.master = Some(site.inverters[0].id.clone());
        site.inverters.push(slave);
        site.pricing.fixed_buy_prices = vec![4.2; 24];
        // The web UI form: fees, evening target and SOC limits edited, saved as the ECS shape
        let mut saved = ecs(&site);
        saved["pricing"]["spot_buy_fee_czk"] = serde_json::json!(0.95);
        saved["pricing"]["spot_sell_fee_czk"] = serde_json::json!(0.15);
        saved["control"]["evening_target_soc"] = serde_json::json!(77.0);
        saved["control"]["min_battery_soc"] = serde_json::json!(33.0);
        saved["system"]["debug_mode"] = serde_json::json!(false);
        write_stored(&persistence, &saved);
        assert!(strict(&persistence).is_err());

        let missing = dir.path().join("no-options.json");
        let config = load_persisted(&persistence, &missing, &options_base())
            .unwrap()
            .unwrap();
        assert!((config.pricing.spot_buy_fee - 0.95).abs() < 1e-6);
        assert!((config.pricing.spot_sell_fee - 0.15).abs() < 1e-6);
        assert!((config.strategies.winter_adaptive.daily_charging_target_soc - 77.0).abs() < 1e-6);
        assert!((config.control.min_battery_soc - 33.0).abs() < 1e-6);
        assert!(!config.system.debug_mode);
        assert_eq!(config.pricing.fixed_buy_prices, vec![4.2; 24]);
        assert_eq!(config.inverters.len(), 2);
        assert_eq!(config.inverters[0].topology, "master");
        assert_eq!(
            config.inverters[0].slaves,
            Some(vec!["slave_inv".to_owned()])
        );
        assert_eq!(config.inverters[1].topology, "slave");
        assert_eq!(
            config.inverters[1].master.as_deref(),
            Some(site.inverters[0].id.as_str())
        );
        assert_eq!(config.inverters[1].entity_prefix, "solax_2");
        // The running ECS config is what the web UI showed
        let shown = ecs(&config);
        let shown_f64 = |section: &str, key: &str| shown[section][key].as_f64().unwrap();
        assert!((shown_f64("pricing", "spot_buy_fee_czk") - 0.95).abs() < 1e-6);
        assert!((shown_f64("control", "evening_target_soc") - 77.0).abs() < 1e-6);
        assert_eq!(shown["inverters"], saved["inverters"]);
        assert!(
            strict(&persistence).is_ok(),
            "not written in the add-on shape"
        );
        assert_eq!(backups(&dir, "migrated"), 1);
    }

    /// A mixed file: the add-on shape with the whole ECS config merged in by a 0.2.72+ web save.
    /// The ECS keys came from the later save, so they win.
    #[test]
    fn mixed_shape_file_takes_the_web_values() {
        let (persistence, dir) = create_test_persistence();
        let site = AppConfig::default();
        let mut mixed = serde_json::to_value(&site).unwrap();
        let mut web = ecs(&site);
        web["pricing"]["spot_buy_fee_czk"] = serde_json::json!(1.25);
        web["control"]["max_battery_soc"] = serde_json::json!(91.0);
        fluxion_merge(&mut mixed, web);
        write_stored(&persistence, &mixed);
        assert!(
            strict(&persistence).is_err(),
            "0.2.82 accepted the mixed file"
        );

        let missing = dir.path().join("no-options.json");
        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = load_persisted(&persistence, &missing, &options_base());
        });
        let config = loaded.unwrap().unwrap();
        assert!((config.pricing.spot_buy_fee - 1.25).abs() < 1e-6);
        assert!((config.control.max_battery_soc - 91.0).abs() < 1e-6);
        assert!(logs.contains("pricing.spot_buy_fee_czk"), "{logs}");
        assert!(strict(&persistence).is_ok());
        assert_eq!(backups(&dir, "migrated"), 1);
    }

    /// `merge_json` of the web API (objects merged, everything else replaced)
    fn fluxion_merge(target: &mut serde_json::Value, source: serde_json::Value) {
        match (target, source) {
            (serde_json::Value::Object(t), serde_json::Value::Object(s)) => {
                for (k, v) in s {
                    fluxion_merge(t.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
            (t, s) => *t = s,
        }
    }

    /// A file that cannot be used (a value of the wrong type) is moved aside, and start-up goes on
    /// from the add-on options
    #[test]
    fn unusable_file_is_kept_aside() {
        let (persistence, dir) = create_test_persistence();
        let mut bad = serde_json::to_value(AppConfig::default()).unwrap();
        bad["control"]["min_battery_soc"] = serde_json::json!("ten");
        write_stored(&persistence, &bad);
        let missing = dir.path().join("no-options.json");
        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = Some(load_persisted(&persistence, &missing, &options_base()));
        });
        assert!(loaded.unwrap().is_none());
        assert!(!persistence.exists());
        assert_eq!(backups(&dir, "bad"), 1);
        assert!(logs.contains("Web UI config unusable"), "{logs}");

        fs::write(&persistence.config_path, "not json").unwrap();
        assert!(load_persisted(&persistence, &missing, &options_base()).is_none());
        assert_eq!(backups(&dir, "bad"), 2);
    }

    /// The web UI save path (#731): a change in the ECS shape is saved in the add-on shape, and
    /// after a restart it is in effect; keys the stored file has are kept
    #[test]
    fn web_save_then_restart_keeps_the_change() {
        let (persistence, dir) = create_test_persistence();
        let mut site = options_base();
        site.control.battery_capacity_kwh = 42.0;
        persistence.save(&site, "initial").unwrap();
        let store = WebConfigStore::new(
            ConfigPersistence::new(persistence.config_path.clone()),
            site.clone(),
        );
        let unsaved = store
            .save(&serde_json::json!({
                "pricing": {"spot_buy_fee_czk": 0.95, "fixed_buy_price_czk": 6.5},
                "control": {"evening_target_soc": 80.0, "min_battery_soc": 35.0,
                            "grid_export_fee_czk_per_kwh": 0.7},
                "system": {"display_timezone": "Europe/Prague"}
            }))
            .unwrap();
        assert_eq!(
            unsaved,
            vec!["control.grid_export_fee_czk_per_kwh".to_owned()]
        );
        let file = strict(&persistence).expect("saved in the add-on shape");
        assert_eq!(file.metadata.modified_by, "web_ui");
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&persistence.config_path).unwrap()).unwrap();
        assert!(raw["config"]["pricing"].get("spot_buy_fee_czk").is_none());

        // Restart
        let options = dir.path().join("options.json");
        fs::write(&options, "{}").unwrap();
        let mut loaded = None;
        let logs = crate::config::tests::captured_logs(|| {
            loaded = load_persisted(&persistence, &options, &AppConfig::default());
        });
        let config = loaded.unwrap().unwrap();
        assert!(!logs.contains("WARN"), "{logs}");
        assert!((config.pricing.spot_buy_fee - 0.95).abs() < 1e-6);
        assert_eq!(config.pricing.fixed_buy_prices, vec![6.5; 24]);
        assert!((config.strategies.winter_adaptive.daily_charging_target_soc - 80.0).abs() < 1e-6);
        assert!((config.control.min_battery_soc - 35.0).abs() < 1e-6);
        assert!((config.control.battery_capacity_kwh - 42.0).abs() < 1e-6);
        assert_eq!(
            config.system.display_timezone.as_deref(),
            Some("Europe/Prague")
        );
        assert_eq!(backups(&dir, ""), 0, "a clean file was backed up");

        // A second save keeps the first one's values
        store
            .save(&serde_json::json!({"control": {"max_battery_soc": 95.0}}))
            .unwrap();
        let config = load_persisted(&persistence, &options, &AppConfig::default())
            .unwrap()
            .unwrap();
        assert!((config.control.max_battery_soc - 95.0).abs() < 1e-6);
        assert!((config.pricing.spot_buy_fee - 0.95).abs() < 1e-6);
    }

    /// A web save over a file in the old ECS shape migrates it first, and one over a file that
    /// cannot be used keeps that file aside instead of writing over it
    #[test]
    fn web_save_never_writes_over_a_file_in_another_shape() {
        let (persistence, dir) = create_test_persistence();
        let mut site = options_base();
        site.control.max_battery_soc = 87.0;
        write_stored(&persistence, &ecs(&site));
        let store = WebConfigStore::new(
            ConfigPersistence::new(persistence.config_path.clone()),
            AppConfig::default(),
        );
        store
            .save(&serde_json::json!({"control": {"min_battery_soc": 40.0}}))
            .unwrap();
        let saved = strict(&persistence).unwrap().config;
        assert!((saved.control.min_battery_soc - 40.0).abs() < 1e-6);
        assert!(
            (saved.control.max_battery_soc - 87.0).abs() < 1e-6,
            "stored value lost"
        );

        let mut bad = serde_json::to_value(AppConfig::default()).unwrap();
        bad["control"]["min_battery_soc"] = serde_json::json!("ten");
        write_stored(&persistence, &bad);
        store
            .save(&serde_json::json!({"control": {"min_battery_soc": 41.0}}))
            .unwrap();
        assert_eq!(backups(&dir, "bad"), 1);
        let saved = strict(&persistence).unwrap().config;
        assert!((saved.control.min_battery_soc - 41.0).abs() < 1e-6);
    }

    /// The ECS keys without a place in the add-on shape are reported, never stored
    #[test]
    fn unmapped_web_keys_are_reported() {
        let mut app = serde_json::to_value(AppConfig::default()).unwrap();
        let before = app.clone();
        let mapped = web_shape::apply(
            &mut app,
            &serde_json::json!({
                "control": {"vpp_direct_path": "direct VPP", "evening_peak_start_hour": 18,
                            "grid_export_fee_czk_per_kwh": 0.5},
                "system": {"timezone": "Europe/Prague"},
                "bogus": {"x": 1}
            }),
        );
        assert_eq!(app, before);
        assert_eq!(mapped.unknown, vec!["bogus".to_owned()]);

        // The web save path never writes connection settings, whatever reaches it
        let (persistence, _dir) = create_test_persistence();
        let mut site = options_base();
        site.system.ha_token = Some("orig-token".to_owned());
        persistence.save(&site, "initial").unwrap();
        let store = WebConfigStore::new(
            ConfigPersistence::new(persistence.config_path.clone()),
            site,
        );
        let unsaved = store
            .save(&serde_json::json!({
                "system": {"ha_token": "evil", "ha_base_url": "http://evil", "debug_mode": false},
                "server_heartbeat": {"enabled": true}
            }))
            .unwrap();
        assert_eq!(unsaved.len(), 3, "{unsaved:?}");
        let saved = strict(&persistence).unwrap().config;
        assert_eq!(saved.system.ha_token.as_deref(), Some("orig-token"));
        assert_eq!(saved.system.ha_base_url, None);
        assert!(!saved.server_heartbeat.enabled);
        assert!(!saved.system.debug_mode);
        assert_eq!(
            mapped.not_stored,
            vec![
                "control.grid_export_fee_czk_per_kwh".to_owned(),
                "control.evening_peak_start_hour".to_owned(),
            ]
        );
    }
}
