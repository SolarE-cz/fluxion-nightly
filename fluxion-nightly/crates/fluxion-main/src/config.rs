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

mod persistence;
mod validation;
mod web_shape;

pub use persistence::{ConfigPersistence, WebConfigStore, load_config_with_fallback};
pub use validation::ValidationResult;

use anyhow::{Context, Result};
use bevy_ecs::prelude::*;
use fluxion_i18n::Language;
use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};

/// Main application configuration - FluxION MVP
#[derive(Resource, Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Inverter configurations (one or more)
    pub inverters: Vec<InverterConfig>,

    /// Pricing configuration
    pub pricing: PricingConfig,

    /// Control configuration
    pub control: ControlConfig,

    /// System configuration
    pub system: SystemConfig,

    /// Strategies configuration (seasonal and specialized strategies)
    #[serde(default)]
    pub strategies: StrategiesConfig,

    /// Consumption history configuration
    #[serde(default)]
    pub history: ConsumptionHistoryConfig,

    /// Solar forecast configuration
    #[serde(default, rename = "solar_forecast")]
    pub solar_forecast: SolarForecastConfig,

    /// Remote access configuration
    #[serde(default, rename = "remote_access")]
    pub remote_access: RemoteAccessConfig,

    /// Server heartbeat configuration
    #[serde(default, rename = "server_heartbeat")]
    pub server_heartbeat: ServerHeartbeatConfig,

    /// User levers (HA helpers) configuration
    #[serde(default)]
    pub levers: LeversConfig,

    /// Persistent notifications configuration
    #[serde(default)]
    pub notifications: NotificationsConfig,
}

/// Persistent notifications created by FluxION in Home Assistant
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsConfig {
    /// Create a notification with today's plan at 00:15 local. Default: false
    pub daily_plan: bool,
}

/// Legacy FluxION levers: FluxION creates and polls the FVE-Automatizace helpers
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LeversConfig {
    pub enabled: bool,
}

impl Default for LeversConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Configuration for a single inverter
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InverterConfig {
    /// Unique ID for this inverter
    pub id: String,

    /// Inverter type (enum defining supported inverter models)
    /// Accepts both "inverter_type" (config.toml) and "vendor" (HA addon options.json)
    #[serde(alias = "vendor")]
    pub inverter_type: fluxion_core::InverterType,

    /// Entity prefix in HA (e.g., "solax", "solax_<ip>")
    pub entity_prefix: String,

    /// Prefix of the control entities (`select.*`, `number.*`, `button.*`, `switch.*`, `time.*`)
    /// when the integration names them differently from the sensors (brief H36), e.g. sensors
    /// `sensor.solax_*` and controls `select.solax_inverter_*`. Empty = same as before.
    #[serde(default)]
    pub control_entity_prefix: String,

    /// Control topology: independent, master, slave
    pub topology: String,

    /// Slave inverter IDs (if topology = master)
    /// Accepts both "slaves" (config.toml) and "slave_ids" (HA addon options.json)
    #[serde(default, alias = "slave_ids")]
    pub slaves: Option<Vec<String>>,

    /// Master inverter ID (if topology = slave)
    /// Accepts both "master" (config.toml) and "master_id" (HA addon options.json)
    #[serde(alias = "master_id")]
    pub master: Option<String>,

    /// Read-only entity prefixes of parallel units whose PV power and solar energy are added to
    /// this inverter's PV (e.g. a SolaX parallel slave `solax_81`). Nothing is ever written to
    /// them, and battery, house-load and mode reads stay this inverter's own.
    #[serde(default)]
    pub pv_extra_prefixes: Vec<String>,

    /// Read-only entity prefixes of parallel units whose battery SOC is combined with this
    /// inverter's SOC, weighted by usable capacity. Empty = this inverter's SOC alone.
    #[serde(default)]
    pub battery_extra_prefixes: Vec<String>,

    /// Usable capacity (kWh) of each `battery_extra_prefixes` unit, same order and length
    #[serde(default)]
    pub battery_extra_capacities_kwh: Vec<f32>,

    /// Set when invalid `battery_extra_*` were dropped at load: the inverter's own SOC does not
    /// stand for the configured capacity, so it is treated as an estimate. Stored with the web UI
    /// config (the dropped settings are not), so a restart without the add-on options keeps it,
    /// even when that config holds older valid extras; decided again only when the add-on options
    /// set (or clear) this inverter's extras.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub battery_extras_dropped: bool,
}

impl InverterConfig {
    /// The configured control prefix, or `None` when it is empty (controls then keep the prefix
    /// each call site used before brief H36)
    #[must_use]
    pub fn control_prefix_override(&self) -> Option<&str> {
        Some(self.control_entity_prefix.trim()).filter(|p| !p.is_empty())
    }
}

/// Pricing configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingConfig {
    /// HA entity ID for spot price data
    pub spot_price_entity: String,

    /// Optional separate sensor for tomorrow's prices
    #[serde(default)]
    pub tomorrow_price_entity: Option<String>,

    /// Optional separate sensor for the buy price (incl. VAT); empty = buy at spot
    #[serde(default)]
    pub buy_price_entity: Option<String>,

    /// Use spot prices for buying decisions
    pub use_spot_prices_to_buy: bool,

    /// Use spot prices for selling decisions
    pub use_spot_prices_to_sell: bool,

    /// Fixed hourly buy prices (CZK/kWh) - fallback when spot disabled
    /// Can be 24 values (hourly) - will be expanded to 96 (15-min blocks)
    pub fixed_buy_prices: Vec<f32>,

    /// Fixed hourly sell prices (CZK/kWh) - fallback when spot disabled
    /// Can be 24 values (hourly) - will be expanded to 96 (15-min blocks)
    pub fixed_sell_prices: Vec<f32>,

    /// Spot market buy fee (CZK/kWh); HA addon option `spot_buy_fee_czk`
    #[serde(default = "default_spot_buy_fee", alias = "spot_buy_fee_czk")]
    pub spot_buy_fee: f32,

    /// Spot market sell fee (CZK/kWh); HA addon option `spot_sell_fee_czk`
    #[serde(default = "default_spot_sell_fee", alias = "spot_sell_fee_czk")]
    pub spot_sell_fee: f32,

    /// Home Assistant entity for HDO tariff schedule (e.g., "sensor.cez_hdo_raw_data")
    #[serde(default = "default_hdo_sensor_entity")]
    pub hdo_sensor_entity: String,

    /// Grid fee during HDO low tariff periods (CZK/kWh)
    #[serde(default = "default_hdo_low_tariff_czk")]
    pub hdo_low_tariff_czk: f32,

    /// Grid fee during HDO high tariff periods (CZK/kWh)
    #[serde(default = "default_hdo_high_tariff_czk")]
    pub hdo_high_tariff_czk: f32,

    /// Fill slots missing from the price entity with OTE day-ahead prices (brief H35)
    #[serde(default = "default_true")]
    pub ote_fallback_enabled: bool,

    /// Keep an HA persistent notification up while prices are missing (brief H35)
    #[serde(default = "default_true")]
    pub price_alert_notification: bool,

    /// Time of day (Europe/Prague, "HH:MM") after which tomorrow's prices are expected
    #[serde(default = "default_tomorrow_prices_check_time")]
    pub tomorrow_prices_check_time: String,
}

/// Control configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlConfig {
    /// Maximum export power limit (watts)
    pub maximum_export_power_w: u32,

    /// Number of cheapest hours to force-charge
    pub force_charge_hours: usize,

    /// Number of most expensive hours to force-discharge
    pub force_discharge_hours: usize,

    /// Minimum battery state of charge for strategy decisions (percent)
    /// This is the target minimum SOC for strategies (e.g., when to stop discharge)
    pub min_battery_soc: f32,

    /// Maximum battery state of charge (percent)
    pub max_battery_soc: f32,

    /// Hardware minimum battery SOC limit enforced by inverter (percent)
    /// This is the absolute minimum SOC that the inverter firmware will allow.
    /// Typically lower than min_battery_soc. For Solax: from number.solax_selfuse_discharge_min_soc
    /// Default: 10.0%
    #[serde(default = "default_hardware_min_soc")]
    pub hardware_min_battery_soc: f32,

    /// Battery capacity in kWh (user-configurable)
    #[serde(default = "default_battery_capacity")]
    pub battery_capacity_kwh: f32,

    /// Maximum battery charge rate in kW used for planning how many
    /// 15-minute charge blocks are required to reach the target SOC.
    /// This should match the inverter's actual sustained charge power.
    /// Typical values: 3-10 kW depending on system size.
    #[serde(default = "default_max_battery_charge_rate_kw")]
    pub max_battery_charge_rate_kw: f32,

    /// Battery wear cost per kWh cycled (CZK/kWh)
    /// This represents the cost of battery degradation
    /// Example: 23 kWh battery with 6000 cycles and 115,000 CZK cost
    /// = 115000 / (23 * 6000) = 0.833 CZK per full cycle = ~0.036 CZK/kWh per half-cycle
    /// Default: 0.1 CZK/kWh
    #[serde(default = "default_battery_wear_cost")]
    pub battery_wear_cost_czk_per_kwh: f32,

    /// Battery AC-to-AC round trip (0.0 to 1.0, default 0.875). Each leg keeps its square root in
    /// the Winter Reserve planner and the cost of charge (brief H33), which prices at the round trip.
    #[serde(default = "default_battery_efficiency")]
    pub battery_efficiency: f32,

    /// Minimum time between mode changes (seconds) to prevent rapid switching
    /// Default: 300 seconds (5 minutes)
    /// Minimum allowed: 60 seconds (1 minute)
    #[serde(default = "default_min_mode_change_interval")]
    pub min_mode_change_interval_secs: u64,

    /// Average household consumption (kW) used for battery SOC predictions
    /// Used as fallback when actual load data is not available
    /// Typical values: 0.3-1.0 kW depending on household size
    #[serde(default = "default_average_household_load")]
    pub average_household_load_kw: f32,

    /// Multiplier on the house-load profile used by the Winter Reserve planner (1.0-1.5).
    /// Applied to max(mean, p75) of the house-load profile. Default: 1.10
    #[serde(default = "default_planner_load_margin")]
    pub planner_load_margin: f32,

    /// Minimum number of consecutive 15-minute blocks required for force-charge/discharge operations
    /// Single-block force operations can cause excessive inverter EEPROM writes.
    /// Default: 2 blocks (30 minutes minimum duration)
    /// Set to 1 to allow single-block operations (not recommended)
    /// Set to 4 for 1-hour minimum duration
    #[serde(default = "default_min_consecutive_force_blocks")]
    pub min_consecutive_force_blocks: usize,

    /// Default battery operation mode when not force charging/discharging
    /// Options: "SelfUse" (default), "BackUpMode", or "NoChargeNoDischarge"
    /// - SelfUse: Normal self-consumption, battery used to minimize grid import
    /// - BackUpMode: Battery reserved for power outages (Solax native backup mode)
    /// - NoChargeNoDischarge: Hold battery charge, grid powers house directly
    #[serde(default = "default_battery_mode")]
    pub default_battery_mode: String,

    /// Curtail export (SolaX export limit 0 W) in blocks whose sell price is at or below
    /// `export_curtail_at_or_below_czk`. Options: true, false (default: false, opt-in per site)
    #[serde(default = "default_export_curtailment_enabled")]
    pub export_curtailment_enabled: bool,

    /// Sell price (CZK/kWh) at or below which export is curtailed. Default: 0.0
    #[serde(default = "default_export_curtail_at_or_below_czk")]
    pub export_curtail_at_or_below_czk: f32,

    /// Hard cap (W) on every export limit FluxION writes. Unset: no cap beyond
    /// `maximum_export_power_w` and the inverter's own maximum.
    #[serde(default)]
    pub export_limit_hard_cap_w: Option<u32>,

    /// Rated current (A) of the site's three-phase main breaker: a direct VPP charge push takes
    /// only what the grid meter leaves free below 3 × A × 220 V, per phase, and stops when the import
    /// does not read. Unset or 0: the inverter's own `main_breaker_current_limit` when it reads,
    /// else no limit (the inverter ignores its own setting under direct VPP). Default: None
    #[serde(default)]
    pub main_breaker_a: Option<u32>,

    /// Export limit (W) while curtailed. Default: 0
    #[serde(default = "default_export_limit_min_w")]
    pub export_limit_min_w: u32,

    /// Allow battery Force Discharge (Manual Mode). Off until a discharge method capped to the
    /// per-site export limit exists. Default: false
    #[serde(default)]
    pub force_discharge_enabled: bool,

    /// This site's EEPROM HOLD sends PV into the battery first and the house imports; the
    /// planner models HOLD that way. False: PV → house → battery → grid. Default: false
    #[serde(default)]
    pub hold_pv_to_battery: bool,

    /// SolaX only: unlock a "Locked" inverter before a write (never in debug mode).
    /// Default: true (matches Node-RED); when false the write is skipped and only notifies.
    #[serde(default = "default_true")]
    pub auto_unlock_inverter: bool,

    /// Entity that holds the SolaX HotStandBy setting. Empty or unset means auto-detect.
    #[serde(default)]
    pub hot_standby_entity: Option<String>,

    /// Keep the HotStandBy setting on (startup and every 5 minutes). Default: true
    #[serde(default = "default_true")]
    pub ensure_hot_standby: bool,

    /// FluxION writes inverter modes (brief H37). When false it only curtails export (no work
    /// mode, Back Up minimum SOC, HotStandBy, awaken or lock writes besides the export limit
    /// write); planning and the dashboard keep running. Default: true
    #[serde(default = "default_true")]
    pub mode_control_enabled: bool,

    /// SolaX only: every block mode and export curtailment through the direct VPP remote control
    /// (volatile, re-sent every cycle); the basic work mode is the only EEPROM write. Fixed for
    /// the add-on's run. Default: true; the EEPROM mode writes run when false, and as the
    /// automatic fallback when the startup preconditions fail
    #[serde(default = "default_true")]
    pub vpp_direct_enabled: bool,

    /// The mode path of this run, set at startup (shown in `/api/config`; never read from a file)
    #[serde(default, skip_deserializing)]
    pub vpp_direct_path: Option<String>,

    /// Inverters without mode 8 (D5), set at startup; never read from a file
    #[serde(default, skip_deserializing)]
    pub vpp_no_mode8: Vec<String>,
}

fn default_battery_capacity() -> f32 {
    23.0 // Typical home battery capacity
}

fn default_battery_wear_cost() -> f32 {
    0.1 // CZK per kWh cycled
}

fn default_battery_efficiency() -> f32 {
    0.875 // AC to AC round trip; each leg keeps its square root (about 0.935)
}

fn default_min_mode_change_interval() -> u64 {
    300 // 5 minutes default debounce interval
}

fn default_average_household_load() -> f32 {
    0.5 // 500W typical household consumption
}

fn default_planner_load_margin() -> f32 {
    1.10
}

fn default_hardware_min_soc() -> f32 {
    10.0 // Typical hardware minimum SOC enforced by inverter firmware
}

fn default_max_battery_charge_rate_kw() -> f32 {
    5.0 // Conservative default; should be set to actual inverter charge power
}

fn default_min_consecutive_force_blocks() -> usize {
    2 // Require at least 2 consecutive blocks (30 minutes) for force operations
}

fn default_battery_mode() -> String {
    "SelfUse".to_string() // Default to self-use mode for backward compatibility
}

fn default_export_curtailment_enabled() -> bool {
    // Opt-in per site until an attended hardware test
    false
}

fn default_export_curtail_at_or_below_czk() -> f32 {
    0.0
}

fn default_export_limit_min_w() -> u32 {
    0
}

fn default_spot_buy_fee() -> f32 {
    0.5
}

fn default_spot_sell_fee() -> f32 {
    0.5
}

fn default_hdo_sensor_entity() -> String {
    "sensor.cez_hdo_raw_data".to_string()
}

fn default_hdo_low_tariff_czk() -> f32 {
    0.50
}

fn default_hdo_high_tariff_czk() -> f32 {
    1.80
}

fn default_tomorrow_prices_check_time() -> String {
    fluxion_adapters::price_fallback::DEFAULT_CHECK_TIME.to_string()
}

/// System configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemConfig {
    /// Debug mode (default: true for safety)
    pub debug_mode: bool,

    /// Update interval (seconds)
    pub update_interval_secs: u64,

    /// Log level (debug, info, warn, error)
    pub log_level: String,

    /// Home Assistant base URL (optional, defaults to supervisor)
    pub ha_base_url: Option<String>,

    /// Home Assistant token (optional, uses SUPERVISOR_TOKEN if not set)
    pub ha_token: Option<String>,

    /// Display currency (EUR, USD, or CZK)
    #[serde(default)]
    pub display_currency: String,

    /// UI language
    #[serde(default)]
    pub language: Language,

    /// Home Assistant timezone (fetched from HA at runtime)
    #[serde(skip)]
    pub timezone: Option<String>,

    /// User-selected display timezone (IANA name), used when HA timezone is unknown
    #[serde(default)]
    pub display_timezone: Option<String>,
}

/// Strategies configuration root
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StrategiesConfig {
    #[serde(default)]
    pub winter_adaptive: WinterAdaptiveConfig,
    #[serde(default)]
    pub winter_adaptive_v2: WinterAdaptiveV2Config,
    #[serde(default)]
    pub winter_adaptive_v3: WinterAdaptiveV3Config,
    #[serde(default)]
    pub winter_adaptive_v4: WinterAdaptiveV4Config,
    #[serde(default)]
    pub winter_adaptive_v5: WinterAdaptiveV5Config,
    #[serde(default)]
    pub winter_adaptive_v7: WinterAdaptiveV7Config,
    #[serde(default)]
    pub winter_adaptive_v8: WinterAdaptiveV8Config,
    #[serde(default)]
    pub winter_adaptive_v9: WinterAdaptiveV9Config,
    #[serde(default)]
    pub winter_reserve: WinterReserveConfig,
    #[serde(default)]
    pub winter_adaptive_v10: WinterAdaptiveV10Config,
    #[serde(default)]
    pub winter_adaptive_v20: WinterAdaptiveV20Config,
    #[serde(default)]
    pub winter_peak_discharge: WinterPeakDischargeConfig,
    #[serde(default)]
    pub solar_aware_charging: SolarAwareChargingConfig,
    #[serde(default)]
    pub morning_precharge: StrategyEnabledConfig,
    #[serde(default)]
    pub day_ahead_planning: StrategyEnabledConfig,
    #[serde(default)]
    pub time_aware_charge: StrategyEnabledConfig,
    #[serde(default)]
    pub price_arbitrage: StrategyEnabledConfig,
    #[serde(default)]
    pub solar_first: StrategyEnabledConfig,
    #[serde(default)]
    pub self_use: StrategyEnabledConfig,
    #[serde(default)]
    pub seasonal: SeasonalConfig,
    #[serde(default)]
    pub fixed_price_arbitrage: FixedPriceArbitrageConfig,
}

fn default_strategy_priority() -> u8 {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveConfig {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_priority")]
    pub priority: u8,
    pub ema_period_days: usize,
    pub min_solar_percentage: f32,
    pub daily_charging_target_soc: f32,
    pub conservation_threshold_soc: f32,
    pub top_expensive_blocks: usize,
    pub tomorrow_preservation_threshold: f32,
    pub grid_export_price_threshold: f32,
    pub min_soc_for_export: f32,
    pub export_trigger_multiplier: f32,
    pub negative_price_handling_enabled: bool,
    pub charge_on_negative_even_if_full: bool,
}

fn default_winter_adaptive_priority() -> u8 {
    100
}

impl Default for WinterAdaptiveConfig {
    fn default() -> Self {
        Self {
            enabled: false, // V3 is now the default
            priority: 100,
            ema_period_days: 7,
            min_solar_percentage: 0.10,
            daily_charging_target_soc: 90.0,
            conservation_threshold_soc: 75.0,
            top_expensive_blocks: 12,
            tomorrow_preservation_threshold: 1.2,
            grid_export_price_threshold: 8.0,
            min_soc_for_export: 50.0,
            export_trigger_multiplier: 2.5,
            negative_price_handling_enabled: true,
            charge_on_negative_even_if_full: false,
        }
    }
}

/// Winter Adaptive V2 config (simplified for config UI - detailed config is in core)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinterAdaptiveV2Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v2_priority")]
    pub priority: u8,
    #[serde(default = "default_daily_charging_target_soc")]
    pub daily_charging_target_soc: f32,
}

fn default_winter_adaptive_v2_priority() -> u8 {
    100
}

fn default_daily_charging_target_soc() -> f32 {
    90.0
}

impl Default for WinterAdaptiveV2Config {
    fn default() -> Self {
        Self {
            enabled: false, // V1 is default
            priority: 100,
            daily_charging_target_soc: 90.0,
        }
    }
}

/// Winter Adaptive V3 config with HDO tariff integration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinterAdaptiveV3Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v3_priority")]
    pub priority: u8,
    #[serde(default = "default_v3_daily_charging_target_soc")]
    pub daily_charging_target_soc: f32,
    #[serde(default = "default_hdo_sensor_entity")]
    pub hdo_sensor_entity: String,
    #[serde(default = "default_hdo_low_tariff_czk")]
    pub hdo_low_tariff_czk: f32,
    #[serde(default = "default_hdo_high_tariff_czk")]
    pub hdo_high_tariff_czk: f32,
    #[serde(default = "default_winter_discharge_min_soc")]
    pub winter_discharge_min_soc: f32,
    #[serde(default = "default_top_discharge_blocks_per_day")]
    pub top_discharge_blocks_per_day: usize,
    #[serde(default = "default_discharge_arbitrage_buffer")]
    pub discharge_arbitrage_buffer: f32,
}

fn default_winter_adaptive_v3_priority() -> u8 {
    100
}

fn default_v3_daily_charging_target_soc() -> f32 {
    90.0
}

fn default_winter_discharge_min_soc() -> f32 {
    50.0
}

fn default_top_discharge_blocks_per_day() -> usize {
    4
}

fn default_discharge_arbitrage_buffer() -> f32 {
    1.0 // 1.0 CZK, use 0.05 for EUR
}

impl Default for WinterAdaptiveV3Config {
    fn default() -> Self {
        Self {
            enabled: false, // V3 is deprecated, V4 is the default
            priority: 100,
            daily_charging_target_soc: 90.0,
            hdo_sensor_entity: "sensor.cez_hdo_raw_data".to_string(),
            hdo_low_tariff_czk: 0.50,
            hdo_high_tariff_czk: 1.80,
            winter_discharge_min_soc: 50.0,
            top_discharge_blocks_per_day: 4,
            discharge_arbitrage_buffer: 1.0,
        }
    }
}

/// Winter Adaptive V4 - Global Price Optimization
///
/// V4 uses true global optimization: it ranks ALL blocks by price and selects
/// the globally cheapest for charging and globally most expensive for discharge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveV4Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v4_priority")]
    pub priority: u8,
    #[serde(default = "default_v4_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_hdo_sensor_entity")]
    pub hdo_sensor_entity: String,
    #[serde(default = "default_hdo_low_tariff_czk")]
    pub hdo_low_tariff_czk: f32,
    #[serde(default = "default_hdo_high_tariff_czk")]
    pub hdo_high_tariff_czk: f32,
    #[serde(default = "default_v4_discharge_blocks_per_day")]
    pub discharge_blocks_per_day: usize,
    #[serde(default = "default_v4_min_discharge_spread")]
    pub min_discharge_spread_czk: f32,
}

fn default_winter_adaptive_v4_priority() -> u8 {
    100
}

fn default_v4_target_battery_soc() -> f32 {
    100.0
}

fn default_v4_discharge_blocks_per_day() -> usize {
    4
}

fn default_v4_min_discharge_spread() -> f32 {
    0.50
}

impl Default for WinterAdaptiveV4Config {
    fn default() -> Self {
        Self {
            enabled: false, // V5 is now the default strategy
            priority: 100,
            target_battery_soc: 100.0,
            hdo_sensor_entity: "sensor.cez_hdo_raw_data".to_string(),
            hdo_low_tariff_czk: 0.50,
            hdo_high_tariff_czk: 1.80,
            discharge_blocks_per_day: 4,
            min_discharge_spread_czk: 0.50,
        }
    }
}

// ============================================================================
// Winter Adaptive V5 Strategy Configuration
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinterAdaptiveV5Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v5_priority")]
    pub priority: u8,
    #[serde(default = "default_v5_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v5_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_hdo_sensor_entity")]
    pub hdo_sensor_entity: String,
    #[serde(default = "default_hdo_low_tariff_czk")]
    pub hdo_low_tariff_czk: f32,
    #[serde(default = "default_hdo_high_tariff_czk")]
    pub hdo_high_tariff_czk: f32,
    #[serde(default = "default_v5_cheap_block_percentile")]
    pub cheap_block_percentile: f32,
    #[serde(default = "default_v5_expensive_block_percentile")]
    pub expensive_block_percentile: f32,
    #[serde(default = "default_v5_min_discharge_spread")]
    pub min_discharge_spread_czk: f32,
    #[serde(default = "default_v5_safety_margin")]
    pub safety_margin_pct: f32,
}

fn default_winter_adaptive_v5_priority() -> u8 {
    95
}

fn default_v5_target_battery_soc() -> f32 {
    100.0
}

fn default_v5_min_discharge_soc() -> f32 {
    40.0
}

fn default_v5_cheap_block_percentile() -> f32 {
    30.0
}

fn default_v5_expensive_block_percentile() -> f32 {
    70.0
}

fn default_v5_min_discharge_spread() -> f32 {
    0.50
}

fn default_v5_safety_margin() -> f32 {
    0.15
}

impl Default for WinterAdaptiveV5Config {
    fn default() -> Self {
        Self {
            enabled: true, // V5 is the new default strategy
            priority: 95,
            target_battery_soc: 100.0,
            min_discharge_soc: 40.0,
            hdo_sensor_entity: "sensor.cez_hdo_raw_data".to_string(),
            hdo_low_tariff_czk: 0.50,
            hdo_high_tariff_czk: 1.80,
            cheap_block_percentile: 30.0,
            expensive_block_percentile: 70.0,
            min_discharge_spread_czk: 0.50,
            safety_margin_pct: 0.15,
        }
    }
}

// ============================================================================
// Winter Adaptive V7 Strategy Configuration
// ============================================================================

/// Winter Adaptive V7 - Unconstrained Multi-Cycle Arbitrage Optimizer
/// V7 removes all artificial limitations and uses pure economic decision-making.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinterAdaptiveV7Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v7_priority")]
    pub priority: u8,
    #[serde(default = "default_v7_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v7_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_v7_min_cycle_profit_czk")]
    pub min_cycle_profit_czk: f32,
    #[serde(default = "default_v7_valley_threshold")]
    pub valley_threshold_std_dev: f32,
    #[serde(default = "default_v7_peak_threshold")]
    pub peak_threshold_std_dev: f32,
    #[serde(default = "default_v7_min_export_spread")]
    pub min_export_spread_czk: f32,
    #[serde(default = "default_v7_min_soc_after_export")]
    pub min_soc_after_export: f32,
    #[serde(default = "default_v7_avg_consumption")]
    pub avg_consumption_per_block_kwh: f32,
    #[serde(default = "default_true")]
    pub negative_price_handling_enabled: bool,
    #[serde(default = "default_v7_efficiency")]
    pub battery_round_trip_efficiency: f32,
    /// Enable solar-aware charge reduction
    #[serde(default = "default_true")]
    pub solar_aware_charging_enabled: bool,
    /// Minimum grid charge blocks (safety margin)
    #[serde(default = "default_v7_min_grid_charge_blocks")]
    pub min_grid_charge_blocks: usize,
    /// Price threshold (CZK/kWh) below which we always charge
    #[serde(default = "default_v7_opportunistic_threshold")]
    pub opportunistic_charge_threshold_czk: f32,
}

fn default_v7_min_grid_charge_blocks() -> usize {
    2
}
fn default_v7_opportunistic_threshold() -> f32 {
    1.5
}

fn default_winter_adaptive_v7_priority() -> u8 {
    100
}
fn default_v7_target_battery_soc() -> f32 {
    95.0
}
fn default_v7_min_discharge_soc() -> f32 {
    10.0
}
fn default_v7_min_cycle_profit_czk() -> f32 {
    3.0
}
fn default_v7_valley_threshold() -> f32 {
    0.5
}
fn default_v7_peak_threshold() -> f32 {
    0.5
}
fn default_v7_min_export_spread() -> f32 {
    5.0
}
fn default_v7_min_soc_after_export() -> f32 {
    50.0
}
fn default_v7_avg_consumption() -> f32 {
    0.25
}
fn default_true() -> bool {
    true
}
fn default_v7_efficiency() -> f32 {
    0.90
}

impl Default for WinterAdaptiveV7Config {
    fn default() -> Self {
        Self {
            enabled: false, // V5 is still the default
            priority: 100,
            target_battery_soc: 95.0,
            min_discharge_soc: 10.0,
            min_cycle_profit_czk: 3.0,
            valley_threshold_std_dev: 0.5,
            peak_threshold_std_dev: 0.5,
            min_export_spread_czk: 5.0,
            min_soc_after_export: 50.0,
            avg_consumption_per_block_kwh: 0.25,
            negative_price_handling_enabled: true,
            battery_round_trip_efficiency: 0.90,
            solar_aware_charging_enabled: true,
            min_grid_charge_blocks: 2,
            opportunistic_charge_threshold_czk: 1.5,
        }
    }
}

// ============================================================================
// Winter Adaptive V8 Strategy Configuration
// ============================================================================

/// Winter Adaptive V8 - Top-N Peak Discharge Optimizer
/// V8 focuses on aggressive discharge during absolute highest price peaks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveV8Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v8_priority")]
    pub priority: u8,
    #[serde(default = "default_v8_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v8_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_v8_top_discharge_blocks_count")]
    pub top_discharge_blocks_count: usize,
    #[serde(default = "default_v8_min_discharge_spread_czk")]
    pub min_discharge_spread_czk: f32,
    #[serde(default = "default_v8_battery_round_trip_efficiency")]
    pub battery_round_trip_efficiency: f32,
    #[serde(default = "default_v8_cheap_block_percentile")]
    pub cheap_block_percentile: f32,
    #[serde(default = "default_v8_avg_consumption_per_block_kwh")]
    pub avg_consumption_per_block_kwh: f32,
    #[serde(default = "default_v8_min_export_spread_czk")]
    pub min_export_spread_czk: f32,
    #[serde(default = "default_v8_min_soc_after_export")]
    pub min_soc_after_export: f32,
    #[serde(default = "default_true")]
    pub negative_price_handling_enabled: bool,
    // === Solar-Aware Charging ===
    #[serde(default = "default_true")]
    pub solar_aware_charging_enabled: bool,
    #[serde(default = "default_v8_min_grid_charge_blocks")]
    pub min_grid_charge_blocks: usize,
    #[serde(default = "default_v8_opportunistic_charge_threshold_czk")]
    pub opportunistic_charge_threshold_czk: f32,
    #[serde(default = "default_v8_solar_capacity_reservation_factor")]
    pub solar_capacity_reservation_factor: f32,
    #[serde(default = "default_v8_min_solar_for_reduction_kwh")]
    pub min_solar_for_reduction_kwh: f32,
}

fn default_winter_adaptive_v8_priority() -> u8 {
    100
}
fn default_v8_target_battery_soc() -> f32 {
    95.0
}
fn default_v8_min_discharge_soc() -> f32 {
    10.0
}
fn default_v8_top_discharge_blocks_count() -> usize {
    8
}
fn default_v8_min_discharge_spread_czk() -> f32 {
    3.0
}
fn default_v8_battery_round_trip_efficiency() -> f32 {
    0.90
}
fn default_v8_cheap_block_percentile() -> f32 {
    0.25
}
fn default_v8_avg_consumption_per_block_kwh() -> f32 {
    0.25
}
fn default_v8_min_export_spread_czk() -> f32 {
    5.0
}
fn default_v8_min_soc_after_export() -> f32 {
    50.0
}
fn default_v8_min_grid_charge_blocks() -> usize {
    2
}
fn default_v8_opportunistic_charge_threshold_czk() -> f32 {
    1.5
}
fn default_v8_solar_capacity_reservation_factor() -> f32 {
    0.7
}
fn default_v8_min_solar_for_reduction_kwh() -> f32 {
    2.0
}

impl Default for WinterAdaptiveV8Config {
    fn default() -> Self {
        Self {
            enabled: false, // V7 is the default
            priority: 100,
            target_battery_soc: 95.0,
            min_discharge_soc: 10.0,
            top_discharge_blocks_count: 8,
            min_discharge_spread_czk: 3.0,
            battery_round_trip_efficiency: 0.90,
            cheap_block_percentile: 0.25,
            avg_consumption_per_block_kwh: 0.25,
            min_export_spread_czk: 5.0,
            min_soc_after_export: 50.0,
            negative_price_handling_enabled: true,
            // Solar-aware charging defaults
            solar_aware_charging_enabled: true,
            min_grid_charge_blocks: 2,
            opportunistic_charge_threshold_czk: 1.5,
            solar_capacity_reservation_factor: 0.7,
            min_solar_for_reduction_kwh: 2.0,
        }
    }
}

/// Winter Adaptive V9 - Solar-Aware Morning Peak Optimizer
/// V9 maximizes solar utilization while ensuring morning peak coverage.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveV9Config {
    pub enabled: bool,
    #[serde(default = "default_winter_adaptive_v9_priority")]
    pub priority: u8,
    #[serde(default = "default_v9_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v9_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_v9_morning_peak_start_hour")]
    pub morning_peak_start_hour: u8,
    #[serde(default = "default_v9_morning_peak_end_hour")]
    pub morning_peak_end_hour: u8,
    #[serde(default = "default_v9_target_soc_after_morning_peak")]
    pub target_soc_after_morning_peak: f32,
    #[serde(default = "default_v9_morning_peak_consumption_per_block_kwh")]
    pub morning_peak_consumption_per_block_kwh: f32,
    #[serde(default = "default_v9_solar_threshold_kwh")]
    pub solar_threshold_kwh: f32,
    #[serde(default = "default_v9_solar_confidence_factor")]
    pub solar_confidence_factor: f32,
    #[serde(default = "default_v9_min_arbitrage_spread_czk")]
    pub min_arbitrage_spread_czk: f32,
    #[serde(default = "default_v9_cheap_block_percentile")]
    pub cheap_block_percentile: f32,
    #[serde(default = "default_v9_top_discharge_blocks_count")]
    pub top_discharge_blocks_count: usize,
    #[serde(default = "default_v9_min_export_spread_czk")]
    pub min_export_spread_czk: f32,
    #[serde(default = "default_v9_min_soc_after_export")]
    pub min_soc_after_export: f32,
    #[serde(default = "default_v9_battery_round_trip_efficiency")]
    pub battery_round_trip_efficiency: f32,
    #[serde(default = "default_true")]
    pub negative_price_handling_enabled: bool,
    #[serde(default = "default_v9_min_overnight_charge_blocks")]
    pub min_overnight_charge_blocks: usize,
    #[serde(default = "default_v9_opportunistic_charge_threshold_czk")]
    pub opportunistic_charge_threshold_czk: f32,
}

fn default_winter_adaptive_v9_priority() -> u8 {
    100
}
fn default_v9_target_battery_soc() -> f32 {
    95.0
}
fn default_v9_min_discharge_soc() -> f32 {
    10.0
}
fn default_v9_morning_peak_start_hour() -> u8 {
    6
}
fn default_v9_morning_peak_end_hour() -> u8 {
    9
}
fn default_v9_target_soc_after_morning_peak() -> f32 {
    20.0
}
fn default_v9_morning_peak_consumption_per_block_kwh() -> f32 {
    0.5
}
fn default_v9_solar_threshold_kwh() -> f32 {
    5.0
}
fn default_v9_solar_confidence_factor() -> f32 {
    0.7
}
fn default_v9_min_arbitrage_spread_czk() -> f32 {
    3.0
}
fn default_v9_cheap_block_percentile() -> f32 {
    0.25
}
fn default_v9_top_discharge_blocks_count() -> usize {
    8
}
fn default_v9_min_export_spread_czk() -> f32 {
    5.0
}
fn default_v9_min_soc_after_export() -> f32 {
    50.0
}
fn default_v9_battery_round_trip_efficiency() -> f32 {
    0.90
}
fn default_v9_min_overnight_charge_blocks() -> usize {
    4
}
fn default_v9_opportunistic_charge_threshold_czk() -> f32 {
    1.5
}

impl Default for WinterAdaptiveV9Config {
    fn default() -> Self {
        Self {
            enabled: false, // V7 is the default
            priority: 100,
            target_battery_soc: 95.0,
            min_discharge_soc: 10.0,
            morning_peak_start_hour: 6,
            morning_peak_end_hour: 9,
            target_soc_after_morning_peak: 20.0,
            morning_peak_consumption_per_block_kwh: 0.5,
            solar_threshold_kwh: 5.0,
            solar_confidence_factor: 0.7,
            min_arbitrage_spread_czk: 3.0,
            cheap_block_percentile: 0.25,
            top_discharge_blocks_count: 8,
            min_export_spread_czk: 5.0,
            min_soc_after_export: 50.0,
            battery_round_trip_efficiency: 0.90,
            negative_price_handling_enabled: true,
            min_overnight_charge_blocks: 4,
            opportunistic_charge_threshold_czk: 1.5,
        }
    }
}

/// Winter Reserve - keeps the night reserve, buys cheap and exports only real profit
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterReserveConfig {
    pub enabled: bool,
    pub priority: u8,
    pub min_arbitrage_profit_czk: f32,
    pub insane_price_multiplier: f32,
    pub cheap_percentile: f32,
    pub load_safety_factor: f32,
    pub pv_confidence: f32,
    pub min_mode_benefit_czk: f32,
    pub mode_switch_min_benefit_czk: f32,
    pub direction_reversal_cost_czk: f32,
    pub export_window_continuity_pct: f32,
    pub export_selection: fluxion_core::ExportSelection,
    pub daily_export_hours: u8,
    pub soc_resolution_pct: f32,
    pub export_floor_until_cheap: bool,
    pub cautious_pv_mae_pct: f32,
    pub cautious_pv_off_pct: f32,
    pub cautious_pv_fallback_months: Vec<u32>,
    pub low_tariff_fill_months: Vec<u32>,
}

impl Default for WinterReserveConfig {
    fn default() -> Self {
        let core = fluxion_core::WinterReserveConfigCore::default();
        Self {
            enabled: core.enabled,
            priority: core.priority,
            min_arbitrage_profit_czk: core.min_arbitrage_profit_czk,
            insane_price_multiplier: core.insane_price_multiplier,
            cheap_percentile: core.cheap_percentile,
            load_safety_factor: core.load_safety_factor,
            pv_confidence: core.pv_confidence,
            min_mode_benefit_czk: core.min_mode_benefit_czk,
            mode_switch_min_benefit_czk: core.mode_switch_min_benefit_czk,
            direction_reversal_cost_czk: core.direction_reversal_cost_czk,
            export_window_continuity_pct: core.export_window_continuity_pct,
            export_selection: core.export_selection,
            daily_export_hours: core.daily_export_hours,
            soc_resolution_pct: core.soc_resolution_pct,
            export_floor_until_cheap: core.export_floor_until_cheap,
            cautious_pv_mae_pct: core.cautious_pv_mae_pct,
            cautious_pv_off_pct: core.cautious_pv_off_pct,
            cautious_pv_fallback_months: core.cautious_pv_fallback_months,
            low_tariff_fill_months: core.low_tariff_fill_months,
        }
    }
}

/// Winter Adaptive V10 Configuration - Dynamic Battery Budget Allocation
/// V10 uses unified budget allocation instead of mode-based planning
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveV10Config {
    pub enabled: bool,
    #[serde(default = "default_v10_priority")]
    pub priority: u8,
    #[serde(default = "default_v10_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v10_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_v10_battery_round_trip_efficiency")]
    pub battery_round_trip_efficiency: f32,
    #[serde(default = "default_true")]
    pub negative_price_handling_enabled: bool,
    #[serde(default = "default_v10_opportunistic_charge_threshold_czk")]
    pub opportunistic_charge_threshold_czk: f32,
    #[serde(default = "default_v10_min_export_spread_czk")]
    pub min_export_spread_czk: f32,
    #[serde(default = "default_v10_min_soc_after_export")]
    pub min_soc_after_export: f32,
    #[serde(default = "default_v10_solar_threshold_kwh")]
    pub solar_threshold_kwh: f32,
    #[serde(default = "default_v10_solar_confidence_factor")]
    pub solar_confidence_factor: f32,
    #[serde(default = "default_v10_min_savings_threshold_czk")]
    pub min_savings_threshold_czk: f32,
}

fn default_v10_priority() -> u8 {
    100
}
fn default_v10_target_battery_soc() -> f32 {
    95.0
}
fn default_v10_min_discharge_soc() -> f32 {
    10.0
}
fn default_v10_battery_round_trip_efficiency() -> f32 {
    0.90
}
fn default_v10_opportunistic_charge_threshold_czk() -> f32 {
    1.5
}
fn default_v10_min_export_spread_czk() -> f32 {
    5.0
}
fn default_v10_min_soc_after_export() -> f32 {
    35.0
}
fn default_v10_solar_threshold_kwh() -> f32 {
    5.0
}
fn default_v10_solar_confidence_factor() -> f32 {
    0.7
}
fn default_v10_min_savings_threshold_czk() -> f32 {
    0.5
}

impl Default for WinterAdaptiveV10Config {
    fn default() -> Self {
        Self {
            enabled: false, // V9 remains the default
            priority: 100,
            target_battery_soc: 95.0,
            min_discharge_soc: 10.0,
            battery_round_trip_efficiency: 0.90,
            negative_price_handling_enabled: true,
            opportunistic_charge_threshold_czk: 1.5,
            min_export_spread_czk: 5.0,
            min_soc_after_export: 35.0,
            solar_threshold_kwh: 5.0,
            solar_confidence_factor: 0.7,
            min_savings_threshold_czk: 0.5,
        }
    }
}

/// Winter Adaptive V20 Configuration - Adaptive Budget Allocation
/// V20 = V10 algorithm + DayMetrics-driven parameter resolution
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinterAdaptiveV20Config {
    pub enabled: bool,
    #[serde(default = "default_v20_priority")]
    pub priority: u8,
    #[serde(default = "default_v20_target_battery_soc")]
    pub target_battery_soc: f32,
    #[serde(default = "default_v20_min_discharge_soc")]
    pub min_discharge_soc: f32,
    #[serde(default = "default_v20_battery_round_trip_efficiency")]
    pub battery_round_trip_efficiency: f32,
    #[serde(default = "default_true")]
    pub negative_price_handling_enabled: bool,
    #[serde(default = "default_v20_opportunistic_charge_threshold_czk")]
    pub opportunistic_charge_threshold_czk: f32,
    #[serde(default = "default_v20_min_export_spread_czk")]
    pub min_export_spread_czk: f32,
    #[serde(default = "default_v20_min_soc_after_export")]
    pub min_soc_after_export: f32,
    #[serde(default = "default_v20_solar_threshold_kwh")]
    pub solar_threshold_kwh: f32,
    #[serde(default = "default_v20_solar_confidence_factor")]
    pub solar_confidence_factor: f32,
    #[serde(default = "default_v20_min_savings_threshold_czk")]
    pub min_savings_threshold_czk: f32,
    // DayMetrics thresholds
    #[serde(default = "default_v20_volatile_cv_threshold")]
    pub volatile_cv_threshold: f32,
    #[serde(default = "default_v20_expensive_level_threshold")]
    pub expensive_level_threshold: f32,
    #[serde(default = "default_v20_high_solar_ratio_threshold")]
    pub high_solar_ratio_threshold: f32,
    #[serde(default = "default_v20_low_solar_ratio_threshold")]
    pub low_solar_ratio_threshold: f32,
    #[serde(default = "default_v20_tomorrow_expensive_ratio")]
    pub tomorrow_expensive_ratio: f32,
    #[serde(default = "default_v20_tomorrow_cheap_ratio")]
    pub tomorrow_cheap_ratio: f32,
    #[serde(default = "default_v20_negative_price_fraction_threshold")]
    pub negative_price_fraction_threshold: f32,
}

fn default_v20_priority() -> u8 {
    100
}
fn default_v20_target_battery_soc() -> f32 {
    95.0
}
fn default_v20_min_discharge_soc() -> f32 {
    10.0
}
fn default_v20_battery_round_trip_efficiency() -> f32 {
    0.90
}
fn default_v20_opportunistic_charge_threshold_czk() -> f32 {
    1.5
}
fn default_v20_min_export_spread_czk() -> f32 {
    3.0
}
fn default_v20_min_soc_after_export() -> f32 {
    25.0
}
fn default_v20_solar_threshold_kwh() -> f32 {
    5.0
}
fn default_v20_solar_confidence_factor() -> f32 {
    0.7
}
fn default_v20_min_savings_threshold_czk() -> f32 {
    0.5
}
fn default_v20_volatile_cv_threshold() -> f32 {
    0.35
}
fn default_v20_expensive_level_threshold() -> f32 {
    0.3
}
fn default_v20_high_solar_ratio_threshold() -> f32 {
    1.1
}
fn default_v20_low_solar_ratio_threshold() -> f32 {
    0.9
}
fn default_v20_tomorrow_expensive_ratio() -> f32 {
    1.3
}
fn default_v20_tomorrow_cheap_ratio() -> f32 {
    0.7
}
fn default_v20_negative_price_fraction_threshold() -> f32 {
    0.0
}

impl Default for WinterAdaptiveV20Config {
    fn default() -> Self {
        Self {
            enabled: false,
            priority: 100,
            target_battery_soc: 95.0,
            min_discharge_soc: 10.0,
            battery_round_trip_efficiency: 0.90,
            negative_price_handling_enabled: true,
            opportunistic_charge_threshold_czk: 1.5,
            min_export_spread_czk: 5.0,
            min_soc_after_export: 35.0,
            solar_threshold_kwh: 5.0,
            solar_confidence_factor: 0.7,
            min_savings_threshold_czk: 0.5,
            volatile_cv_threshold: 0.35,
            expensive_level_threshold: 0.5,
            high_solar_ratio_threshold: 1.1,
            low_solar_ratio_threshold: 0.9,
            tomorrow_expensive_ratio: 1.3,
            tomorrow_cheap_ratio: 0.7,
            negative_price_fraction_threshold: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinterPeakDischargeConfig {
    pub enabled: bool,
    #[serde(default = "default_winter_peak_discharge_priority")]
    pub priority: u8,
    pub min_spread_czk: f32,
    pub min_soc_to_start: f32,
    pub min_soc_target: f32,
    pub solar_window_start_hour: u32,
    pub solar_window_end_hour: u32,
    pub min_hours_to_solar: u32,
}

fn default_winter_peak_discharge_priority() -> u8 {
    80
}

impl Default for WinterPeakDischargeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 80,
            min_spread_czk: 3.0,
            min_soc_to_start: 70.0,
            min_soc_target: 50.0,
            solar_window_start_hour: 10,
            solar_window_end_hour: 14,
            min_hours_to_solar: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SolarAwareChargingConfig {
    pub enabled: bool,
    #[serde(default = "default_solar_aware_priority")]
    pub priority: u8,
    pub solar_window_start_hour: u32,
    pub solar_window_end_hour: u32,
    pub midday_max_soc: f32,
    pub min_solar_forecast_kwh: f32,
}

fn default_solar_aware_priority() -> u8 {
    70
}

impl Default for SolarAwareChargingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 70,
            solar_window_start_hour: 10,
            solar_window_end_hour: 14,
            midday_max_soc: 90.0,
            min_solar_forecast_kwh: 2.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyEnabledConfig {
    pub enabled: bool,
    #[serde(default = "default_strategy_priority")]
    pub priority: u8,
}

impl Default for StrategyEnabledConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 50,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsumptionHistoryConfig {
    /// Home Assistant entity ID for daily consumption (grid import today, kWh). Empty or unset:
    /// derived from the first inverter's entity prefix, `sensor.<prefix>_today_s_import_energy`
    /// (e.g. "sensor.solax_today_s_import_energy").
    #[serde(default)]
    pub consumption_entity: String,

    /// Home Assistant entity ID for daily solar production. Empty or unset:
    /// "sensor.energy_production_today".
    #[serde(default)]
    pub solar_production_entity: String,

    /// Home Assistant entity ID for house load power in W. Empty or unset: derived from the
    /// inverter entity mapper (e.g., "sensor.solax_house_load" on SolaX).
    #[serde(default)]
    pub house_load_power_entity: Option<String>,

    /// Number of days to track for EMA calculation
    #[serde(default = "default_ema_days")]
    pub ema_days: usize,

    /// Number of days to track for seasonal mode detection
    #[serde(default = "default_seasonal_detection_days")]
    pub seasonal_detection_days: usize,
}

impl Default for ConsumptionHistoryConfig {
    fn default() -> Self {
        Self {
            consumption_entity: String::new(),
            solar_production_entity: String::new(),
            house_load_power_entity: None,
            ema_days: default_ema_days(),
            seasonal_detection_days: default_seasonal_detection_days(),
        }
    }
}

/// Daily consumption entity used when none is configured and there is no inverter to derive it
const FALLBACK_CONSUMPTION_ENTITY: &str = "sensor.solax_today_s_import_energy";
/// Daily solar production entity used when none is configured
const DEFAULT_SOLAR_PRODUCTION_ENTITY: &str = "sensor.energy_production_today";

impl ConsumptionHistoryConfig {
    /// Daily consumption entity in effect: the configured one, else the first inverter's
    /// grid-import-today sensor from its entity prefix (`sensor.<prefix>_today_s_import_energy`
    /// on SolaX), so a site whose prefix is not `solax` reads its own sensor.
    pub fn effective_consumption_entity(&self, inverters: &[InverterConfig]) -> String {
        non_empty(&self.consumption_entity)
            .or_else(|| {
                inverters.first().and_then(|inv| {
                    fluxion_adapters::solax::create_entity_mapper(inv.inverter_type)
                        .get_grid_import_today_entity(&inv.entity_prefix)
                })
            })
            .unwrap_or_else(|| FALLBACK_CONSUMPTION_ENTITY.to_string())
    }

    /// Daily solar production entity in effect: the configured one, else
    /// "sensor.energy_production_today"
    pub fn effective_solar_production_entity(&self) -> String {
        non_empty(&self.solar_production_entity)
            .unwrap_or_else(|| DEFAULT_SOLAR_PRODUCTION_ENTITY.to_string())
    }
}

fn non_empty(entity: &str) -> Option<String> {
    let entity = entity.trim();
    (!entity.is_empty()).then(|| entity.to_string())
}

fn default_ema_days() -> usize {
    7
}

fn default_seasonal_detection_days() -> usize {
    30
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SeasonalConfig {
    pub force_season: Option<String>,
}

// ============================================================================
// Fixed Price Arbitrage Strategy Configuration
// ============================================================================

/// Fixed Price Arbitrage - charges at fixed price, sells at high spot price
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FixedPriceArbitrageConfig {
    pub enabled: bool,
    #[serde(default = "default_fixed_price_arbitrage_priority")]
    pub priority: u8,
    #[serde(default = "default_fpa_min_profit_threshold")]
    pub min_profit_threshold_czk: f32,
}

fn default_fixed_price_arbitrage_priority() -> u8 {
    85
}
fn default_fpa_min_profit_threshold() -> f32 {
    3.0
}

impl Default for FixedPriceArbitrageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            priority: default_fixed_price_arbitrage_priority(),
            min_profit_threshold_czk: default_fpa_min_profit_threshold(),
        }
    }
}

/// Solar forecast configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SolarForecastConfig {
    /// Enable solar forecast fetching
    #[serde(default)]
    pub enabled: bool,

    /// Sensor pattern for total today forecast
    #[serde(default)]
    pub sensor_total_today_pattern: String,

    /// Sensor pattern for remaining today forecast
    #[serde(default)]
    pub sensor_remaining_today_pattern: String,

    /// Sensor pattern for tomorrow forecast
    #[serde(default)]
    pub sensor_tomorrow_pattern: String,

    /// Fetch interval in seconds
    #[serde(default)]
    pub fetch_interval_seconds: u64,

    /// Forecast provider (registry platform); empty = pattern match only
    #[serde(default = "default_solar_provider")]
    pub provider: String,

    /// Power sensors compared with the forecast; empty = `sensor.<prefix>_pv_power_total`
    #[serde(default)]
    pub actual_pv_power_entities: Vec<String>,

    /// Scale the planner's PV forecast by the 7-day measured/forecast ratio (brief H34)
    #[serde(default = "default_pv_forecast_correction_enabled")]
    pub pv_forecast_correction_enabled: bool,
}

fn default_pv_forecast_correction_enabled() -> bool {
    true
}

fn default_solar_provider() -> String {
    "open_meteo_solar_forecast".to_string()
}

impl Default for SolarForecastConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            sensor_total_today_pattern: String::new(),
            sensor_remaining_today_pattern: String::new(),
            sensor_tomorrow_pattern: String::new(),
            fetch_interval_seconds: 0,
            provider: default_solar_provider(),
            actual_pv_power_entities: Vec::new(),
            pv_forecast_correction_enabled: default_pv_forecast_correction_enabled(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct RemoteAccessConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerHeartbeatConfig {
    pub enabled: bool,
    pub server_url: String,
    pub instance_id: String,
    pub shared_secret: String,
    pub friendly_name: Option<String>,
    pub interval_seconds: u64,
}

impl Default for ServerHeartbeatConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: String::new(),
            instance_id: String::new(),
            shared_secret: String::new(),
            friendly_name: None,
            interval_seconds: 300,
        }
    }
}

impl Default for AppConfig {
    /// Default configuration for single Solax inverter
    fn default() -> Self {
        Self {
            inverters: vec![InverterConfig {
                id: "main_inverter".to_string(),
                inverter_type: fluxion_core::InverterType::Solax,
                entity_prefix: "solax".to_string(),
                control_entity_prefix: String::new(),
                topology: "independent".to_string(),
                slaves: None,
                master: None,
                pv_extra_prefixes: Vec::new(),
                battery_extra_prefixes: Vec::new(),
                battery_extra_capacities_kwh: Vec::new(),
                battery_extras_dropped: false,
            }],
            pricing: PricingConfig {
                spot_price_entity: "sensor.current_spot_electricity_price_15min".to_string(),
                tomorrow_price_entity: None,
                buy_price_entity: None,
                use_spot_prices_to_buy: true,
                use_spot_prices_to_sell: true,
                fixed_buy_prices: vec![0.05; 24], // 24 hourly values
                fixed_sell_prices: vec![0.08; 24],
                spot_buy_fee: default_spot_buy_fee(),
                spot_sell_fee: default_spot_sell_fee(),
                hdo_sensor_entity: default_hdo_sensor_entity(),
                hdo_low_tariff_czk: default_hdo_low_tariff_czk(),
                hdo_high_tariff_czk: default_hdo_high_tariff_czk(),
                ote_fallback_enabled: true,
                price_alert_notification: true,
                tomorrow_prices_check_time: default_tomorrow_prices_check_time(),
            },
            control: ControlConfig {
                maximum_export_power_w: 5000,
                force_charge_hours: 4,
                force_discharge_hours: 2,
                min_battery_soc: 10.0,
                max_battery_soc: 100.0,
                battery_capacity_kwh: default_battery_capacity(),
                max_battery_charge_rate_kw: default_max_battery_charge_rate_kw(),
                battery_wear_cost_czk_per_kwh: default_battery_wear_cost(),
                battery_efficiency: default_battery_efficiency(),
                min_mode_change_interval_secs: default_min_mode_change_interval(),
                average_household_load_kw: default_average_household_load(),
                planner_load_margin: default_planner_load_margin(),
                hardware_min_battery_soc: default_hardware_min_soc(),
                min_consecutive_force_blocks: default_min_consecutive_force_blocks(),
                default_battery_mode: default_battery_mode(),
                export_curtailment_enabled: default_export_curtailment_enabled(),
                export_curtail_at_or_below_czk: default_export_curtail_at_or_below_czk(),
                export_limit_hard_cap_w: None,
                main_breaker_a: None,
                export_limit_min_w: default_export_limit_min_w(),
                force_discharge_enabled: false,
                hold_pv_to_battery: false,
                auto_unlock_inverter: true,
                hot_standby_entity: None,
                ensure_hot_standby: true,
                mode_control_enabled: true,
                vpp_direct_enabled: true,
                vpp_direct_path: None,
                vpp_no_mode8: Vec::new(),
            },
            system: SystemConfig {
                debug_mode: true, // Safe default
                update_interval_secs: 60,
                log_level: "info".to_string(),
                ha_base_url: None,
                ha_token: None,
                display_currency: "EUR".to_string(),
                language: Language::English,
                timezone: None, // Will be fetched from HA at runtime
                display_timezone: None,
            },
            strategies: StrategiesConfig::default(),
            history: ConsumptionHistoryConfig::default(),
            solar_forecast: SolarForecastConfig::default(),
            remote_access: RemoteAccessConfig::default(),
            server_heartbeat: ServerHeartbeatConfig::default(),
            levers: LeversConfig::default(),
            notifications: NotificationsConfig::default(),
        }
    }
}

impl AppConfig {
    /// Load configuration from HA addon options or config file
    pub fn load() -> Result<Self> {
        // Try HA addon options first (/data/options.json)
        if let Ok(options_str) = std::fs::read_to_string("/data/options.json") {
            return Self::from_addon_options_str(&options_str);
        }

        // Try config.toml for development
        if let Ok(config_str) = std::fs::read_to_string("config.toml") {
            let mut config: AppConfig =
                toml::from_str(&config_str).context("Failed to parse config.toml")?;
            info!("✅ Loaded configuration from config.toml");
            config.drop_invalid_battery_extras();
            config.validate()?;
            return Ok(config);
        }

        // Try config.json for development
        if let Ok(config_str) = std::fs::read_to_string("config.json") {
            let mut config: AppConfig =
                serde_json::from_str(&config_str).context("Failed to parse config.json")?;
            info!("✅ Loaded configuration from config.json");
            config.drop_invalid_battery_extras();
            config.validate()?;
            return Ok(config);
        }

        // Fall back to defaults with environment variable overrides
        warn!("No configuration file found, using defaults with environment overrides");
        let config = Self::from_env();
        config.validate()?;
        Ok(config)
    }

    /// The configuration of the HA add-on options JSON (`/data/options.json`). Invalid
    /// `battery_extra_*` are dropped with a WARN rather than stop the add-on (PR #647 N5).
    pub fn from_addon_options_str(options_str: &str) -> Result<Self> {
        let mut config: AppConfig =
            serde_json::from_str(options_str).context("Failed to parse HA addon options")?;
        info!("✅ Loaded configuration from HA addon options");
        config.drop_invalid_battery_extras();
        config.validate()?;
        Ok(config)
    }

    /// Load from environment variables (development/testing)
    fn from_env() -> Self {
        let mut config = Self::default();

        // Override spot price entity
        if let Ok(entity) = std::env::var("SPOT_PRICE_ENTITY") {
            config.pricing.spot_price_entity = entity;
        }

        // Override debug mode
        if let Ok(debug_mode) = std::env::var("DEBUG_MODE")
            && let Ok(enabled) = debug_mode.parse::<bool>()
        {
            config.system.debug_mode = enabled;
        }

        // Override update interval
        if let Ok(interval) = std::env::var("UPDATE_INTERVAL_SECS")
            && let Ok(secs) = interval.parse::<u64>()
        {
            config.system.update_interval_secs = secs;
        }

        // Override HA connection
        if let Ok(url) = std::env::var("HA_BASE_URL") {
            config.system.ha_base_url = Some(url);
        }
        if let Ok(token) = std::env::var("HA_TOKEN") {
            config.system.ha_token = Some(token);
        }

        config
    }

    /// Validate configuration with detailed error reporting
    /// Why a `pv_extra_prefixes` entry is not allowed, if it is not: it must not name a
    /// configured inverter (those are controlled; extras are read-only).
    fn pv_extra_prefix_error(&self, extra: &str) -> Option<String> {
        self.inverters
            .iter()
            .find(|inv| inv.id == extra || inv.entity_prefix == extra)
            .map(|inv| {
                format!(
                    "PV extra prefix '{extra}' is the configured inverter '{}'; extras must be read-only parallel units",
                    inv.id
                )
            })
    }

    /// Control prefix per inverter id, for the entity mapper and adapter (brief H36).
    /// Inverters with an empty `control_entity_prefix` are not listed.
    #[must_use]
    pub fn control_prefixes(&self) -> fluxion_adapters::ControlPrefixes {
        self.inverters
            .iter()
            .fold(fluxion_adapters::ControlPrefixes::new(), |prefixes, inv| {
                prefixes.with_inverter(&inv.id, &inv.control_entity_prefix)
            })
    }

    /// Non-empty, trimmed `pv_extra_prefixes` of an inverter
    pub fn pv_extra_prefixes(inverter: &InverterConfig) -> Vec<String> {
        inverter
            .pv_extra_prefixes
            .iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect()
    }

    /// Why a `battery_extra_prefixes` entry is not allowed, if it is not: it must not name a
    /// configured inverter (that inverter's battery is already its own SOC).
    fn battery_extra_prefix_error(&self, extra: &str) -> Option<String> {
        self.inverters
            .iter()
            .find(|inv| inv.id == extra || inv.entity_prefix == extra)
            .map(|inv| {
                format!(
                    "Battery extra prefix '{extra}' is the configured inverter '{}'; its battery is already counted as that inverter's own",
                    inv.id
                )
            })
    }

    /// Trimmed `battery_extra_prefixes` paired with their capacities. An empty prefix is dropped
    /// together with its capacity.
    fn battery_extra_pairs(inverter: &InverterConfig) -> Vec<(String, f32)> {
        inverter
            .battery_extra_prefixes
            .iter()
            .zip(&inverter.battery_extra_capacities_kwh)
            .map(|(prefix, kwh)| (prefix.trim().to_owned(), *kwh))
            .filter(|(prefix, _)| !prefix.is_empty())
            .collect()
    }

    /// Capacity weights for the SOC an inverter reports: its own battery (control capacity minus
    /// the extras) and each read-only parallel unit's battery. `None` when it has no extras.
    #[must_use]
    pub fn battery_soc_weights(
        &self,
        inverter: &InverterConfig,
    ) -> Option<fluxion_adapters::ha::adapters::BatterySocWeights> {
        let extras = Self::battery_extra_pairs(inverter);
        if extras.is_empty() {
            return None;
        }
        let extras_kwh: f32 = extras.iter().map(|(_, kwh)| kwh).sum();
        Some(fluxion_adapters::ha::adapters::BatterySocWeights {
            own_kwh: self.control.battery_capacity_kwh - extras_kwh,
            extras,
        })
    }

    /// Problems with an inverter's `battery_extra_*` settings, as (field, message)
    fn battery_extra_errors(&self, inverter: &InverterConfig) -> Vec<(&'static str, String)> {
        let mut errors = Vec::new();
        let prefixes = inverter.battery_extra_prefixes.len();
        let capacities = inverter.battery_extra_capacities_kwh.len();
        if prefixes != capacities {
            errors.push((
                "battery_extra_capacities_kwh",
                format!(
                    "battery_extra_prefixes has {prefixes} entries but battery_extra_capacities_kwh has {capacities}; they must match"
                ),
            ));
            return errors;
        }

        let extras = Self::battery_extra_pairs(inverter);
        let mut capacities_valid = true;
        let mut seen = std::collections::HashSet::new();
        for (extra, kwh) in &extras {
            if let Some(error) = self.battery_extra_prefix_error(extra) {
                errors.push(("battery_extra_prefixes", error));
            }
            // One unit, one capacity: a second entry would count its battery twice
            if !seen.insert(extra.as_str()) {
                errors.push((
                    "battery_extra_prefixes",
                    format!("Parallel unit '{extra}' is listed more than once"),
                ));
            }
            // Same minimum as the add-on schema (`float(0.1,)`)
            if !kwh.is_finite() || *kwh < 0.1 {
                capacities_valid = false;
                errors.push((
                    "battery_extra_capacities_kwh",
                    format!("Battery capacity of '{extra}' must be at least 0.1 kWh, got {kwh}"),
                ));
            }
        }

        if capacities_valid && !extras.is_empty() {
            let extras_kwh: f32 = extras.iter().map(|(_, kwh)| kwh).sum();
            let own_kwh = self.control.battery_capacity_kwh - extras_kwh;
            if own_kwh <= 0.0 {
                errors.push((
                    "battery_extra_capacities_kwh",
                    format!(
                        "The extra batteries ({extras_kwh} kWh) must be smaller than control.battery_capacity_kwh ({} kWh)",
                        self.control.battery_capacity_kwh
                    ),
                ));
            }
        }
        errors
    }

    /// Clear an inverter's `battery_extra_*` settings that do not validate, with a WARN, so the
    /// add-on starts on the master's own SOC instead of failing (PR #647 N5). Returns the ids of
    /// the inverters whose extras were dropped.
    pub fn drop_invalid_battery_extras(&mut self) -> Vec<String> {
        let invalid: Vec<(usize, Vec<String>)> = self
            .inverters
            .iter()
            .enumerate()
            .map(|(idx, inverter)| {
                let errors = self.battery_extra_errors(inverter);
                (idx, errors.into_iter().map(|(_, e)| e).collect::<Vec<_>>())
            })
            .filter(|(_, errors)| !errors.is_empty())
            .collect();
        let mut dropped = Vec::new();
        for (idx, errors) in invalid {
            let inverter = &mut self.inverters[idx];
            warn!(
                "Inverter '{}': battery_extra_prefixes / battery_extra_capacities_kwh ignored, the SOC is the inverter's own: {}",
                inverter.id,
                errors.join("; ")
            );
            inverter.battery_extra_prefixes.clear();
            inverter.battery_extra_capacities_kwh.clear();
            inverter.battery_extras_dropped = true;
            dropped.push(inverter.id.clone());
        }
        dropped
    }

    /// The first inverter id that another inverter also has, compared trimmed as the control
    /// map keys them (scan #15): the later entry would otherwise win the control prefix
    fn duplicate_inverter_id(&self) -> Option<String> {
        let mut seen: Vec<&str> = Vec::new();
        for inverter in &self.inverters {
            let id = inverter.id.trim();
            if seen.contains(&id) {
                return Some(id.to_owned());
            }
            seen.push(id);
        }
        None
    }

    pub fn validate_detailed(&self) -> ValidationResult {
        let mut result = ValidationResult::success();

        // Validate inverters
        if self.inverters.is_empty() {
            result.add_error(
                "inverters",
                "Configuration must include at least one inverter",
            );
            return result; // Early return if no inverters
        }
        if let Some(id) = self.duplicate_inverter_id() {
            result.add_error(
                "inverters",
                format!("Inverter id '{id}' is used by more than one inverter"),
            );
        }

        for (idx, inverter) in self.inverters.iter().enumerate() {
            let prefix = format!("inverters[{idx}]");

            if inverter.id.is_empty() {
                result.add_error(format!("{prefix}.id"), "Inverter ID cannot be empty");
            }
            if inverter.entity_prefix.is_empty() {
                result.add_error(
                    format!("{prefix}.entity_prefix"),
                    "Entity prefix cannot be empty",
                );
            }
            for extra in Self::pv_extra_prefixes(inverter) {
                if let Some(error) = self.pv_extra_prefix_error(&extra) {
                    result.add_error(format!("{prefix}.pv_extra_prefixes"), error);
                }
            }
            for (field, error) in self.battery_extra_errors(inverter) {
                result.add_error(format!("{prefix}.{field}"), error);
            }

            // Validate topology relationships
            match inverter.topology.as_str() {
                "master" => {
                    if inverter.slaves.is_none() || inverter.slaves.as_ref().unwrap().is_empty() {
                        result.add_error(
                            format!("{prefix}.slaves"),
                            "Master inverter must have at least one slave configured",
                        );
                    }
                }
                "slave" => {
                    if inverter.master.is_none() {
                        result.add_error(
                            format!("{prefix}.master"),
                            "Slave inverter must have a master configured",
                        );
                    }
                }
                "independent" => {}
                _ => {
                    result.add_error(
                        format!("{prefix}.topology"),
                        format!(
                            "Invalid topology '{}' (must be: independent, master, or slave)",
                            inverter.topology
                        ),
                    );
                }
            }
        }

        // Validate pricing
        if self.pricing.spot_price_entity.is_empty() {
            result.add_error(
                "pricing.spot_price_entity",
                "Spot price entity cannot be empty",
            );
        }

        if fluxion_adapters::price_fallback::parse_check_time(
            &self.pricing.tomorrow_prices_check_time,
        )
        .is_none()
        {
            result.add_error(
                "pricing.tomorrow_prices_check_time",
                format!(
                    "Must be HH:MM, got '{}'",
                    self.pricing.tomorrow_prices_check_time
                ),
            );
        }

        // Validate fixed prices
        if !self.pricing.fixed_buy_prices.is_empty()
            && self.pricing.fixed_buy_prices.len() != 24
            && self.pricing.fixed_buy_prices.len() != 96
        {
            result.add_error(
                "pricing.fixed_buy_prices",
                format!(
                    "Must have 24 (hourly) or 96 (15-min) values, got {}",
                    self.pricing.fixed_buy_prices.len()
                ),
            );
        }
        if !self.pricing.fixed_sell_prices.is_empty()
            && self.pricing.fixed_sell_prices.len() != 24
            && self.pricing.fixed_sell_prices.len() != 96
        {
            result.add_error(
                "pricing.fixed_sell_prices",
                format!(
                    "Must have 24 (hourly) or 96 (15-min) values, got {}",
                    self.pricing.fixed_sell_prices.len()
                ),
            );
        }

        // Validate control parameters
        // CRITICAL: maximum_export_power_w must be set correctly to avoid grid penalties
        if self.control.maximum_export_power_w == 0 {
            result.add_error(
                "control.maximum_export_power_w",
                "CRITICAL: Maximum export power must be configured! Using wrong value can result in heavy penalties for exceeding your allowed grid export limit. Set this to your contracted maximum export power in watts.",
            );
        }

        if self.control.min_battery_soc < 0.0 || self.control.min_battery_soc > 100.0 {
            result.add_error("control.min_battery_soc", "Must be between 0 and 100");
        }
        if self.control.max_battery_soc < 0.0 || self.control.max_battery_soc > 100.0 {
            result.add_error("control.max_battery_soc", "Must be between 0 and 100");
        }
        if self.control.min_battery_soc >= self.control.max_battery_soc {
            result.add_error(
                "control.min_battery_soc",
                "Must be less than max_battery_soc",
            );
        }

        // Validate battery economic parameters
        if self.control.battery_capacity_kwh <= 0.0 {
            result.add_error("control.battery_capacity_kwh", "Must be positive");
        }
        if self.control.battery_wear_cost_czk_per_kwh < 0.0 {
            result.add_error(
                "control.battery_wear_cost_czk_per_kwh",
                "Must be non-negative",
            );
        }
        if self.control.battery_efficiency <= 0.0 || self.control.battery_efficiency > 1.0 {
            result.add_error("control.battery_efficiency", "Must be between 0.0 and 1.0");
        }

        // Validate mode change interval
        if self.control.min_mode_change_interval_secs < 60 {
            result.add_error(
                "control.min_mode_change_interval_secs",
                "Must be at least 60 seconds (1 minute)",
            );
        }
        if self.control.min_mode_change_interval_secs > 3600 {
            result.add_warning(
                "control.min_mode_change_interval_secs",
                format!(
                    "Value is very high ({}s), consider reducing",
                    self.control.min_mode_change_interval_secs
                ),
            );
        }

        // Validate force operation hours
        if self.control.force_charge_hours == 0 {
            result.add_warning(
                "control.force_charge_hours",
                "No charging will be scheduled",
            );
        }
        if self.control.force_discharge_hours == 0 {
            result.add_warning(
                "control.force_discharge_hours",
                "No discharging will be scheduled",
            );
        }

        // Validate system
        if self.system.update_interval_secs < 10 {
            result.add_error("system.update_interval_secs", "Must be at least 10 seconds");
        }
        if self.system.update_interval_secs > 600 {
            result.add_warning(
                "system.update_interval_secs",
                format!(
                    "Value is very high ({}s), consider reducing",
                    self.system.update_interval_secs
                ),
            );
        }

        result
    }

    /// Validate configuration (returns simple Result for backward compatibility)
    pub fn validate(&self) -> Result<()> {
        // Validate at least one inverter
        if self.inverters.is_empty() {
            anyhow::bail!("Configuration must include at least one inverter");
        }

        // Startup keeps running (scan #15): the add-on overlay and the control map both use the
        // last entry with this id, so they agree; the web UI refuses a duplicate on save
        if let Some(id) = self.duplicate_inverter_id() {
            error!(
                "Inverter id {:?} is used by more than one inverter; the last entry with it is used",
                id
            );
        }

        // Validate inverter configs
        for (idx, inverter) in self.inverters.iter().enumerate() {
            if inverter.id.is_empty() {
                anyhow::bail!("Inverter {} has empty ID", idx);
            }
            if inverter.entity_prefix.is_empty() {
                anyhow::bail!("Inverter '{}' has empty entity_prefix", inverter.id);
            }
            for extra in Self::pv_extra_prefixes(inverter) {
                if let Some(error) = self.pv_extra_prefix_error(&extra) {
                    anyhow::bail!("Inverter '{}': {}", inverter.id, error);
                }
            }
            if let Some((_, error)) = self.battery_extra_errors(inverter).into_iter().next() {
                anyhow::bail!("Inverter '{}': {}", inverter.id, error);
            }

            // Validate topology relationships
            match inverter.topology.as_str() {
                "master" => {
                    if inverter.slaves.is_none() || inverter.slaves.as_ref().unwrap().is_empty() {
                        anyhow::bail!(
                            "Inverter '{}' is configured as master but has no slaves",
                            inverter.id
                        );
                    }
                }
                "slave" => {
                    if inverter.master.is_none() {
                        anyhow::bail!(
                            "Inverter '{}' is configured as slave but has no master",
                            inverter.id
                        );
                    }
                }
                "independent" => {}
                _ => {
                    anyhow::bail!(
                        "Inverter '{}' has invalid topology: '{}' (must be: independent, master, or slave)",
                        inverter.id,
                        inverter.topology
                    );
                }
            }
        }

        // Validate pricing
        if self.pricing.spot_price_entity.is_empty() {
            anyhow::bail!("spot_price_entity cannot be empty");
        }

        // Validate fixed prices (must be 24 or 96 values)
        if !self.pricing.fixed_buy_prices.is_empty()
            && self.pricing.fixed_buy_prices.len() != 24
            && self.pricing.fixed_buy_prices.len() != 96
        {
            anyhow::bail!(
                "fixed_buy_prices must have 24 (hourly) or 96 (15-min) values, got {}",
                self.pricing.fixed_buy_prices.len()
            );
        }
        if !self.pricing.fixed_sell_prices.is_empty()
            && self.pricing.fixed_sell_prices.len() != 24
            && self.pricing.fixed_sell_prices.len() != 96
        {
            anyhow::bail!(
                "fixed_sell_prices must have 24 (hourly) or 96 (15-min) values, got {}",
                self.pricing.fixed_sell_prices.len()
            );
        }

        // Validate control parameters
        // CRITICAL: maximum_export_power_w must be set correctly to avoid grid penalties
        if self.control.maximum_export_power_w == 0 {
            anyhow::bail!(
                "\n\n🚨 CRITICAL CONFIGURATION ERROR 🚨\n\n\
                maximum_export_power_w is not configured!\n\n\
                You MUST set this value to your contracted maximum grid export power (in watts).\n\
                Using an incorrect value can result in HEAVY FINANCIAL PENALTIES for exceeding\n\
                your allowed export limit.\n\n\
                Example: If your contract allows 10 kW export, set maximum_export_power_w: 10000\n\n\
                Please configure this value in the Home Assistant addon options and restart.\n"
            );
        }

        if self.control.min_battery_soc < 0.0 || self.control.min_battery_soc > 100.0 {
            anyhow::bail!("min_battery_soc must be between 0 and 100");
        }
        if self.control.max_battery_soc < 0.0 || self.control.max_battery_soc > 100.0 {
            anyhow::bail!("max_battery_soc must be between 0 and 100");
        }
        if self.control.min_battery_soc >= self.control.max_battery_soc {
            anyhow::bail!("min_battery_soc must be less than max_battery_soc");
        }

        // Validate battery economic parameters
        if self.control.battery_capacity_kwh <= 0.0 {
            anyhow::bail!("battery_capacity_kwh must be positive");
        }
        if self.control.max_battery_charge_rate_kw <= 0.0 {
            anyhow::bail!("max_battery_charge_rate_kw must be positive");
        }
        if self.control.battery_wear_cost_czk_per_kwh < 0.0 {
            anyhow::bail!("battery_wear_cost_czk_per_kwh must be non-negative");
        }
        if self.control.battery_efficiency <= 0.0 || self.control.battery_efficiency > 1.0 {
            anyhow::bail!("battery_efficiency must be between 0.0 and 1.0");
        }

        // Validate mode change interval
        if self.control.min_mode_change_interval_secs < 60 {
            anyhow::bail!("min_mode_change_interval_secs must be at least 60 seconds (1 minute)");
        }
        if self.control.min_mode_change_interval_secs > 3600 {
            warn!(
                "min_mode_change_interval_secs is very high ({}s), consider reducing",
                self.control.min_mode_change_interval_secs
            );
        }

        if self.control.force_charge_hours == 0 {
            warn!("force_charge_hours is 0 - no charging will be scheduled");
        }
        if self.control.force_discharge_hours == 0 {
            warn!("force_discharge_hours is 0 - no discharging will be scheduled");
        }

        // Note: charge planning parameters (max_battery_charge_rate_kw, evening_target_soc, evening_peak_start_hour)
        // use serde defaults and are validated by the core scheduler

        // Validate system
        if self.system.update_interval_secs < 10 {
            anyhow::bail!("update_interval_secs must be at least 10 seconds");
        }
        if self.system.update_interval_secs > 600 {
            warn!(
                "update_interval_secs is very high ({}s), consider reducing",
                self.system.update_interval_secs
            );
        }

        Ok(())
    }
}

#[cfg(test)]
impl AppConfig {
    /// Get update interval as Duration (test helper)
    pub fn update_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.system.update_interval_secs)
    }

    /// Check if running in debug mode (test helper)
    pub fn is_debug_mode(&self) -> bool {
        self.system.debug_mode
    }
}

/// Convert AppConfig to fluxion_core::SystemConfig
impl From<AppConfig> for fluxion_core::SystemConfig {
    fn from(app_config: AppConfig) -> Self {
        // Parse currency string, default to EUR if invalid
        let display_currency = match app_config.system.display_currency.to_uppercase().as_str() {
            "EUR" => fluxion_core::Currency::EUR,
            "USD" => fluxion_core::Currency::USD,
            "CZK" => fluxion_core::Currency::CZK,
            _ => {
                tracing::warn!(
                    "Invalid display_currency '{}', defaulting to EUR",
                    app_config.system.display_currency
                );
                fluxion_core::Currency::EUR
            }
        };

        fluxion_core::SystemConfig {
            inverters: app_config
                .inverters
                .iter()
                .map(|inv| fluxion_core::InverterConfig {
                    id: inv.id.clone(),
                    inverter_type: inv.inverter_type,
                    entity_prefix: inv.entity_prefix.clone(),
                    control_entity_prefix: inv.control_entity_prefix.trim().to_owned(),
                    topology: match inv.topology.as_str() {
                        "master" => fluxion_core::InverterTopology::Master {
                            slave_ids: inv.slaves.clone().unwrap_or_default(),
                        },
                        "slave" => fluxion_core::InverterTopology::Slave {
                            master_id: inv.master.clone().unwrap_or_default(),
                        },
                        _ => fluxion_core::InverterTopology::Independent,
                    },
                    pv_extra_prefixes: AppConfig::pv_extra_prefixes(inv),
                })
                .collect(),
            pricing_config: fluxion_core::PricingConfig {
                spot_price_entity: app_config.pricing.spot_price_entity,
                tomorrow_price_entity: app_config.pricing.tomorrow_price_entity,
                buy_price_entity: app_config
                    .pricing
                    .buy_price_entity
                    .filter(|entity| !entity.trim().is_empty()),
                use_spot_prices_to_buy: app_config.pricing.use_spot_prices_to_buy,
                use_spot_prices_to_sell: app_config.pricing.use_spot_prices_to_sell,
                fixed_buy_price_czk: if app_config.pricing.fixed_buy_prices.len() == 1 {
                    fluxion_core::PriceSchedule::Flat(app_config.pricing.fixed_buy_prices[0])
                } else if !app_config.pricing.fixed_buy_prices.is_empty() {
                    // If we have 96 values, we should probably downsample or handle it,
                    // but for now let's just take the first 24 if it's > 24 to match hourly expectation
                    // or just pass it all if PriceSchedule is robust.
                    // Given PriceSchedule expects hourly for now, let's take every 4th if len == 96
                    if app_config.pricing.fixed_buy_prices.len() == 96 {
                        let hourly: Vec<f32> = app_config
                            .pricing
                            .fixed_buy_prices
                            .iter()
                            .step_by(4)
                            .copied()
                            .collect();
                        fluxion_core::PriceSchedule::Hourly(hourly)
                    } else {
                        fluxion_core::PriceSchedule::Hourly(
                            app_config.pricing.fixed_buy_prices.clone(),
                        )
                    }
                } else {
                    fluxion_core::PriceSchedule::Flat(5.00)
                },
                fixed_sell_price_czk: if app_config.pricing.fixed_sell_prices.len() == 1 {
                    fluxion_core::PriceSchedule::Flat(app_config.pricing.fixed_sell_prices[0])
                } else if !app_config.pricing.fixed_sell_prices.is_empty() {
                    if app_config.pricing.fixed_sell_prices.len() == 96 {
                        let hourly: Vec<f32> = app_config
                            .pricing
                            .fixed_sell_prices
                            .iter()
                            .step_by(4)
                            .copied()
                            .collect();
                        fluxion_core::PriceSchedule::Hourly(hourly)
                    } else {
                        fluxion_core::PriceSchedule::Hourly(
                            app_config.pricing.fixed_sell_prices.clone(),
                        )
                    }
                } else {
                    fluxion_core::PriceSchedule::Flat(2.00)
                },
                spot_buy_fee_czk: app_config.pricing.spot_buy_fee,
                spot_sell_fee_czk: app_config.pricing.spot_sell_fee,
                hdo_sensor_entity: app_config.pricing.hdo_sensor_entity,
                hdo_low_tariff_czk: app_config.pricing.hdo_low_tariff_czk,
                hdo_high_tariff_czk: app_config.pricing.hdo_high_tariff_czk,
            },
            control_config: fluxion_core::ControlConfig {
                force_charge_hours: app_config.control.force_charge_hours,
                force_discharge_hours: app_config.control.force_discharge_hours,
                min_battery_soc: app_config.control.min_battery_soc,
                max_battery_soc: app_config.control.max_battery_soc,
                maximum_export_power_w: app_config.control.maximum_export_power_w,
                battery_capacity_kwh: app_config.control.battery_capacity_kwh,
                battery_wear_cost_czk_per_kwh: app_config.control.battery_wear_cost_czk_per_kwh,
                battery_efficiency: app_config.control.battery_efficiency,
                min_mode_change_interval_secs: app_config.control.min_mode_change_interval_secs,
                average_household_load_kw: app_config.control.average_household_load_kw,
                planner_load_margin: app_config.control.planner_load_margin,
                hardware_min_battery_soc: app_config.control.hardware_min_battery_soc,
                grid_export_fee_czk_per_kwh: 0.5, // Fixed export fee (TODO: make configurable)
                max_battery_charge_rate_kw: app_config.control.max_battery_charge_rate_kw,
                evening_target_soc: app_config
                    .strategies
                    .winter_adaptive
                    .daily_charging_target_soc,
                evening_peak_start_hour: 17, // Default value
                min_consecutive_force_blocks: app_config.control.min_consecutive_force_blocks,
                default_battery_mode: match app_config
                    .control
                    .default_battery_mode
                    .to_uppercase()
                    .as_str()
                {
                    "BACKUPMODE" | "BACKUP" | "BACK_UP_MODE" => {
                        fluxion_core::InverterOperationMode::BackUpMode
                    }
                    "NOCHARGENODISCHARGE" | "NO_CHARGE_NO_DISCHARGE" => {
                        fluxion_core::InverterOperationMode::NoChargeNoDischarge
                    }
                    _ => fluxion_core::InverterOperationMode::SelfUse, // Default or "SELFUSE"
                },
                export_curtailment_enabled: app_config.control.export_curtailment_enabled,
                export_curtail_at_or_below_czk: app_config.control.export_curtail_at_or_below_czk,
                export_limit_hard_cap_w: app_config.control.export_limit_hard_cap_w,
                main_breaker_a: app_config.control.main_breaker_a,
                export_limit_min_w: app_config.control.export_limit_min_w,
                force_discharge_enabled: app_config.control.force_discharge_enabled,
                hold_pv_to_battery: app_config.control.hold_pv_to_battery,
                auto_unlock_inverter: app_config.control.auto_unlock_inverter,
                hot_standby_entity: app_config
                    .control
                    .hot_standby_entity
                    .clone()
                    .filter(|e| !e.trim().is_empty()),
                ensure_hot_standby: app_config.control.ensure_hot_standby,
                mode_control_enabled: app_config.control.mode_control_enabled,
                vpp_direct_enabled: app_config.control.vpp_direct_enabled,
                vpp_direct_path: app_config.control.vpp_direct_path.clone(),
                vpp_no_mode8: app_config.control.vpp_no_mode8.clone(),
            },
            system_config: fluxion_core::SystemSettingsConfig {
                update_interval_secs: app_config.system.update_interval_secs,
                debug_mode: app_config.system.debug_mode,
                display_currency,
                language: app_config.system.language,
                timezone: app_config.system.timezone,
                display_timezone: app_config.system.display_timezone,
            },
            strategies_config: fluxion_core::StrategiesConfigCore {
                winter_adaptive: fluxion_core::WinterAdaptiveConfigCore {
                    enabled: app_config.strategies.winter_adaptive.enabled,
                    priority: app_config.strategies.winter_adaptive.priority,
                    ema_period_days: app_config.strategies.winter_adaptive.ema_period_days,
                    min_solar_percentage: app_config
                        .strategies
                        .winter_adaptive
                        .min_solar_percentage,
                    daily_charging_target_soc: app_config
                        .strategies
                        .winter_adaptive
                        .daily_charging_target_soc,
                    conservation_threshold_soc: app_config
                        .strategies
                        .winter_adaptive
                        .conservation_threshold_soc,
                    top_expensive_blocks: app_config
                        .strategies
                        .winter_adaptive
                        .top_expensive_blocks,
                    tomorrow_preservation_threshold: app_config
                        .strategies
                        .winter_adaptive
                        .tomorrow_preservation_threshold,
                    grid_export_price_threshold: app_config
                        .strategies
                        .winter_adaptive
                        .grid_export_price_threshold,
                    min_soc_for_export: app_config.strategies.winter_adaptive.min_soc_for_export,
                    export_trigger_multiplier: app_config
                        .strategies
                        .winter_adaptive
                        .export_trigger_multiplier,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive
                        .negative_price_handling_enabled,
                    charge_on_negative_even_if_full: app_config
                        .strategies
                        .winter_adaptive
                        .charge_on_negative_even_if_full,
                    historical_daily_consumption: Vec::new(),
                },
                winter_adaptive_v2: fluxion_core::WinterAdaptiveV2ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v2.enabled,
                    priority: app_config.strategies.winter_adaptive_v2.priority,
                    daily_charging_target_soc: app_config
                        .strategies
                        .winter_adaptive_v2
                        .daily_charging_target_soc,
                },
                winter_adaptive_v3: fluxion_core::WinterAdaptiveV3ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v3.enabled,
                    priority: app_config.strategies.winter_adaptive_v3.priority,
                    daily_charging_target_soc: app_config
                        .strategies
                        .winter_adaptive_v3
                        .daily_charging_target_soc,
                    hdo_sensor_entity: app_config
                        .strategies
                        .winter_adaptive_v3
                        .hdo_sensor_entity
                        .clone(),
                    hdo_low_tariff_czk: app_config.strategies.winter_adaptive_v3.hdo_low_tariff_czk,
                    hdo_high_tariff_czk: app_config
                        .strategies
                        .winter_adaptive_v3
                        .hdo_high_tariff_czk,
                    winter_discharge_min_soc: app_config
                        .strategies
                        .winter_adaptive_v3
                        .winter_discharge_min_soc,
                    top_discharge_blocks_per_day: app_config
                        .strategies
                        .winter_adaptive_v3
                        .top_discharge_blocks_per_day,
                    discharge_arbitrage_buffer: app_config
                        .strategies
                        .winter_adaptive_v3
                        .discharge_arbitrage_buffer,
                },
                winter_adaptive_v4: fluxion_core::WinterAdaptiveV4ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v4.enabled,
                    priority: app_config.strategies.winter_adaptive_v4.priority,
                    target_battery_soc: app_config.strategies.winter_adaptive_v4.target_battery_soc,
                    hdo_sensor_entity: app_config
                        .strategies
                        .winter_adaptive_v4
                        .hdo_sensor_entity
                        .clone(),
                    hdo_low_tariff_czk: app_config.strategies.winter_adaptive_v4.hdo_low_tariff_czk,
                    hdo_high_tariff_czk: app_config
                        .strategies
                        .winter_adaptive_v4
                        .hdo_high_tariff_czk,
                    discharge_blocks_per_day: app_config
                        .strategies
                        .winter_adaptive_v4
                        .discharge_blocks_per_day,
                    min_discharge_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v4
                        .min_discharge_spread_czk,
                },
                winter_adaptive_v5: fluxion_core::WinterAdaptiveV5ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v5.enabled,
                    priority: app_config.strategies.winter_adaptive_v5.priority,
                    target_battery_soc: app_config.strategies.winter_adaptive_v5.target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v5.min_discharge_soc,
                    hdo_sensor_entity: app_config
                        .strategies
                        .winter_adaptive_v5
                        .hdo_sensor_entity
                        .clone(),
                    hdo_low_tariff_czk: app_config.strategies.winter_adaptive_v5.hdo_low_tariff_czk,
                    hdo_high_tariff_czk: app_config
                        .strategies
                        .winter_adaptive_v5
                        .hdo_high_tariff_czk,
                    cheap_block_percentile: app_config
                        .strategies
                        .winter_adaptive_v5
                        .cheap_block_percentile,
                    expensive_block_percentile: app_config
                        .strategies
                        .winter_adaptive_v5
                        .expensive_block_percentile,
                    min_discharge_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v5
                        .min_discharge_spread_czk,
                    safety_margin_pct: app_config.strategies.winter_adaptive_v5.safety_margin_pct,
                },
                winter_adaptive_v7: fluxion_core::WinterAdaptiveV7ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v7.enabled,
                    priority: app_config.strategies.winter_adaptive_v7.priority,
                    target_battery_soc: app_config.strategies.winter_adaptive_v7.target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v7.min_discharge_soc,
                    min_cycle_profit_czk: app_config
                        .strategies
                        .winter_adaptive_v7
                        .min_cycle_profit_czk,
                    valley_threshold_std_dev: app_config
                        .strategies
                        .winter_adaptive_v7
                        .valley_threshold_std_dev,
                    peak_threshold_std_dev: app_config
                        .strategies
                        .winter_adaptive_v7
                        .peak_threshold_std_dev,
                    min_export_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v7
                        .min_export_spread_czk,
                    min_soc_after_export: app_config
                        .strategies
                        .winter_adaptive_v7
                        .min_soc_after_export,
                    avg_consumption_per_block_kwh: app_config
                        .strategies
                        .winter_adaptive_v7
                        .avg_consumption_per_block_kwh,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive_v7
                        .negative_price_handling_enabled,
                    battery_round_trip_efficiency: app_config
                        .strategies
                        .winter_adaptive_v7
                        .battery_round_trip_efficiency,
                    solar_aware_charging_enabled: app_config
                        .strategies
                        .winter_adaptive_v7
                        .solar_aware_charging_enabled,
                    min_grid_charge_blocks: app_config
                        .strategies
                        .winter_adaptive_v7
                        .min_grid_charge_blocks,
                    opportunistic_charge_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v7
                        .opportunistic_charge_threshold_czk,
                },
                winter_adaptive_v8: fluxion_core::WinterAdaptiveV8ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v8.enabled,
                    priority: app_config.strategies.winter_adaptive_v8.priority,
                    target_battery_soc: app_config.strategies.winter_adaptive_v8.target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v8.min_discharge_soc,
                    top_discharge_blocks_count: app_config
                        .strategies
                        .winter_adaptive_v8
                        .top_discharge_blocks_count,
                    min_discharge_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v8
                        .min_discharge_spread_czk,
                    battery_round_trip_efficiency: app_config
                        .strategies
                        .winter_adaptive_v8
                        .battery_round_trip_efficiency,
                    cheap_block_percentile: app_config
                        .strategies
                        .winter_adaptive_v8
                        .cheap_block_percentile,
                    avg_consumption_per_block_kwh: app_config
                        .strategies
                        .winter_adaptive_v8
                        .avg_consumption_per_block_kwh,
                    min_export_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v8
                        .min_export_spread_czk,
                    min_soc_after_export: app_config
                        .strategies
                        .winter_adaptive_v8
                        .min_soc_after_export,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive_v8
                        .negative_price_handling_enabled,
                    // Solar-aware charging config
                    solar_aware_charging_enabled: app_config
                        .strategies
                        .winter_adaptive_v8
                        .solar_aware_charging_enabled,
                    min_grid_charge_blocks: app_config
                        .strategies
                        .winter_adaptive_v8
                        .min_grid_charge_blocks,
                    opportunistic_charge_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v8
                        .opportunistic_charge_threshold_czk,
                    solar_capacity_reservation_factor: app_config
                        .strategies
                        .winter_adaptive_v8
                        .solar_capacity_reservation_factor,
                    min_solar_for_reduction_kwh: app_config
                        .strategies
                        .winter_adaptive_v8
                        .min_solar_for_reduction_kwh,
                },
                winter_adaptive_v9: fluxion_core::WinterAdaptiveV9ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v9.enabled,
                    priority: app_config.strategies.winter_adaptive_v9.priority,
                    target_battery_soc: app_config.strategies.winter_adaptive_v9.target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v9.min_discharge_soc,
                    morning_peak_start_hour: app_config
                        .strategies
                        .winter_adaptive_v9
                        .morning_peak_start_hour,
                    morning_peak_end_hour: app_config
                        .strategies
                        .winter_adaptive_v9
                        .morning_peak_end_hour,
                    target_soc_after_morning_peak: app_config
                        .strategies
                        .winter_adaptive_v9
                        .target_soc_after_morning_peak,
                    morning_peak_consumption_per_block_kwh: app_config
                        .strategies
                        .winter_adaptive_v9
                        .morning_peak_consumption_per_block_kwh,
                    solar_threshold_kwh: app_config
                        .strategies
                        .winter_adaptive_v9
                        .solar_threshold_kwh,
                    solar_confidence_factor: app_config
                        .strategies
                        .winter_adaptive_v9
                        .solar_confidence_factor,
                    min_arbitrage_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v9
                        .min_arbitrage_spread_czk,
                    cheap_block_percentile: app_config
                        .strategies
                        .winter_adaptive_v9
                        .cheap_block_percentile,
                    top_discharge_blocks_count: app_config
                        .strategies
                        .winter_adaptive_v9
                        .top_discharge_blocks_count,
                    min_export_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v9
                        .min_export_spread_czk,
                    min_soc_after_export: app_config
                        .strategies
                        .winter_adaptive_v9
                        .min_soc_after_export,
                    battery_round_trip_efficiency: app_config
                        .strategies
                        .winter_adaptive_v9
                        .battery_round_trip_efficiency,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive_v9
                        .negative_price_handling_enabled,
                    min_overnight_charge_blocks: app_config
                        .strategies
                        .winter_adaptive_v9
                        .min_overnight_charge_blocks,
                    opportunistic_charge_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v9
                        .opportunistic_charge_threshold_czk,
                },
                winter_reserve: fluxion_core::WinterReserveConfigCore {
                    enabled: app_config.strategies.winter_reserve.enabled,
                    priority: app_config.strategies.winter_reserve.priority,
                    min_arbitrage_profit_czk: app_config
                        .strategies
                        .winter_reserve
                        .min_arbitrage_profit_czk,
                    insane_price_multiplier: app_config
                        .strategies
                        .winter_reserve
                        .insane_price_multiplier,
                    cheap_percentile: app_config.strategies.winter_reserve.cheap_percentile,
                    load_safety_factor: app_config.strategies.winter_reserve.load_safety_factor,
                    pv_confidence: app_config.strategies.winter_reserve.pv_confidence,
                    min_mode_benefit_czk: app_config.strategies.winter_reserve.min_mode_benefit_czk,
                    mode_switch_min_benefit_czk: app_config
                        .strategies
                        .winter_reserve
                        .mode_switch_min_benefit_czk,
                    direction_reversal_cost_czk: app_config
                        .strategies
                        .winter_reserve
                        .direction_reversal_cost_czk,
                    export_window_continuity_pct: app_config
                        .strategies
                        .winter_reserve
                        .export_window_continuity_pct,
                    export_selection: app_config.strategies.winter_reserve.export_selection,
                    daily_export_hours: app_config.strategies.winter_reserve.daily_export_hours,
                    soc_resolution_pct: app_config.strategies.winter_reserve.soc_resolution_pct,
                    export_floor_until_cheap: app_config
                        .strategies
                        .winter_reserve
                        .export_floor_until_cheap,
                    cautious_pv_mae_pct: app_config.strategies.winter_reserve.cautious_pv_mae_pct,
                    cautious_pv_off_pct: app_config.strategies.winter_reserve.cautious_pv_off_pct,
                    cautious_pv_fallback_months: app_config
                        .strategies
                        .winter_reserve
                        .cautious_pv_fallback_months
                        .clone(),
                    low_tariff_fill_months: app_config
                        .strategies
                        .winter_reserve
                        .low_tariff_fill_months
                        .clone(),
                },
                winter_adaptive_v10: fluxion_core::WinterAdaptiveV10ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v10.enabled,
                    priority: app_config.strategies.winter_adaptive_v10.priority,
                    target_battery_soc: app_config
                        .strategies
                        .winter_adaptive_v10
                        .target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v10.min_discharge_soc,
                    battery_round_trip_efficiency: app_config
                        .strategies
                        .winter_adaptive_v10
                        .battery_round_trip_efficiency,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive_v10
                        .negative_price_handling_enabled,
                    opportunistic_charge_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v10
                        .opportunistic_charge_threshold_czk,
                    min_export_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v10
                        .min_export_spread_czk,
                    min_soc_after_export: app_config
                        .strategies
                        .winter_adaptive_v10
                        .min_soc_after_export,
                    solar_threshold_kwh: app_config
                        .strategies
                        .winter_adaptive_v10
                        .solar_threshold_kwh,
                    solar_confidence_factor: app_config
                        .strategies
                        .winter_adaptive_v10
                        .solar_confidence_factor,
                    min_savings_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v10
                        .min_savings_threshold_czk,
                },
                winter_adaptive_v20: fluxion_core::WinterAdaptiveV20ConfigCore {
                    enabled: app_config.strategies.winter_adaptive_v20.enabled,
                    priority: app_config.strategies.winter_adaptive_v20.priority,
                    target_battery_soc: app_config
                        .strategies
                        .winter_adaptive_v20
                        .target_battery_soc,
                    min_discharge_soc: app_config.strategies.winter_adaptive_v20.min_discharge_soc,
                    battery_round_trip_efficiency: app_config
                        .strategies
                        .winter_adaptive_v20
                        .battery_round_trip_efficiency,
                    negative_price_handling_enabled: app_config
                        .strategies
                        .winter_adaptive_v20
                        .negative_price_handling_enabled,
                    opportunistic_charge_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v20
                        .opportunistic_charge_threshold_czk,
                    min_export_spread_czk: app_config
                        .strategies
                        .winter_adaptive_v20
                        .min_export_spread_czk,
                    min_soc_after_export: app_config
                        .strategies
                        .winter_adaptive_v20
                        .min_soc_after_export,
                    solar_threshold_kwh: app_config
                        .strategies
                        .winter_adaptive_v20
                        .solar_threshold_kwh,
                    solar_confidence_factor: app_config
                        .strategies
                        .winter_adaptive_v20
                        .solar_confidence_factor,
                    min_savings_threshold_czk: app_config
                        .strategies
                        .winter_adaptive_v20
                        .min_savings_threshold_czk,
                    volatile_cv_threshold: app_config
                        .strategies
                        .winter_adaptive_v20
                        .volatile_cv_threshold,
                    expensive_level_threshold: app_config
                        .strategies
                        .winter_adaptive_v20
                        .expensive_level_threshold,
                    high_solar_ratio_threshold: app_config
                        .strategies
                        .winter_adaptive_v20
                        .high_solar_ratio_threshold,
                    low_solar_ratio_threshold: app_config
                        .strategies
                        .winter_adaptive_v20
                        .low_solar_ratio_threshold,
                    tomorrow_expensive_ratio: app_config
                        .strategies
                        .winter_adaptive_v20
                        .tomorrow_expensive_ratio,
                    tomorrow_cheap_ratio: app_config
                        .strategies
                        .winter_adaptive_v20
                        .tomorrow_cheap_ratio,
                    negative_price_fraction_threshold: app_config
                        .strategies
                        .winter_adaptive_v20
                        .negative_price_fraction_threshold,
                },
                winter_peak_discharge: fluxion_core::WinterPeakDischargeConfigCore {
                    enabled: app_config.strategies.winter_peak_discharge.enabled,
                    priority: app_config.strategies.winter_peak_discharge.priority,
                    min_spread_czk: app_config.strategies.winter_peak_discharge.min_spread_czk,
                    min_soc_to_start: app_config.strategies.winter_peak_discharge.min_soc_to_start,
                    min_soc_target: app_config.strategies.winter_peak_discharge.min_soc_target,
                    solar_window_start_hour: app_config
                        .strategies
                        .winter_peak_discharge
                        .solar_window_start_hour,
                    solar_window_end_hour: app_config
                        .strategies
                        .winter_peak_discharge
                        .solar_window_end_hour,
                    min_hours_to_solar: app_config
                        .strategies
                        .winter_peak_discharge
                        .min_hours_to_solar,
                },
                solar_aware_charging: fluxion_core::SolarAwareChargingConfigCore {
                    enabled: app_config.strategies.solar_aware_charging.enabled,
                    priority: app_config.strategies.solar_aware_charging.priority,
                    solar_window_start_hour: app_config
                        .strategies
                        .solar_aware_charging
                        .solar_window_start_hour,
                    solar_window_end_hour: app_config
                        .strategies
                        .solar_aware_charging
                        .solar_window_end_hour,
                    midday_max_soc: app_config.strategies.solar_aware_charging.midday_max_soc,
                    min_solar_forecast_kwh: app_config
                        .strategies
                        .solar_aware_charging
                        .min_solar_forecast_kwh,
                },
                morning_precharge: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.morning_precharge.enabled,
                    priority: app_config.strategies.morning_precharge.priority,
                },
                day_ahead_planning: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.day_ahead_planning.enabled,
                    priority: app_config.strategies.day_ahead_planning.priority,
                },
                time_aware_charge: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.time_aware_charge.enabled,
                    priority: app_config.strategies.time_aware_charge.priority,
                },
                price_arbitrage: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.price_arbitrage.enabled,
                    priority: app_config.strategies.price_arbitrage.priority,
                },
                solar_first: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.solar_first.enabled,
                    priority: app_config.strategies.solar_first.priority,
                },
                self_use: fluxion_core::StrategyEnabledConfigCore {
                    enabled: app_config.strategies.self_use.enabled,
                    priority: app_config.strategies.self_use.priority,
                },
                fixed_price_arbitrage: fluxion_core::FixedPriceArbitrageConfigCore {
                    enabled: app_config.strategies.fixed_price_arbitrage.enabled,
                    priority: app_config.strategies.fixed_price_arbitrage.priority,
                    min_profit_threshold_czk: app_config
                        .strategies
                        .fixed_price_arbitrage
                        .min_profit_threshold_czk,
                },
            },
            history: fluxion_core::ConsumptionHistoryConfig {
                consumption_entity: app_config
                    .history
                    .effective_consumption_entity(&app_config.inverters),
                solar_production_entity: app_config.history.effective_solar_production_entity(),
                house_load_power_entity: app_config
                    .history
                    .house_load_power_entity
                    .filter(|entity| !entity.trim().is_empty())
                    .or_else(|| {
                        app_config.inverters.first().and_then(|inv| {
                            fluxion_adapters::solax::create_entity_mapper(inv.inverter_type)
                                .get_house_load_entity(&inv.id)
                        })
                    }),
                ema_days: app_config.history.ema_days,
                seasonal_detection_days: app_config.history.seasonal_detection_days,
            },
            solar_forecast: fluxion_core::SolarForecastConfigCore {
                enabled: true, // Solar forecast is always enabled (default from SolarForecastConfigCore)
                sensor_total_today_pattern: if app_config
                    .solar_forecast
                    .sensor_total_today_pattern
                    .is_empty()
                {
                    "sensor.energy_production_today".to_string()
                } else {
                    app_config.solar_forecast.sensor_total_today_pattern
                },
                sensor_remaining_today_pattern: if app_config
                    .solar_forecast
                    .sensor_remaining_today_pattern
                    .is_empty()
                {
                    "sensor.energy_production_today_remaining".to_string()
                } else {
                    app_config.solar_forecast.sensor_remaining_today_pattern
                },
                sensor_tomorrow_pattern: if app_config
                    .solar_forecast
                    .sensor_tomorrow_pattern
                    .is_empty()
                {
                    "sensor.energy_production_tomorrow".to_string()
                } else {
                    app_config.solar_forecast.sensor_tomorrow_pattern
                },
                fetch_interval_seconds: if app_config.solar_forecast.fetch_interval_seconds == 0 {
                    60
                } else {
                    app_config.solar_forecast.fetch_interval_seconds
                },
                provider: app_config.solar_forecast.provider,
                actual_pv_power_entities: app_config.solar_forecast.actual_pv_power_entities,
                pv_forecast_correction_enabled: app_config
                    .solar_forecast
                    .pv_forecast_correction_enabled,
            },
            remote_access: fluxion_core::RemoteAccessConfigCore {
                enabled: app_config.remote_access.enabled,
            },
            notifications: fluxion_core::NotificationsConfigCore {
                daily_plan: app_config.notifications.daily_plan,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = AppConfig::default();

        assert_eq!(config.inverters.len(), 1);
        assert_eq!(config.inverters[0].id, "main_inverter");
        assert_eq!(
            config.inverters[0].inverter_type,
            fluxion_core::InverterType::Solax
        );
        assert_eq!(config.inverters[0].topology, "independent");

        assert!(config.system.debug_mode);
        assert_eq!(config.system.update_interval_secs, 60);

        // Validation should pass on default
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_empty_inverters() {
        let mut config = AppConfig::default();
        config.inverters.clear();

        assert!(config.validate().is_err());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("at least one inverter")
        );
    }

    /// Scan #15: two inverters with one id (the control map trims ids, so " main" counts too).
    /// The web validation refuses it (`validate_detailed`); startup `validate()` only logs it,
    /// so the add-on still starts (see the persistence tests for which entry wins)
    #[test]
    fn test_validate_duplicate_inverter_ids() {
        let mut config = AppConfig::default();
        let mut second = config.inverters[0].clone();
        second.id = " main_inverter".to_owned();
        second.entity_prefix = "solax_2".to_owned();
        config.inverters.push(second);

        assert!(config.validate().is_ok());
        let detailed = config.validate_detailed();
        assert!(!detailed.valid);
        assert!(
            detailed
                .errors
                .iter()
                .any(|e| e.message
                    == "Inverter id 'main_inverter' is used by more than one inverter"),
        );

        config.inverters[1].id = "second_inverter".to_owned();
        assert!(config.validate_detailed().valid);
    }

    #[test]
    fn test_validate_master_without_slaves() {
        let mut config = AppConfig::default();
        config.inverters[0].topology = "master".to_string();
        config.inverters[0].slaves = None;

        assert!(config.validate().is_err());
    }

    #[test]
    fn test_validate_slave_without_master() {
        let mut config = AppConfig::default();
        config.inverters[0].topology = "slave".to_string();
        config.inverters[0].master = None;

        assert!(config.validate().is_err());
    }

    #[test]
    fn test_validate_invalid_topology() {
        let mut config = AppConfig::default();
        config.inverters[0].topology = "invalid".to_string();

        assert!(config.validate().is_err());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("invalid topology")
        );
    }

    #[test]
    fn test_validate_invalid_soc_range() {
        let mut config = AppConfig::default();
        config.control.min_battery_soc = 80.0;
        config.control.max_battery_soc = 70.0;

        assert!(config.validate().is_err());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("min_battery_soc must be less than")
        );
    }

    #[test]
    fn test_validate_soc_out_of_range() {
        let mut config = AppConfig::default();
        config.control.min_battery_soc = -10.0;

        assert!(config.validate().is_err());

        config.control.min_battery_soc = 10.0;
        config.control.max_battery_soc = 110.0;

        assert!(config.validate().is_err());
    }

    #[test]
    fn test_validate_fixed_prices_wrong_length() {
        let mut config = AppConfig::default();
        config.pricing.fixed_buy_prices = vec![0.05; 12]; // Invalid: not 24 or 96

        assert!(config.validate().is_err());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("24 (hourly) or 96 (15-min)")
        );
    }

    #[test]
    fn test_validate_fixed_prices_valid_lengths() {
        let mut config = AppConfig::default();

        // 24 values (hourly) - valid
        config.pricing.fixed_buy_prices = vec![0.05; 24];
        config.pricing.fixed_sell_prices = vec![0.08; 24];
        assert!(config.validate().is_ok());

        // 96 values (15-min blocks) - valid
        config.pricing.fixed_buy_prices = vec![0.05; 96];
        config.pricing.fixed_sell_prices = vec![0.08; 96];
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_update_interval_too_low() {
        let mut config = AppConfig::default();
        config.system.update_interval_secs = 5;

        assert!(config.validate().is_err());
        assert!(
            config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("at least 10 seconds")
        );
    }

    #[test]
    fn test_update_interval_duration() {
        let config = AppConfig::default();
        let duration = config.update_interval();

        assert_eq!(duration, std::time::Duration::from_secs(60));
    }

    #[test]
    fn test_is_debug_mode() {
        let mut config = AppConfig::default();
        assert!(config.is_debug_mode());

        config.system.debug_mode = false;
        assert!(!config.is_debug_mode());
    }

    #[test]
    fn test_toml_serialization() {
        let config = AppConfig::default();
        let toml_str = toml::to_string_pretty(&config).unwrap();

        // Deserialize back
        let deserialized: AppConfig = toml::from_str(&toml_str).unwrap();

        assert_eq!(config.inverters[0].id, deserialized.inverters[0].id);
        assert_eq!(config.system.debug_mode, deserialized.system.debug_mode);
    }

    #[test]
    fn test_json_serialization() {
        let config = AppConfig::default();
        let json_str = serde_json::to_string_pretty(&config).unwrap();

        // Deserialize back
        let deserialized: AppConfig = serde_json::from_str(&json_str).unwrap();

        assert_eq!(config.inverters[0].id, deserialized.inverters[0].id);
        assert_eq!(config.system.debug_mode, deserialized.system.debug_mode);
    }

    #[test]
    fn test_multi_inverter_config() {
        let config = AppConfig {
            inverters: vec![
                InverterConfig {
                    id: "master".to_string(),
                    inverter_type: fluxion_core::InverterType::Solax,
                    entity_prefix: "solax_1".to_string(),
                    control_entity_prefix: String::new(),
                    topology: "master".to_string(),
                    slaves: Some(vec!["slave_1".to_string()]),
                    master: None,
                    pv_extra_prefixes: Vec::new(),
                    battery_extra_prefixes: Vec::new(),
                    battery_extra_capacities_kwh: Vec::new(),
                    battery_extras_dropped: false,
                },
                InverterConfig {
                    id: "slave_1".to_string(),
                    inverter_type: fluxion_core::InverterType::Solax,
                    entity_prefix: "solax_2".to_string(),
                    control_entity_prefix: String::new(),
                    topology: "slave".to_string(),
                    slaves: None,
                    master: Some("master".to_string()),
                    pv_extra_prefixes: Vec::new(),
                    battery_extra_prefixes: Vec::new(),
                    battery_extra_capacities_kwh: Vec::new(),
                    battery_extras_dropped: false,
                },
            ],
            ..AppConfig::default()
        };

        assert!(config.validate().is_ok());
    }

    /// Test that the HA addon options.json format can be correctly parsed into AppConfig.
    /// This test validates that the field names used in fluxion/config.yaml match our Rust structs.
    /// The HA addon uses slightly different field names (e.g., "vendor" instead of "inverter_type"),
    /// so we rely on serde aliases for compatibility.
    #[test]
    fn test_ha_addon_options_format() {
        // This JSON matches the structure of /data/options.json as defined in fluxion/config.yaml
        let ha_addon_json = r#"{
            "inverters": [
                {
                    "id": "solax",
                    "vendor": "solax",
                    "entity_prefix": "solax",
                    "topology": "independent"
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            },
            "control": {
                "maximum_export_power_w": 10000,
                "force_charge_hours": 4,
                "force_discharge_hours": 2,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 23.0,
                "max_battery_charge_rate_kw": 5.0,
                "average_household_load_kw": 0.5
            },
            "system": {
                "debug_mode": true,
                "log_level": "info",
                "update_interval_secs": 60
            },
            "strategies": {
                "winter_adaptive": {
                    "enabled": true,
                    "ema_period_days": 7,
                    "min_solar_percentage": 0.10,
                    "daily_charging_target_soc": 90.0,
                    "conservation_threshold_soc": 75.0,
                    "top_expensive_blocks": 12,
                    "tomorrow_preservation_threshold": 1.2,
                    "grid_export_price_threshold": 8.0,
                    "min_soc_for_export": 50.0,
                    "export_trigger_multiplier": 2.5,
                    "negative_price_handling_enabled": true,
                    "charge_on_negative_even_if_full": false
                },
                "winter_peak_discharge": {
                    "enabled": true,
                    "min_spread_czk": 3.0,
                    "min_soc_to_start": 70.0,
                    "min_soc_target": 50.0,
                    "solar_window_start_hour": 10,
                    "solar_window_end_hour": 14,
                    "min_hours_to_solar": 4
                },
                "solar_aware_charging": {
                    "enabled": true,
                    "solar_window_start_hour": 10,
                    "solar_window_end_hour": 14,
                    "midday_max_soc": 90.0,
                    "min_solar_forecast_kwh": 2.0
                },
                "morning_precharge": { "enabled": true },
                "day_ahead_planning": { "enabled": true },
                "time_aware_charge": { "enabled": true },
                "price_arbitrage": { "enabled": true },
                "solar_first": { "enabled": true },
                "self_use": { "enabled": true }
            }
        }"#;

        let config: AppConfig = serde_json::from_str(ha_addon_json)
            .expect("Failed to parse HA addon options format - check field name compatibility!");

        // Verify critical fields were correctly parsed
        assert_eq!(config.inverters.len(), 1);
        assert_eq!(config.inverters[0].id, "solax");
        assert_eq!(
            config.inverters[0].inverter_type,
            fluxion_core::InverterType::Solax,
            "vendor field should map to inverter_type via serde alias"
        );
        assert_eq!(config.inverters[0].topology, "independent");

        // Verify pricing
        assert!(config.pricing.use_spot_prices_to_buy);
        assert!(config.pricing.use_spot_prices_to_sell);

        // Verify control
        assert_eq!(config.control.force_charge_hours, 4);
        assert_eq!(config.control.force_discharge_hours, 2);

        // Verify system
        assert!(config.system.debug_mode);

        // Verify strategies
        assert!(config.strategies.winter_adaptive.enabled);
        assert!(config.strategies.winter_peak_discharge.enabled);

        // Configuration should be valid
        assert!(
            config.validate().is_ok(),
            "HA addon options format should produce valid config"
        );
    }

    /// The HA addon option names `pricing.spot_buy_fee_czk` / `spot_sell_fee_czk` must reach
    /// the runtime fields, not fall back to the 0.5 default.
    #[test]
    fn test_ha_addon_spot_fee_options_are_honoured() {
        let ha_addon_json = r#"{
            "inverters": [
                {
                    "id": "solax",
                    "vendor": "solax",
                    "entity_prefix": "solax",
                    "topology": "independent"
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": [],
                "spot_buy_fee_czk": 0.35,
                "spot_sell_fee_czk": 0.35
            },
            "control": {
                "maximum_export_power_w": 10000,
                "force_charge_hours": 4,
                "force_discharge_hours": 2,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 23.0,
                "max_battery_charge_rate_kw": 5.0,
                "average_household_load_kw": 0.5
            },
            "system": {
                "debug_mode": true,
                "log_level": "info",
                "update_interval_secs": 60
            },
            "strategies": {}
        }"#;

        let config: AppConfig = serde_json::from_str(ha_addon_json).unwrap();
        assert_eq!(config.pricing.spot_buy_fee, 0.35);
        assert_eq!(config.pricing.spot_sell_fee, 0.35);
    }

    #[test]
    fn test_ha_addon_hdo_fee_options_are_honoured() {
        let ha_addon_json = r#"{
            "inverters": [
                {"id": "solax", "vendor": "solax", "entity_prefix": "solax", "topology": "independent"}
            ],
            "pricing": {
                "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": [],
                "hdo_low_tariff_czk": 0.36,
                "hdo_high_tariff_czk": 1.0
            },
            "control": {
                "maximum_export_power_w": 10000,
                "force_charge_hours": 4,
                "force_discharge_hours": 2,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 23.0,
                "max_battery_charge_rate_kw": 5.0,
                "average_household_load_kw": 0.5
            },
            "system": {"debug_mode": true, "log_level": "info", "update_interval_secs": 60},
            "strategies": {}
        }"#;

        let config: AppConfig = serde_json::from_str(ha_addon_json).unwrap();
        assert_eq!(config.pricing.hdo_low_tariff_czk, 0.36);
        assert_eq!(config.pricing.hdo_high_tariff_czk, 1.0);
    }

    /// H34: `solar_forecast.pv_forecast_correction_enabled` loads from the add-on options,
    /// defaults to true when missing, and reaches the runtime config
    #[test]
    fn test_ha_addon_pv_forecast_correction_option() {
        let options = |solar: &str| {
            format!(
                r#"{{
            "inverters": [
                {{"id": "solax", "vendor": "solax", "entity_prefix": "solax", "topology": "independent"}}
            ],
            "pricing": {{
                "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            }},
            "control": {{
                "maximum_export_power_w": 10000,
                "force_charge_hours": 4,
                "force_discharge_hours": 2,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 23.0,
                "max_battery_charge_rate_kw": 5.0,
                "average_household_load_kw": 0.5
            }},
            "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}},
            {solar}
            "strategies": {{}}
        }}"#
            )
        };

        // Off in the options: off at runtime
        let config: AppConfig = serde_json::from_str(&options(
            r#""solar_forecast": {"provider": "open_meteo_solar_forecast", "actual_pv_power_entities": [], "pv_forecast_correction_enabled": false},"#,
        ))
        .unwrap();
        assert!(!config.solar_forecast.pv_forecast_correction_enabled);
        let system: fluxion_core::SystemConfig = config.into();
        assert!(!system.solar_forecast.pv_forecast_correction_enabled);

        // Key missing (options saved before H34), or the section missing: on
        let config: AppConfig = serde_json::from_str(&options(
            r#""solar_forecast": {"provider": "open_meteo_solar_forecast", "actual_pv_power_entities": []},"#,
        ))
        .unwrap();
        assert!(config.solar_forecast.pv_forecast_correction_enabled);
        let config: AppConfig = serde_json::from_str(&options("")).unwrap();
        assert!(config.solar_forecast.pv_forecast_correction_enabled);
        let system: fluxion_core::SystemConfig = config.into();
        assert!(system.solar_forecast.pv_forecast_correction_enabled);

        // The add-on defaults and schema carry the key
        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("    pv_forecast_correction_enabled: true\n"));
        assert!(addon.contains("    pv_forecast_correction_enabled: bool?\n"));
    }

    /// Add-on options JSON with the given extra `control` keys (brief H33).
    fn ha_addon_control_json(extra_control: &str) -> String {
        format!(
            r#"{{
            "inverters": [
                {{"id": "solax", "vendor": "solax", "entity_prefix": "solax", "topology": "independent"}}
            ],
            "pricing": {{
                "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            }},
            "control": {{
                "maximum_export_power_w": 10000,
                "force_charge_hours": 4,
                "force_discharge_hours": 2,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 23.0,
                "max_battery_charge_rate_kw": 5.0,
                {extra_control}
                "average_household_load_kw": 0.5
            }},
            "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}},
            "strategies": {{}}
        }}"#
        )
    }

    #[test]
    fn test_ha_addon_wear_and_efficiency_options_are_honoured() {
        let json = ha_addon_control_json(
            r#""battery_wear_cost_czk_per_kwh": 0.25, "battery_efficiency": 0.97,"#,
        );
        let config: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(config.control.battery_wear_cost_czk_per_kwh, 0.25);
        assert_eq!(config.control.battery_efficiency, 0.97);
        let core = fluxion_core::SystemConfig::from(config);
        assert_eq!(core.control_config.battery_wear_cost_czk_per_kwh, 0.25);
        assert_eq!(core.control_config.battery_efficiency, 0.97);
    }

    #[test]
    fn test_ha_addon_wear_and_efficiency_default_when_missing() {
        let config: AppConfig = serde_json::from_str(&ha_addon_control_json("")).unwrap();
        assert_eq!(config.control.battery_wear_cost_czk_per_kwh, 0.1);
        assert_eq!(config.control.battery_efficiency, 0.875);
        // The add-on's config.yaml declares the same default and the 0.5-1.0 range
        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("    battery_efficiency: 0.875\n"));
        assert!(addon.contains("    battery_efficiency: float(0.5,1.0)?\n"));
    }

    #[test]
    fn test_ha_addon_price_fallback_options_are_honoured() {
        let addon_json = |pricing_extra: &str| {
            format!(
                r#"{{
                "inverters": [
                    {{"id": "solax", "vendor": "solax", "entity_prefix": "solax", "topology": "independent"}}
                ],
                "pricing": {{
                    "spot_price_entity": "sensor.current_spot_electricity_price_15min",
                    "use_spot_prices_to_buy": true,
                    "use_spot_prices_to_sell": true,
                    "fixed_buy_prices": [],
                    "fixed_sell_prices": []{pricing_extra}
                }},
                "control": {{
                    "maximum_export_power_w": 10000,
                    "force_charge_hours": 4,
                    "force_discharge_hours": 2,
                    "min_battery_soc": 10,
                    "max_battery_soc": 100,
                    "battery_capacity_kwh": 23.0,
                    "max_battery_charge_rate_kw": 5.0,
                    "average_household_load_kw": 0.5
                }},
                "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}},
                "strategies": {{}}
            }}"#
            )
        };

        // Options set in the add-on are honoured
        let config: AppConfig = serde_json::from_str(&addon_json(
            r#", "ote_fallback_enabled": false, "price_alert_notification": false, "tomorrow_prices_check_time": "14:30""#,
        ))
        .unwrap();
        assert!(!config.pricing.ote_fallback_enabled);
        assert!(!config.pricing.price_alert_notification);
        assert_eq!(config.pricing.tomorrow_prices_check_time, "14:30");

        // Options missing (options.json of an older add-on version): defaults on, 13:45
        let config: AppConfig = serde_json::from_str(&addon_json("")).unwrap();
        assert!(config.pricing.ote_fallback_enabled);
        assert!(config.pricing.price_alert_notification);
        assert_eq!(config.pricing.tomorrow_prices_check_time, "13:45");

        // The add-on's config.yaml declares them with the same defaults
        let addon_yaml = include_str!("../../../fluxion/config.yaml");
        for line in [
            "    ote_fallback_enabled: true",
            "    price_alert_notification: true",
            "    tomorrow_prices_check_time: \"13:45\"",
            "    ote_fallback_enabled: bool?",
            "    price_alert_notification: bool?",
        ] {
            assert!(addon_yaml.contains(line), "config.yaml lacks `{line}`");
        }
    }

    /// Configs written under the runtime field names (config.toml, persisted JSON) still load.
    #[test]
    fn test_spot_fee_runtime_field_names_still_load() {
        let json = r#"{
            "spot_price_entity": "sensor.price",
            "use_spot_prices_to_buy": true,
            "use_spot_prices_to_sell": true,
            "fixed_buy_prices": [],
            "fixed_sell_prices": [],
            "spot_buy_fee": 0.2,
            "spot_sell_fee": 0.3
        }"#;

        let pricing: PricingConfig = serde_json::from_str(json).unwrap();
        assert_eq!(pricing.spot_buy_fee, 0.2);
        assert_eq!(pricing.spot_sell_fee, 0.3);
    }

    /// Test that master/slave topology works with HA addon field names (master_id, slave_ids)
    #[test]
    fn test_ha_addon_master_slave_topology() {
        let ha_addon_json = r#"{
            "inverters": [
                {
                    "id": "master_inv",
                    "vendor": "solax",
                    "entity_prefix": "solax_1",
                    "topology": "master",
                    "slave_ids": ["slave_inv"]
                },
                {
                    "id": "slave_inv",
                    "vendor": "solax",
                    "entity_prefix": "solax_2",
                    "topology": "slave",
                    "master_id": "master_inv"
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.price",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            },
            "control": {
                "maximum_export_power_w": 5000,
                "force_charge_hours": 2,
                "force_discharge_hours": 1,
                "min_battery_soc": 10,
                "max_battery_soc": 100
            },
            "system": {
                "debug_mode": true,
                "log_level": "info",
                "update_interval_secs": 60
            }
        }"#;

        let config: AppConfig = serde_json::from_str(ha_addon_json)
            .expect("Failed to parse HA addon master/slave config");

        // Verify master configuration
        assert_eq!(config.inverters[0].topology, "master");
        assert_eq!(
            config.inverters[0].slaves,
            Some(vec!["slave_inv".to_string()]),
            "slave_ids should map to slaves via serde alias"
        );

        // Verify slave configuration
        assert_eq!(config.inverters[1].topology, "slave");
        assert_eq!(
            config.inverters[1].master,
            Some("master_inv".to_string()),
            "master_id should map to master via serde alias"
        );

        // Configuration should be valid
        assert!(
            config.validate().is_ok(),
            "HA addon master/slave config should be valid"
        );
    }

    #[test]
    fn test_ha_addon_pv_extra_prefixes() {
        let ha_addon_json = r#"{
            "inverters": [
                {
                    "id": "solax_80",
                    "vendor": "solax-ultra",
                    "entity_prefix": "solax_80",
                    "topology": "independent",
                    "pv_extra_prefixes": ["solax_81", " ", ""]
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.price",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            },
            "control": {
                "maximum_export_power_w": 5000,
                "force_charge_hours": 2,
                "force_discharge_hours": 1,
                "min_battery_soc": 10,
                "max_battery_soc": 100
            },
            "system": {
                "debug_mode": true,
                "log_level": "info",
                "update_interval_secs": 60
            }
        }"#;
        let config: AppConfig = serde_json::from_str(ha_addon_json).expect("parse");
        assert!(config.validate().is_ok());
        assert!(config.validate_detailed().valid);

        let system: fluxion_core::SystemConfig = config.into();
        // Read-only extras only; the parallel unit is not a configured (controlled) inverter
        assert_eq!(system.inverters.len(), 1);
        assert_eq!(system.inverters[0].pv_extra_prefixes, vec!["solax_81"]);
        assert_eq!(
            system.inverters[0].topology,
            fluxion_core::InverterTopology::Independent
        );
    }

    /// Brief H37: `control.mode_control_enabled` from the add-on options (default true)
    #[test]
    fn test_ha_addon_mode_control_enabled() {
        let options = |extra: &str| {
            format!(
                r#"{{
                "inverters": [{{"id": "solax", "vendor": "solax", "entity_prefix": "solax",
                                "topology": "independent"}}],
                "pricing": {{"spot_price_entity": "sensor.price", "use_spot_prices_to_buy": true,
                            "use_spot_prices_to_sell": true, "fixed_buy_prices": [],
                            "fixed_sell_prices": []}},
                "control": {{"maximum_export_power_w": 5000, "force_charge_hours": 2,
                            "force_discharge_hours": 1, "min_battery_soc": 10,
                            "max_battery_soc": 100 {extra}}},
                "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}}
            }}"#
            )
        };

        let config: AppConfig =
            serde_json::from_str(&options(r#", "mode_control_enabled": false"#)).expect("parse");
        assert!(config.validate().is_ok());
        assert!(!config.control.mode_control_enabled);
        let system: fluxion_core::SystemConfig = config.into();
        assert!(!system.control_config.mode_control_enabled);

        // Missing (options saved before H37) or true: FluxION controls modes as before
        for extra in ["", r#", "mode_control_enabled": true"#] {
            let config: AppConfig = serde_json::from_str(&options(extra)).expect("parse");
            assert!(config.control.mode_control_enabled);
            let system: fluxion_core::SystemConfig = config.into();
            assert!(system.control_config.mode_control_enabled);
        }
        assert!(AppConfig::default().control.mode_control_enabled);

        // The add-on carries the option with default true and an optional bool in its schema
        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("    mode_control_enabled: true\n"));
        assert!(addon.contains("    mode_control_enabled: bool?\n"));
    }

    /// `control.vpp_direct_enabled` from the add-on options (default true, D1); no parallel
    /// opt-in (D5)
    #[test]
    fn test_ha_addon_vpp_direct_enabled() {
        let options = |extra: &str| {
            format!(
                r#"{{
                "inverters": [{{"id": "solax", "vendor": "solax", "entity_prefix": "solax",
                                "topology": "independent"}}],
                "pricing": {{"spot_price_entity": "sensor.price", "use_spot_prices_to_buy": true,
                            "use_spot_prices_to_sell": true, "fixed_buy_prices": [],
                            "fixed_sell_prices": []}},
                "control": {{"maximum_export_power_w": 5000, "force_charge_hours": 2,
                            "force_discharge_hours": 1, "min_battery_soc": 10,
                            "max_battery_soc": 100 {extra}}},
                "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}}
            }}"#
            )
        };

        // Missing (options saved before the option existed): on
        let config: AppConfig = serde_json::from_str(&options("")).expect("parse");
        assert!(config.control.vpp_direct_enabled);
        let system: fluxion_core::SystemConfig = config.into();
        assert!(system.control_config.vpp_direct_enabled);

        // Explicitly off: the EEPROM mode writes
        let config: AppConfig =
            serde_json::from_str(&options(r#", "vpp_direct_enabled": false"#)).expect("parse");
        assert!(config.validate().is_ok());
        assert!(!config.control.vpp_direct_enabled);
        let system: fluxion_core::SystemConfig = config.into();
        assert!(!system.control_config.vpp_direct_enabled);

        // The dropped parallel opt-in of earlier options is ignored
        let config: AppConfig =
            serde_json::from_str(&options(r#", "vpp_direct_parallel": false"#)).expect("parse");
        assert!(config.control.vpp_direct_enabled);
        // The path of the run and the inverters without mode 8 are never read from a file
        let config: AppConfig = serde_json::from_str(&options(
            r#", "vpp_direct_path": "direct VPP", "vpp_no_mode8": ["solax"]"#,
        ))
        .expect("parse");
        assert_eq!(config.control.vpp_direct_path, None);
        assert!(config.control.vpp_no_mode8.is_empty());

        assert!(AppConfig::default().control.vpp_direct_enabled);

        // The add-on carries the option with its default and an optional bool in its schema
        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("    vpp_direct_enabled: true\n"));
        assert!(addon.contains("    vpp_direct_enabled: bool?\n"));
        assert!(!addon.contains("vpp_direct_parallel"));
    }

    /// Brief H36: `inverters[].control_entity_prefix` from the add-on options
    #[test]
    fn test_ha_addon_control_entity_prefix() {
        let options = |extra: &str| {
            format!(
                r#"{{
                "inverters": [{{"id": "solax", "vendor": "solax", "entity_prefix": "solax",
                                {extra} "topology": "independent"}}],
                "pricing": {{"spot_price_entity": "sensor.price", "use_spot_prices_to_buy": true,
                            "use_spot_prices_to_sell": true, "fixed_buy_prices": [],
                            "fixed_sell_prices": []}},
                "control": {{"maximum_export_power_w": 5000, "force_charge_hours": 2,
                            "force_discharge_hours": 1, "min_battery_soc": 10,
                            "max_battery_soc": 100}},
                "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}}
            }}"#
            )
        };

        let config: AppConfig =
            serde_json::from_str(&options(r#""control_entity_prefix": " solax_inverter ","#))
                .expect("parse");
        assert!(config.validate().is_ok());
        assert!(config.validate_detailed().valid);
        assert_eq!(
            config.inverters[0].control_prefix_override(),
            Some("solax_inverter")
        );
        let control = config.control_prefixes();
        assert_eq!(control.resolve("solax"), "solax_inverter");
        let mapper = fluxion_adapters::create_entity_mapper_with_control(
            config.inverters[0].inverter_type,
            control,
        );
        assert_eq!(
            mapper.get_work_mode_entity("solax"),
            "select.solax_inverter_charger_use_mode"
        );
        assert_eq!(
            fluxion_adapters::ha::actuation::lock_entity(mapper.control_prefix("solax")),
            "select.solax_inverter_lock_state"
        );
        assert_eq!(
            mapper.get_export_limit_entity("solax"),
            "number.solax_inverter_export_control_user_limit"
        );
        assert_eq!(
            mapper.get_battery_soc_entity("solax"),
            "sensor.solax_battery_capacity"
        );
        assert_eq!(
            mapper.get_house_load_entity("solax").as_deref(),
            Some("sensor.solax_house_load")
        );
        let system: fluxion_core::SystemConfig = config.into();
        assert_eq!(system.inverters[0].control_entity_prefix, "solax_inverter");
        assert_eq!(
            system.inverters[0].control_prefix_override(),
            Some("solax_inverter")
        );

        // Key missing (options saved before H36) or empty: no override, ids as before
        for extra in ["", r#""control_entity_prefix": "","#] {
            let config: AppConfig = serde_json::from_str(&options(extra)).expect("parse");
            assert_eq!(config.inverters[0].control_prefix_override(), None);
            assert!(config.control_prefixes().is_empty());
            let system: fluxion_core::SystemConfig = config.into();
            assert_eq!(system.inverters[0].control_prefix_override(), None);
        }

        // The add-on schema carries the optional key
        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("      control_entity_prefix: str?\n"));
    }

    #[test]
    fn consumption_entity_derives_from_first_inverter_prefix_when_unset() {
        let options = |prefix: &str, history: &str| {
            format!(
                r#"{{
                "inverters": [{{"id": "{prefix}", "vendor": "solax-ultra",
                                "entity_prefix": "{prefix}", "topology": "independent"}}],
                "pricing": {{"spot_price_entity": "sensor.price", "use_spot_prices_to_buy": true,
                            "use_spot_prices_to_sell": true, "fixed_buy_prices": [],
                            "fixed_sell_prices": []}},
                "control": {{"maximum_export_power_w": 5000, "force_charge_hours": 2,
                             "force_discharge_hours": 1, "min_battery_soc": 10,
                             "max_battery_soc": 100}},
                "history": {history},
                "system": {{"debug_mode": true, "log_level": "info", "update_interval_secs": 60}}
            }}"#
            )
        };
        let history_of = |json: String| -> fluxion_core::ConsumptionHistoryConfig {
            let config: AppConfig = serde_json::from_str(&json).expect("parse");
            let system: fluxion_core::SystemConfig = config.into();
            system.history
        };

        // Owner site: prefix "solax" keeps the long-standing sensor
        let h = history_of(options("solax", r#"{"house_load_power_entity": ""}"#));
        assert_eq!(h.consumption_entity, "sensor.solax_today_s_import_energy");
        assert_eq!(h.solar_production_entity, "sensor.energy_production_today");

        // Other prefix, key missing or empty: that site's own sensor
        for history in ["{}", r#"{"consumption_entity": "  "}"#] {
            let h = history_of(options("solax_80_jakub", history));
            assert_eq!(
                h.consumption_entity,
                "sensor.solax_80_jakub_today_s_import_energy"
            );
        }

        // Configured values win
        let h = history_of(options(
            "solax_80_jakub",
            r#"{"consumption_entity": "sensor.grid_import_today",
                "solar_production_entity": "sensor.pv_today"}"#,
        ));
        assert_eq!(h.consumption_entity, "sensor.grid_import_today");
        assert_eq!(h.solar_production_entity, "sensor.pv_today");

        // Built-in default config (prefix "solax")
        let system: fluxion_core::SystemConfig = AppConfig::default().into();
        assert_eq!(
            system.history.consumption_entity,
            "sensor.solax_today_s_import_energy"
        );
    }

    #[test]
    fn test_pv_extra_prefixes_default_empty() {
        let config = AppConfig::default();
        assert!(config.inverters[0].pv_extra_prefixes.is_empty());
        let system: fluxion_core::SystemConfig = config.into();
        assert!(system.inverters[0].pv_extra_prefixes.is_empty());
    }

    #[test]
    fn test_pv_extra_prefix_may_not_name_a_configured_inverter() {
        let mut config = AppConfig::default();
        let own_prefix = config.inverters[0].entity_prefix.clone();
        config.inverters[0].pv_extra_prefixes = vec![own_prefix];
        assert!(config.validate().is_err());
        assert!(!config.validate_detailed().valid);
    }

    /// Default config with an 80 kWh control capacity and the given battery extras
    fn config_with_battery_extras(prefixes: &[&str], capacities: &[f32]) -> AppConfig {
        let mut config = AppConfig::default();
        config.control.battery_capacity_kwh = 80.0;
        config.inverters[0].battery_extra_prefixes =
            prefixes.iter().map(|p| (*p).to_owned()).collect();
        config.inverters[0].battery_extra_capacities_kwh = capacities.to_vec();
        config
    }

    /// Brief: add-on options with a 30 kWh parallel battery on an 80 kWh site resolve to 50 / 30
    #[test]
    fn test_ha_addon_battery_extra_soc_weights() {
        let ha_addon_json = r#"{
            "inverters": [
                {
                    "id": "solax_80",
                    "vendor": "solax-ultra",
                    "entity_prefix": "solax_80",
                    "topology": "independent",
                    "battery_extra_prefixes": ["solax_81"],
                    "battery_extra_capacities_kwh": [30.0]
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.price",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            },
            "control": {
                "maximum_export_power_w": 5000,
                "force_charge_hours": 2,
                "force_discharge_hours": 1,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 80.0
            },
            "system": {
                "debug_mode": true,
                "log_level": "info",
                "update_interval_secs": 60
            }
        }"#;
        let config: AppConfig = serde_json::from_str(ha_addon_json).expect("parse");
        assert!(config.validate().is_ok());
        assert!(config.validate_detailed().valid);

        let weights = config
            .battery_soc_weights(&config.inverters[0])
            .expect("extras configured");
        assert_eq!(
            weights,
            fluxion_adapters::ha::adapters::BatterySocWeights {
                own_kwh: 50.0,
                extras: vec![("solax_81".to_owned(), 30.0)],
            }
        );
    }

    thread_local! {
        static CAPTURED_LOGS: std::cell::RefCell<Option<Vec<u8>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Writes an event into this thread's capture buffer, if one is open
    struct ThreadLogWriter;

    impl std::io::Write for ThreadLogWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            CAPTURED_LOGS.with(|logs| {
                if let Some(logs) = logs.borrow_mut().as_mut() {
                    logs.extend_from_slice(buf);
                }
            });
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Log lines (INFO and above) emitted on this thread while `f` runs. One global test
    /// subscriber writes each event to its own thread's buffer: a scoped subscriber loses events
    /// when a parallel test thread caches the callsite interest without one.
    pub(crate) fn captured_logs(f: impl FnOnce()) -> String {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_writer(|| ThreadLogWriter)
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .finish();
            let _ = tracing::subscriber::set_global_default(subscriber);
        });
        CAPTURED_LOGS.with(|logs| *logs.borrow_mut() = Some(Vec::new()));
        f();
        let logs = CAPTURED_LOGS.with(|logs| logs.borrow_mut().take().unwrap_or_default());
        String::from_utf8_lossy(&logs).into_owned()
    }

    /// PR #647 N5 / R3-4: add-on options with an invalid extra capacity load (the add-on
    /// starts), the extras are dropped, and one WARN names the inverter
    #[test]
    fn test_addon_options_with_invalid_battery_extras_load_without_them() {
        let options = r#"{
            "inverters": [
                {
                    "id": "solax_80",
                    "vendor": "solax-ultra",
                    "entity_prefix": "solax_80",
                    "topology": "independent",
                    "battery_extra_prefixes": ["solax_81"],
                    "battery_extra_capacities_kwh": [0.05]
                }
            ],
            "pricing": {
                "spot_price_entity": "sensor.price",
                "use_spot_prices_to_buy": true,
                "use_spot_prices_to_sell": true,
                "fixed_buy_prices": [],
                "fixed_sell_prices": []
            },
            "control": {
                "maximum_export_power_w": 5000,
                "force_charge_hours": 2,
                "force_discharge_hours": 1,
                "min_battery_soc": 10,
                "max_battery_soc": 100,
                "battery_capacity_kwh": 80.0
            },
            "system": {"debug_mode": true, "log_level": "info", "update_interval_secs": 60}
        }"#;
        let mut loaded = None;
        let logs = captured_logs(|| loaded = Some(AppConfig::from_addon_options_str(options)));
        let config = loaded.unwrap().expect("the add-on starts");
        assert!(config.inverters[0].battery_extra_prefixes.is_empty());
        assert!(config.inverters[0].battery_extra_capacities_kwh.is_empty());
        assert!(config.battery_soc_weights(&config.inverters[0]).is_none());
        // The own SOC no longer stands for the configured capacity: an estimate from now on
        assert!(config.inverters[0].battery_extras_dropped);
        assert_eq!(logs.matches(" WARN ").count(), 1, "{logs}");
        assert!(
            logs.contains(
                "Inverter 'solax_80': battery_extra_prefixes / battery_extra_capacities_kwh ignored"
            ),
            "{logs}"
        );
    }

    #[test]
    fn test_battery_soc_weights_default_none() {
        let config = AppConfig::default();
        assert!(config.inverters[0].battery_extra_prefixes.is_empty());
        assert!(config.battery_soc_weights(&config.inverters[0]).is_none());
    }

    /// PR #647 N5: invalid extras from the add-on options are dropped with a WARN, so the config
    /// validates and the add-on starts on the master's own SOC; valid extras are kept.
    #[test]
    fn test_invalid_battery_extras_are_dropped_not_fatal() {
        for (prefixes, capacities) in [
            (&["solax_81"][..], &[][..]),
            (&["solax_81"][..], &[0.05][..]),
            (&["solax_81"][..], &[500.0][..]),
        ] {
            let mut config = config_with_battery_extras(prefixes, capacities);
            assert!(config.validate().is_err());
            assert_eq!(
                config.drop_invalid_battery_extras(),
                vec!["main_inverter".to_string()]
            );
            assert!(config.validate().is_ok());
            assert!(config.inverters[0].battery_extra_prefixes.is_empty());
            assert!(config.inverters[0].battery_extra_capacities_kwh.is_empty());
            assert!(config.battery_soc_weights(&config.inverters[0]).is_none());
        }
        let mut valid = config_with_battery_extras(&["solax_81"], &[30.0]);
        assert!(valid.drop_invalid_battery_extras().is_empty());
        assert_eq!(valid.inverters[0].battery_extra_prefixes, vec!["solax_81"]);
    }

    #[test]
    fn test_battery_extra_empty_prefix_dropped_with_its_capacity() {
        let config = config_with_battery_extras(&[" ", "solax_81"], &[5.0, 30.0]);
        assert!(config.validate().is_ok());
        assert!(config.validate_detailed().valid);
        let weights = config
            .battery_soc_weights(&config.inverters[0])
            .expect("one extra left");
        assert_eq!(weights.own_kwh, 50.0);
        assert_eq!(weights.extras, vec![("solax_81".to_owned(), 30.0)]);
    }

    #[test]
    fn test_battery_extra_lengths_must_match() {
        let config = config_with_battery_extras(&["solax_81"], &[]);
        let result = config.validate_detailed();
        assert!(!result.valid);
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.field == "inverters[0].battery_extra_capacities_kwh")
        );
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_battery_extra_capacity_must_be_positive_and_finite() {
        for kwh in [0.0_f32, -3.0, f32::NAN, f32::INFINITY] {
            let config = config_with_battery_extras(&["solax_81"], &[kwh]);
            let result = config.validate_detailed();
            assert!(!result.valid, "capacity {kwh} must be rejected");
            assert!(
                result
                    .errors
                    .iter()
                    .any(|e| e.field == "inverters[0].battery_extra_capacities_kwh")
            );
            assert!(config.validate().is_err());
        }
    }

    #[test]
    fn test_battery_extra_may_not_name_a_configured_inverter() {
        let mut config = config_with_battery_extras(&[], &[]);
        let own_prefix = config.inverters[0].entity_prefix.clone();
        config.inverters[0].battery_extra_prefixes = vec![own_prefix];
        config.inverters[0].battery_extra_capacities_kwh = vec![30.0];
        let result = config.validate_detailed();
        assert!(!result.valid);
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.field == "inverters[0].battery_extra_prefixes")
        );
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_battery_extra_prefix_may_not_repeat() {
        // The add-on loader drops a repeated unit's settings and flags the inverter
        let mut dropped = config_with_battery_extras(&["solax_81", "solax_81"], &[10.0, 20.0]);
        assert_eq!(
            dropped.drop_invalid_battery_extras(),
            vec![dropped.inverters[0].id.clone()]
        );
        assert!(dropped.inverters[0].battery_extras_dropped);
        let config = config_with_battery_extras(&["solax_81", "solax_81"], &[10.0, 20.0]);
        let result = config.validate_detailed();
        assert!(!result.valid);
        assert!(result.errors.iter().any(|e| {
            e.field == "inverters[0].battery_extra_prefixes" && e.message.contains("more than once")
        }));
        assert!(config.validate().is_err());
    }

    #[test]
    fn test_battery_extras_must_leave_own_capacity() {
        let config = config_with_battery_extras(&["solax_81"], &[80.0]);
        let result = config.validate_detailed();
        assert!(!result.valid);
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.field == "inverters[0].battery_extra_capacities_kwh")
        );
        assert!(config.validate().is_err());
    }
}

#[cfg(test)]
mod winter_reserve_config_tests {
    use super::*;

    #[test]
    fn test_winter_reserve_defaults_when_section_missing() {
        // Saved add-on options from before Winter Reserve have no winter_reserve key
        let strategies: StrategiesConfig = serde_json::from_str("{}").unwrap();
        let wr = &strategies.winter_reserve;

        assert!(wr.enabled);
        assert_eq!(wr.priority, 120);
        assert!((wr.min_arbitrage_profit_czk - 2.0).abs() < 1e-6);
        assert!((wr.insane_price_multiplier - 3.0).abs() < 1e-6);
        assert!((wr.cheap_percentile - 0.20).abs() < 1e-6);
        assert!((wr.load_safety_factor - 1.10).abs() < 1e-6);
        assert!((wr.pv_confidence - 0.70).abs() < 1e-6);
        assert!((wr.min_mode_benefit_czk - 0.10).abs() < 1e-6);
        assert!((wr.mode_switch_min_benefit_czk - 1.0).abs() < 1e-6);
        assert!((wr.direction_reversal_cost_czk - 2.0).abs() < 1e-6);
        assert!((wr.export_window_continuity_pct - 5.0).abs() < 1e-6);
        assert_eq!(wr.export_selection, fluxion_core::ExportSelection::Windows);
        assert_eq!(wr.daily_export_hours, 6);
        assert!((wr.soc_resolution_pct - 0.5).abs() < 1e-6);
        assert!((wr.cautious_pv_mae_pct - 25.0).abs() < 1e-6);
        assert!((wr.cautious_pv_off_pct - 20.0).abs() < 1e-6);
        assert_eq!(wr.cautious_pv_fallback_months, vec![10, 11, 12, 1, 2, 3]);
    }

    /// Low-tariff fill months: off by default, parsed, reach the core config and the planner
    #[test]
    fn test_winter_reserve_low_tariff_fill_months() {
        assert!(
            WinterReserveConfig::default()
                .low_tariff_fill_months
                .is_empty()
        );
        let json = r#"{"winter_reserve": {"low_tariff_fill_months": [1, 12]}}"#;
        let wr = serde_json::from_str::<StrategiesConfig>(json)
            .unwrap()
            .winter_reserve;
        assert_eq!(wr.low_tariff_fill_months, vec![1, 12]);

        let mut app = AppConfig::default();
        app.strategies.winter_reserve.low_tariff_fill_months = vec![2];
        let system: fluxion_core::SystemConfig = app.into();
        let core = &system.strategies_config.winter_reserve;
        assert_eq!(core.low_tariff_fill_months, vec![2]);
        let params = fluxion_core::backtest::winter_reserve_params(core);
        assert_eq!(params.low_tariff_fill_months, vec![2]);

        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("      low_tariff_fill_months: []\n"));
        assert!(addon.contains("      low_tariff_fill_months:\n        - int(1,12)?\n"));
    }

    /// Cautious PV options: defaults, explicit values, an empty month list, and the add-on schema
    #[test]
    fn test_winter_reserve_cautious_pv_options() {
        let parse = |wr: &str| -> WinterReserveConfig {
            let json = format!(r#"{{"winter_reserve": {{{wr}}}}}"#);
            serde_json::from_str::<StrategiesConfig>(&json)
                .unwrap()
                .winter_reserve
        };
        let wr = parse(
            r#""cautious_pv_mae_pct": 30.0, "cautious_pv_off_pct": 18.0, "cautious_pv_fallback_months": [11, 12]"#,
        );
        assert!((wr.cautious_pv_mae_pct - 30.0).abs() < 1e-6);
        assert!((wr.cautious_pv_off_pct - 18.0).abs() < 1e-6);
        assert_eq!(wr.cautious_pv_fallback_months, vec![11, 12]);
        let wr = parse(r#""cautious_pv_fallback_months": []"#);
        assert!(wr.cautious_pv_fallback_months.is_empty());
        assert!((wr.cautious_pv_mae_pct - 25.0).abs() < 1e-6);

        // The options reach the core config and the planner parameters
        let mut app = AppConfig::default();
        app.strategies.winter_reserve.cautious_pv_mae_pct = 40.0;
        app.strategies.winter_reserve.cautious_pv_off_pct = 30.0;
        app.strategies.winter_reserve.cautious_pv_fallback_months = Vec::new();
        let system: fluxion_core::SystemConfig = app.into();
        let core = &system.strategies_config.winter_reserve;
        assert!((core.cautious_pv_mae_pct - 40.0).abs() < 1e-6);
        assert!((core.cautious_pv_off_pct - 30.0).abs() < 1e-6);
        assert!(core.cautious_pv_fallback_months.is_empty());
        let params = fluxion_core::backtest::winter_reserve_params(core);
        assert!(params.cautious_pv_fallback_months.is_empty());

        let addon = include_str!("../../../fluxion/config.yaml");
        assert!(addon.contains("      cautious_pv_mae_pct: 25.0\n"));
        assert!(addon.contains("      cautious_pv_fallback_months: [10, 11, 12, 1, 2, 3]\n"));
        assert!(addon.contains("      cautious_pv_mae_pct: float(0,100)?\n"));
        assert!(addon.contains("      cautious_pv_off_pct: 20.0\n"));
        assert!(addon.contains("      cautious_pv_off_pct: float(0,100)?\n"));
        assert!(addon.contains("      cautious_pv_fallback_months:\n        - int(1,12)?\n"));
        assert!(addon.contains("      direction_reversal_cost_czk: 2.0\n"));
        assert!(addon.contains("      direction_reversal_cost_czk: float(0,)?\n"));
        assert!(addon.contains("      export_window_continuity_pct: 5.0\n"));
        assert!(addon.contains("      export_window_continuity_pct: float(0,100)?\n"));
        assert!(addon.contains("      export_selection: windows\n"));
        assert!(addon.contains("      export_selection: list(windows|daily_top_n)?\n"));
        assert!(addon.contains("      daily_export_hours: 6\n"));
        assert!(addon.contains("      daily_export_hours: int(1,24)?\n"));
    }

    #[test]
    fn test_winter_reserve_custom_values_honoured() {
        let json = r#"{
            "winter_reserve": {
                "enabled": false,
                "priority": 90,
                "min_arbitrage_profit_czk": 4.5,
                "insane_price_multiplier": 3.0,
                "cheap_percentile": 0.30,
                "load_safety_factor": 1.2,
                "pv_confidence": 0.5,
                "min_mode_benefit_czk": 0.25,
                "mode_switch_min_benefit_czk": 2.5,
                "direction_reversal_cost_czk": 4.0,
                "export_window_continuity_pct": 7.5,
                "export_selection": "daily_top_n",
                "daily_export_hours": 8,
                "soc_resolution_pct": 1.0
            }
        }"#;
        let strategies: StrategiesConfig = serde_json::from_str(json).unwrap();
        let wr = &strategies.winter_reserve;

        assert!(!wr.enabled);
        assert_eq!(wr.priority, 90);
        assert!((wr.min_arbitrage_profit_czk - 4.5).abs() < 1e-6);
        assert!((wr.insane_price_multiplier - 3.0).abs() < 1e-6);
        assert!((wr.cheap_percentile - 0.30).abs() < 1e-6);
        assert!((wr.load_safety_factor - 1.2).abs() < 1e-6);
        assert!((wr.pv_confidence - 0.5).abs() < 1e-6);
        assert!((wr.min_mode_benefit_czk - 0.25).abs() < 1e-6);
        assert!((wr.mode_switch_min_benefit_czk - 2.5).abs() < 1e-6);
        assert!((wr.soc_resolution_pct - 1.0).abs() < 1e-6);
        assert!((wr.direction_reversal_cost_czk - 4.0).abs() < 1e-6);
        assert!((wr.export_window_continuity_pct - 7.5).abs() < 1e-6);
        let top_n = fluxion_core::ExportSelection::DailyTopN;
        assert_eq!(wr.export_selection, top_n);
        assert_eq!(wr.daily_export_hours, 8);
        // The value reaches the core config and the planner parameters
        let mut app = AppConfig::default();
        app.strategies.winter_reserve = wr.clone();
        let system: fluxion_core::SystemConfig = app.into();
        let core = &system.strategies_config.winter_reserve;
        assert!((core.direction_reversal_cost_czk - 4.0).abs() < 1e-6);
        assert!((core.export_window_continuity_pct - 7.5).abs() < 1e-6);
        let params = fluxion_core::backtest::winter_reserve_params(core);
        assert!((params.direction_reversal_cost_czk - 4.0).abs() < 1e-6);
        assert!((params.export_window_continuity_pct - 7.5).abs() < 1e-6);
        assert_eq!(core.export_selection, top_n);
        assert_eq!(core.daily_export_hours, 8);
        assert_eq!(params.export_selection, top_n);
        assert_eq!(params.daily_export_hours, 8);
    }

    #[test]
    fn system_display_timezone_survives_config_update() {
        // Config save path: the web UI posts the full config JSON with system.display_timezone set
        let mut json = serde_json::to_value(AppConfig::default()).unwrap();
        json["system"]["display_timezone"] = serde_json::json!("Europe/Prague");

        let config: AppConfig = serde_json::from_value(json).unwrap();
        assert_eq!(
            config.system.display_timezone.as_deref(),
            Some("Europe/Prague")
        );
    }
}

#[cfg(test)]
mod addon_schema_tests {
    use std::collections::HashMap;

    /// Minimal reader for the indentation-based YAML in fluxion/config.yaml.
    /// Returns each `key: value` mapping line as (dotted path, unquoted value).
    /// List items and keys without a value are skipped.
    fn read_scalars(text: &str) -> HashMap<String, String> {
        let mut stack: Vec<(usize, String)> = Vec::new();
        let mut out = HashMap::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("- ") {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            let Some((key, value)) = trimmed.split_once(':') else {
                continue;
            };
            let key = key.trim().to_string();
            let value = value.trim();
            while stack.last().is_some_and(|(i, _)| *i >= indent) {
                stack.pop();
            }
            if value.is_empty() {
                stack.push((indent, key));
                continue;
            }
            let path: Vec<&str> = stack
                .iter()
                .map(|(_, k)| k.as_str())
                .chain(std::iter::once(key.as_str()))
                .collect();
            out.insert(path.join("."), value.trim_matches('"').to_string());
        }
        out
    }

    /// Parses `int(a,b)?` or `float(a,b)?` into optional (min, max) bounds.
    /// Returns None for any other schema type.
    fn parse_numeric_range(schema: &str) -> Option<(Option<f64>, Option<f64>)> {
        let s = schema.strip_suffix('?').unwrap_or(schema);
        let inner = s
            .strip_prefix("int(")
            .or_else(|| s.strip_prefix("float("))?
            .strip_suffix(')')?;
        let (lo, hi) = inner.split_once(',')?;
        let bound = |b: &str| {
            let b = b.trim();
            (!b.is_empty()).then(|| b.parse::<f64>().expect("numeric schema bound"))
        };
        Some((bound(lo), bound(hi)))
    }

    #[test]
    fn test_addon_option_defaults_within_schema_ranges() {
        let entries = read_scalars(include_str!("../../../fluxion/config.yaml"));

        let mut checked = 0;
        let mut winter_reserve_checked = 0;
        for (path, default) in entries
            .iter()
            .filter(|(p, v)| p.starts_with("options.") && !v.starts_with('['))
        {
            let rest = &path["options.".len()..];
            let schema = entries
                .get(&format!("schema.{rest}"))
                .unwrap_or_else(|| panic!("option {path} has no schema entry"));
            let Some((lo, hi)) = parse_numeric_range(schema) else {
                continue;
            };
            let value: f64 = default
                .parse()
                .unwrap_or_else(|_| panic!("{path} default {default} is not numeric for {schema}"));
            if let Some(lo) = lo {
                assert!(
                    value >= lo,
                    "{path}: default {value} is below schema {schema}"
                );
            }
            if let Some(hi) = hi {
                assert!(
                    value <= hi,
                    "{path}: default {value} is above schema {schema}"
                );
            }
            checked += 1;
            if rest.starts_with("strategies.winter_reserve.") {
                winter_reserve_checked += 1;
            }
        }

        assert!(checked > 0, "no numeric options were checked");
        // priority, insane_price_multiplier, cheap_percentile, load_safety_factor,
        // pv_confidence, soc_resolution_pct
        assert!(
            winter_reserve_checked >= 6,
            "winter_reserve numeric options were not all checked"
        );
    }

    /// The add-on schema takes months 1-12 only (Supervisor rejects 13), and the default list fits
    #[test]
    fn test_addon_cautious_pv_months_schema_rejects_13() {
        let yaml = include_str!("../../../fluxion/config.yaml");
        let (options, schema) = yaml.split_once("\nschema:").expect("schema section");
        let item = schema
            .split_once("      cautious_pv_fallback_months:\n")
            .expect("months in the schema")
            .1
            .lines()
            .next()
            .unwrap()
            .trim()
            .strip_prefix("- ")
            .expect("months schema is a list");
        let (lo, hi) = parse_numeric_range(item).expect("numeric item");
        let accepts = |m: f64| lo.is_none_or(|l| m >= l) && hi.is_none_or(|h| m <= h);
        assert!(item.starts_with("int("), "{item}");
        assert!(!accepts(13.0) && !accepts(0.0), "{item}");
        assert!(accepts(1.0) && accepts(12.0), "{item}");

        let defaults =
            read_scalars(options)["options.strategies.winter_reserve.cautious_pv_fallback_months"]
                .clone();
        let months: Vec<u32> = serde_json::from_str(&defaults).expect("default month list");
        assert_eq!(months, vec![10, 11, 12, 1, 2, 3]);
        assert!(months.iter().all(|m| accepts(f64::from(*m))));
    }

    #[test]
    fn test_addon_schema_has_no_single_value_list_enum() {
        // In the add-on schema `list(a|b)` is an enum, not a list. `list(str)?` only accepts the
        // literal "str", so Supervisor rejects every options save. A list is a `- str?` sequence.
        let schema = include_str!("../../../fluxion/config.yaml")
            .split_once("\nschema:")
            .expect("config.yaml has a schema section")
            .1;
        for line in schema.lines() {
            if let Some(start) = line.find("list(") {
                let inner = &line[start + "list(".len()..];
                let inner = &inner[..inner.find(')').unwrap_or(inner.len())];
                assert!(
                    inner.contains('|'),
                    "schema line `{}` is a single-value enum; use a `- str?` sequence for a list",
                    line.trim()
                );
            }
        }
    }
}

#[cfg(test)]
mod solar_forecast_config_tests {
    use super::*;

    #[test]
    fn solar_provider_defaults_to_open_meteo_when_missing() {
        // Section missing entirely, and section present without the key
        assert_eq!(
            SolarForecastConfig::default().provider,
            "open_meteo_solar_forecast"
        );
        let section: SolarForecastConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(section.provider, "open_meteo_solar_forecast");
        assert!(section.actual_pv_power_entities.is_empty());
    }

    #[test]
    fn solar_provider_override_and_empty_round_trip() {
        let json = r#"{
            "provider": "forecast_solar",
            "actual_pv_power_entities": ["sensor.solax_pv_power_total"]
        }"#;
        let section: SolarForecastConfig = serde_json::from_str(json).unwrap();
        assert_eq!(section.provider, "forecast_solar");
        assert_eq!(
            section.actual_pv_power_entities,
            vec!["sensor.solax_pv_power_total".to_string()]
        );
        // Empty provider means pattern match only (old behaviour)
        let empty: SolarForecastConfig = serde_json::from_str(r#"{"provider": ""}"#).unwrap();
        assert_eq!(empty.provider, "");
    }
}
