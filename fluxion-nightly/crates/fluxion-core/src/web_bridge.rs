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

use bevy_ecs::prelude::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::{debug, trace, warn};

use crate::utils::calculate_ema;
use crate::{
    components::*,
    config_events::{ConfigUpdateEvent, UserControlUpdateEvent},
    debug::DebugModeConfig,
    resources::{SystemConfig, TimezoneConfig, UserControlResource},
};
use fluxion_types::user_control::{DefaultMode, UserControlState};

/// Channel for web query requests
#[derive(Resource)]
pub struct WebQueryChannel {
    pub receiver: mpsc::UnboundedReceiver<WebQueryRequest>,
}

/// Channel for config update events
#[derive(Resource)]
pub struct ConfigUpdateChannel {
    pub receiver: mpsc::UnboundedReceiver<ConfigUpdateEvent>,
}

/// Channel for user control update events
#[derive(Resource)]
pub struct UserControlUpdateChannel {
    pub receiver: mpsc::UnboundedReceiver<UserControlUpdateEvent>,
}

/// Clonable sender for web queries
#[derive(Clone)]
pub struct WebQuerySender {
    sender: mpsc::UnboundedSender<WebQueryRequest>,
}

/// Clonable sender for config updates
#[derive(Clone)]
pub struct ConfigUpdateSender {
    sender: mpsc::UnboundedSender<ConfigUpdateEvent>,
}

/// Clonable sender for user control updates
#[derive(Clone)]
pub struct UserControlUpdateSender {
    sender: mpsc::UnboundedSender<UserControlUpdateEvent>,
}

impl std::fmt::Debug for WebQuerySender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebQuerySender").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ConfigUpdateSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigUpdateSender").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for UserControlUpdateSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserControlUpdateSender")
            .finish_non_exhaustive()
    }
}

impl WebQuerySender {
    /// Create a new sender/receiver pair
    pub fn new() -> (Self, WebQueryChannel) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (Self { sender }, WebQueryChannel { receiver })
    }

    /// Request dashboard data
    pub async fn query_dashboard(&self) -> Result<WebQueryResponse, QueryError> {
        let (response_tx, response_rx) = tokio::sync::oneshot::channel();

        self.sender
            .send(WebQueryRequest {
                query_type: QueryType::Dashboard,
                response_tx,
            })
            .map_err(|_| QueryError::ChannelClosed)?;

        response_rx.await.map_err(|_| QueryError::ResponseTimeout)
    }

    /// Request health check data
    pub async fn query_health(&self) -> Result<SystemHealthData, QueryError> {
        let response = self.query_dashboard().await?;
        Ok(response.health)
    }
}

impl ConfigUpdateSender {
    /// Create a new sender/receiver pair
    pub fn new() -> (Self, ConfigUpdateChannel) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (Self { sender }, ConfigUpdateChannel { receiver })
    }

    /// Send a config update event
    pub fn send_update(&self, event: ConfigUpdateEvent) -> Result<(), ConfigUpdateError> {
        self.sender
            .send(event)
            .map_err(|_| ConfigUpdateError::ChannelClosed)
    }
}

impl UserControlUpdateSender {
    /// Create a new sender/receiver pair
    pub fn new() -> (Self, UserControlUpdateChannel) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (Self { sender }, UserControlUpdateChannel { receiver })
    }

    /// Send a user control update event
    pub fn send(&self, event: UserControlUpdateEvent) -> Result<(), UserControlUpdateError> {
        self.sender
            .send(event)
            .map_err(|_| UserControlUpdateError::ChannelClosed)
    }
}

/// Error when sending user control update fails
#[derive(Debug, Clone)]
pub enum UserControlUpdateError {
    ChannelClosed,
}

impl std::fmt::Display for UserControlUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UserControlUpdateError::ChannelClosed => {
                write!(f, "user control update channel closed")
            }
        }
    }
}

/// Web query request from async web handlers to ECS
pub struct WebQueryRequest {
    pub query_type: QueryType,
    pub response_tx: tokio::sync::oneshot::Sender<WebQueryResponse>,
}

/// Types of queries the web UI can make
pub enum QueryType {
    Dashboard,
}

/// Battery SOC history point for visualization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatterySocHistoryPoint {
    pub timestamp: DateTime<Utc>,
    pub soc: f32,
}

/// Battery SOC prediction point for visualization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatterySocPredictionPoint {
    pub timestamp: DateTime<Utc>,
    pub soc: f32,
}

/// PV generation history point for visualization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PvGenerationHistoryPoint {
    pub timestamp: DateTime<Utc>,
    pub power_w: f32,
}

/// Aggregated consumption statistics used by strategies
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsumptionStats {
    /// Historical EMA of daily consumption (kWh/day), if available
    pub ema_kwh: Option<f32>,
    /// Number of days used for EMA calculation
    pub ema_days: usize,
    /// Total grid import today (kWh), if available
    pub today_import_kwh: Option<f32>,
    /// Total grid import yesterday (kWh), if available
    pub yesterday_import_kwh: Option<f32>,
    /// Average hourly consumption profile (kWh per hour, 24 entries, index = UTC hour of day)
    /// Averaged over last 7 days of historical data
    pub hourly_consumption_profile: Option<Vec<f32>>,
}

/// HDO (High/Low tariff) schedule information for chart display
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HdoScheduleInfo {
    /// Low tariff periods for today: (start "HH:MM", end "HH:MM")
    pub low_tariff_periods: Vec<(String, String)>,
    /// Low tariff grid fee in CZK/kWh
    pub low_tariff_czk: f32,
    /// High tariff grid fee in CZK/kWh
    pub high_tariff_czk: f32,
    /// Last update timestamp (ISO 8601)
    pub last_updated: Option<String>,
}

/// Pricing fees configuration for chart display
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PricingFees {
    /// Spot buy fee in CZK/kWh
    pub buy_fee_czk: f32,
    /// Spot sell fee in CZK/kWh
    pub sell_fee_czk: f32,
    /// Fixed buy pricing (`use_spot_prices_to_buy` off): the block price is the fixed buy price
    #[serde(default)]
    pub fixed_buy: bool,
}

/// Cost of charge of the battery energy for the dashboard (brief H33)
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BatteryCostBasisInfo {
    /// Usable energy (kWh above the current minimum SOC)
    pub usable_kwh: f32,
    /// Cost per kWh delivered (CZK/kWh, losses and wear included); `None` = unknown
    pub cost_czk_per_kwh: Option<f32>,
    /// Share of the usable energy from solar / from the grid (%); `None` when empty
    pub solar_pct: Option<f32>,
    pub grid_pct: Option<f32>,
    pub updated_at: Option<DateTime<Utc>>,
}

impl BatteryCostBasisInfo {
    #[must_use]
    pub fn from_basis(basis: &crate::battery_cost_basis::BatteryCostBasis) -> Self {
        let solar = basis.solar_share();
        Self {
            usable_kwh: basis.usable_kwh,
            cost_czk_per_kwh: basis.cost_czk_per_kwh,
            solar_pct: solar.map(|s| s * 100.0),
            grid_pct: solar.map(|s| (1.0 - s) * 100.0),
            updated_at: basis.updated_at,
        }
    }

    /// Usable energy, rounded for display
    #[must_use]
    pub fn usable_text(&self) -> String {
        format!("{:.1}", self.usable_kwh)
    }

    /// Cost of charge for display, `None` when unknown
    #[must_use]
    pub fn cost_text(&self) -> Option<String> {
        self.cost_czk_per_kwh.map(|c| format!("{c:.2}"))
    }

    /// Solar and grid shares (whole percent), `None` when empty
    #[must_use]
    pub fn shares_text(&self) -> Option<(String, String)> {
        Some((
            format!("{:.0}", self.solar_pct?),
            format!("{:.0}", self.grid_pct?),
        ))
    }
}

/// Solar forecast data for dashboard display
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SolarForecastInfo {
    /// Total solar production forecast for today (kWh)
    pub total_today_kwh: f32,
    /// Remaining solar production forecast for today (kWh)
    pub remaining_today_kwh: f32,
    /// Solar production forecast for tomorrow (kWh)
    pub tomorrow_kwh: f32,
    /// Actual solar energy generated today (kWh) - from inverter
    pub actual_today_kwh: Option<f32>,
    /// Accuracy: actual vs predicted (e.g., +5.2% means actual is 5.2% higher than predicted)
    /// Only available if both actual and predicted > 0
    pub accuracy_percent: Option<f32>,
    /// Whether data is available (sensors discovered)
    pub available: bool,
    /// PV forecast correction in force (brief H34); `None` when off or not computed yet. The
    /// totals above are the provider's raw values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<crate::pv_correction::CorrectionResult>,
}

impl SolarForecastInfo {
    /// The correction that scales the planner's forecast, when it rests on enough days
    #[must_use]
    pub fn applied_correction(&self) -> Option<&crate::pv_correction::CorrectionResult> {
        self.correction.as_ref().filter(|c| c.is_applied())
    }

    /// Total-today forecast as the planner uses it, when a correction applies
    #[must_use]
    pub fn corrected_total_today_kwh(&self) -> Option<f32> {
        self.applied_correction()
            .map(|c| self.total_today_kwh * c.factor)
    }
}

/// Where the display timezone of a response came from
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimezoneSource {
    /// Timezone reported by Home Assistant
    HomeAssistant,
    /// Timezone the user selected in Fluxion settings
    Configured,
    /// No timezone known; times are shown in UTC
    #[default]
    Unknown,
}

/// Resolve the display timezone: Home Assistant first, then the configured `display_timezone`
pub fn resolve_display_timezone(
    ha_timezone: Option<&str>,
    configured: Option<&str>,
) -> (Option<String>, TimezoneSource) {
    // Only a name that parses as an IANA zone counts, so an invalid HA value
    // falls through to the user's configured zone.
    let non_empty = |tz: Option<&str>| {
        tz.map(str::trim)
            .filter(|tz| tz.parse::<chrono_tz::Tz>().is_ok())
            .map(str::to_owned)
    };
    if let Some(tz) = non_empty(ha_timezone) {
        (Some(tz), TimezoneSource::HomeAssistant)
    } else if let Some(tz) = non_empty(configured) {
        (Some(tz), TimezoneSource::Configured)
    } else {
        (None, TimezoneSource::Unknown)
    }
}

fn mode_control_default() -> bool {
    true
}

/// Response containing ECS component data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebQueryResponse {
    pub timestamp: DateTime<Utc>,
    pub debug_mode: bool,
    /// `control.mode_control_enabled` (brief H37); false = FluxION only curtails export
    #[serde(default = "mode_control_default")]
    pub mode_control_enabled: bool,
    pub inverters: Vec<InverterData>,
    pub schedule: Option<ScheduleData>,
    pub prices: Option<PriceData>,
    pub health: SystemHealthData,
    pub timezone: Option<String>,
    /// Where `timezone` came from (Home Assistant, configured, or unknown)
    #[serde(default)]
    pub timezone_source: TimezoneSource,
    pub battery_soc_history: Option<Vec<BatterySocHistoryPoint>>,
    pub battery_soc_prediction: Option<Vec<BatterySocPredictionPoint>>,
    pub pv_generation_history: Option<Vec<PvGenerationHistoryPoint>>,
    /// Aggregated consumption statistics (EMA, imports)
    pub consumption_stats: Option<ConsumptionStats>,
    /// HDO (grid tariff) schedule for chart display
    pub hdo_schedule: Option<HdoScheduleInfo>,
    /// Pricing fees from config for chart display
    pub pricing_fees: Option<PricingFees>,
    /// Solar forecast data
    pub solar_forecast: Option<SolarForecastInfo>,
    /// Cost of charge of the battery energy (brief H33)
    #[serde(default)]
    pub battery_cost_basis: Option<BatteryCostBasisInfo>,
    /// Health of the spot price feed and the OTE fallback (brief H35)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_feed: Option<crate::price_feed::PriceFeedStatus>,
}

/// Inverter component data bundle
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InverterData {
    // Core identification
    pub id: String,
    pub topology: String,

    // Current mode (FluxION's internal planned mode)
    pub mode: String,
    pub mode_reason: String,
    // Actual mode reported by the inverter hardware
    pub actual_mode: Option<String>,
    // Whether actual mode matches the planned mode
    pub mode_synced: bool,

    // Battery
    pub battery_soc: f32,
    pub battery_power_w: f32,
    pub battery_voltage_v: f32,
    pub battery_current_a: f32,
    pub battery_temperature_c: f32,

    // Grid
    /// Net grid power (W): positive = import from the grid, negative = export
    pub grid_power_w: f32,
    pub grid_voltage_v: f32,
    pub grid_frequency_hz: f32,

    // PV Generation
    pub pv_power_w: f32,
    pub pv1_power_w: f32,
    pub pv2_power_w: f32,
    pub daily_energy_kwh: f32,
    pub total_energy_kwh: f32,

    // Status
    pub online: bool,
    pub run_mode: String,
    pub error_code: u16,
    pub inverter_temperature_c: f32,

    // Extended data from RawInverterState
    pub house_load_w: Option<f32>,
    pub grid_import_w: Option<f32>,
    pub grid_export_w: Option<f32>,
    pub grid_import_today_kwh: Option<f32>,
    pub grid_export_today_kwh: Option<f32>,
    pub inverter_frequency_hz: Option<f32>,
    pub inverter_voltage_v: Option<f32>,
    pub inverter_current_a: Option<f32>,
    pub inverter_power_w: Option<f32>,
    pub battery_capacity_kwh: Option<f32>,
    pub battery_input_energy_today_kwh: Option<f32>,
    pub battery_output_energy_today_kwh: Option<f32>,
    pub today_solar_energy_kwh: Option<f32>,
    pub total_solar_energy_kwh: Option<f32>,
    /// Grid import EMA (historical average consumption per day in kWh)
    pub grid_import_ema_kwh: Option<f32>,
}

/// Schedule component data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleData {
    pub current_mode: String,
    pub current_reason: String,
    pub current_strategy: Option<String>, // Strategy that chose this mode
    pub expected_profit: Option<f32>,     // Expected profit for current block (CZK)
    pub next_change: Option<DateTime<Utc>>,
    pub blocks_today: usize,
    pub target_soc_max: f32,                // Max battery SOC for charging
    pub target_soc_min: f32,                // Min battery SOC for discharging
    pub total_expected_profit: Option<f32>, // Total expected profit for all blocks (CZK)

    // Schedule metadata for transparency
    pub total_blocks_scheduled: usize, // Total blocks in schedule
    pub schedule_hours: f32,           // Hours of schedule data
    pub schedule_generated_at: DateTime<Utc>, // When schedule was created
    pub schedule_ends_at: Option<DateTime<Utc>>, // When schedule data ends
}

/// Price component data with chart
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceData {
    pub current_price: f32,
    pub min_price: f32,
    pub max_price: f32,
    pub avg_price: f32,
    pub blocks: Vec<PriceBlockData>,
    // Today's price statistics
    pub today_min_price: f32,
    pub today_max_price: f32,
    pub today_avg_price: f32,
    pub today_median_price: f32,
    // Tomorrow's price statistics (None if not yet available)
    pub tomorrow_min_price: Option<f32>,
    pub tomorrow_max_price: Option<f32>,
    pub tomorrow_avg_price: Option<f32>,
    pub tomorrow_median_price: Option<f32>,
}

/// Individual price block
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceBlockData {
    pub timestamp: DateTime<Utc>,
    pub price: f32,
    /// Buy price the planner used (energy + HDO fee + operator fee; fixed price when not on spot)
    #[serde(default)]
    pub effective_buy_price: Option<f32>,
    pub block_type: String,           // "charge", "discharge", "self-use"
    pub target_soc: Option<f32>,      // Target SOC for charge/discharge blocks
    pub strategy: Option<String>,     // Strategy that chose this mode
    pub expected_profit: Option<f32>, // Expected profit for this block (CZK)
    pub reason: Option<String>,       // Detailed reason for the decision
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_uid: Option<String>, // Decision UID for debugging (e.g., "winter_adaptive_v2:scheduled_charge")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_info: Option<crate::strategy::BlockDebugInfo>, // Debug info (only when log_level=debug)
    pub is_historical: bool, // True if block is in the past (shows regenerated schedule, not actual history)
    /// Forecast PV power (kW, mean over the block) for blocks that have not ended yet,
    /// `None` for past blocks and where no forecast covers the block
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solar_forecast_kw: Option<f32>,
    /// The same forecast before the PV forecast correction (brief H34); `None` like
    /// `solar_forecast_kw`, and when no correction is in force
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solar_forecast_raw_kw: Option<f32>,
    /// Minimum SOC (%) Back Up Mode keeps, for blocks that run as Back Up Mode in the Back Up
    /// default mode (brief H19); `None` otherwise
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_min_soc_pct: Option<u8>,
    /// Where the price came from when not the HA price entity: `"ote_fallback"` (brief H35)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<String>,
    /// Market spot price (CZK/kWh) for the chart: the block price on spot buy, the spot sell
    /// price plus the sell fee under fixed buy; `None` when no spot price is known
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_spot_price: Option<f32>,
}

/// System health data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemHealthData {
    pub inverter_source: bool,
    pub price_source: bool,
    pub last_update: DateTime<Utc>,
    pub errors: Vec<String>,
}

/// Query error types
#[derive(Debug)]
pub enum QueryError {
    ChannelClosed,
    ResponseTimeout,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ChannelClosed => write!(f, "Query channel closed"),
            Self::ResponseTimeout => write!(f, "Response timeout"),
        }
    }
}

impl std::error::Error for QueryError {}

/// Config update error types
#[derive(Debug)]
pub enum ConfigUpdateError {
    ChannelClosed,
}

impl std::fmt::Display for ConfigUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ChannelClosed => write!(f, "Config update channel closed"),
        }
    }
}

impl std::error::Error for ConfigUpdateError {}

type InverterQuery<'a> = (
    &'a Inverter,
    &'a CurrentMode,
    Option<&'a BatteryStatus>,
    Option<&'a GridPower>,
    Option<&'a PowerGeneration>,
    Option<&'a InverterStatus>,
    Option<&'a RawInverterState>,
);

/// Extract strategy name and expected profit from reason string
/// Format: "Strategy - reason (expected profit: X.XX CZK)"
fn extract_strategy_info(reason: &str) -> (Option<String>, Option<f32>) {
    // Try to extract strategy name (before first " - ")
    let strategy = reason.split(" - ").next().map(|s| s.trim().to_string());

    // Try to extract profit (in parentheses at end)
    let profit = if let Some(start) = reason.rfind("expected profit: ") {
        let profit_str = &reason[start + 17..]; // Skip "expected profit: "
        if let Some(end) = profit_str.find(" CZK") {
            profit_str[..end].trim().parse::<f32>().ok()
        } else {
            None
        }
    } else {
        None
    };

    (strategy, profit)
}

/// ECS system that processes web query requests
#[allow(clippy::too_many_arguments)]
#[expect(clippy::type_complexity)]
pub fn web_query_system(
    debug_config: Res<DebugModeConfig>,
    system_config: Res<SystemConfig>,
    timezone_config: Option<Res<TimezoneConfig>>,
    mut channel: ResMut<WebQueryChannel>,
    inverters: Query<InverterQuery>,
    schedule: Query<&OperationSchedule>,
    price_data: Query<&SpotPriceData>,
    price_analysis: Query<&PriceAnalysis>,
    battery_history: Res<BatteryHistory>,
    pv_history: Res<PvHistory>,
    consumption_history: Option<Res<ConsumptionHistory>>,
    consumption_history_config: Option<Res<ConsumptionHistoryConfig>>,
    hdo_data: Option<Res<crate::async_systems::HdoScheduleData>>,
    solar_forecast: Option<Res<crate::async_systems::SolarForecastData>>,
    (user_control, cost_basis, price_feed): (
        Option<Res<UserControlResource>>,
        Option<Res<crate::battery_cost_basis::BatteryCostTracker>>,
        Option<Res<crate::price_feed::PriceFeedStatusResource>>,
    ),
) {
    // Process all pending queries
    while let Ok(request) = channel.receiver.try_recv() {
        trace!(
            "Processing web query: {:?}",
            std::any::type_name_of_val(&request.query_type)
        );

        let response = match request.query_type {
            QueryType::Dashboard => WebQueryResponse {
                battery_cost_basis: cost_basis
                    .as_deref()
                    .map(|t| BatteryCostBasisInfo::from_basis(&t.basis)),
                price_feed: price_feed.as_deref().map(|p| p.snapshot()),
                ..build_dashboard_response(
                    &debug_config,
                    &system_config,
                    timezone_config.as_deref(),
                    &inverters,
                    &schedule,
                    &price_data,
                    &price_analysis,
                    &battery_history,
                    &pv_history,
                    consumption_history.as_deref(),
                    consumption_history_config.as_deref(),
                    hdo_data.as_deref(),
                    solar_forecast.as_deref(),
                    user_control.as_deref().map(|uc| &uc.state),
                )
            },
        };

        // Send response (ignore if receiver dropped)
        let _ = request.response_tx.send(response);
    }
}

/// Consumption statistics for the dashboard: EMA, today's and yesterday's import, hourly profile.
/// `None` only when none of them is known. The hourly profile alone is enough: a site whose
/// history has no daily summaries yet still gets its profile on the chart.
fn compute_consumption_stats(
    consumption_history: Option<&ConsumptionHistory>,
    consumption_history_config: Option<&ConsumptionHistoryConfig>,
    now: DateTime<Utc>,
) -> Option<ConsumptionStats> {
    // Determine EMA window (days) from config if available, otherwise default to 7
    let ema_days = consumption_history_config
        .map(|cfg| cfg.ema_days)
        .unwrap_or(7);

    let mut ema_kwh: Option<f32> = None;
    let mut today_import_kwh: Option<f32> = None;
    let mut yesterday_import_kwh: Option<f32> = None;

    if let Some(history) = consumption_history {
        // EMA based on historical daily consumption values
        let values = history.consumption_values();
        if history.has_sufficient_data(ema_days) {
            ema_kwh = calculate_ema(&values, ema_days);
        }

        // Today and yesterday imports from history summaries (newest first)
        let today_date = now.date_naive();
        let yesterday_date = today_date.pred_opt().unwrap_or(today_date);

        for summary in history.summaries().iter() {
            let date = summary.date.date_naive();
            if date == today_date && today_import_kwh.is_none() {
                today_import_kwh = Some(summary.grid_import_kwh);
            } else if date == yesterday_date && yesterday_import_kwh.is_none() {
                yesterday_import_kwh = Some(summary.grid_import_kwh);
            }

            if today_import_kwh.is_some() && yesterday_import_kwh.is_some() {
                break;
            }
        }
    }

    // Hourly profile, indexed by UTC hour
    let hourly_consumption_profile = consumption_history
        .and_then(|h| h.hourly_profile())
        .map(|p| p.hourly_avg_kwh.to_vec());

    if ema_kwh.is_none()
        && today_import_kwh.is_none()
        && yesterday_import_kwh.is_none()
        && hourly_consumption_profile.is_none()
    {
        return None;
    }
    Some(ConsumptionStats {
        ema_kwh,
        ema_days,
        today_import_kwh,
        yesterday_import_kwh,
        hourly_consumption_profile,
    })
}

/// HDO schedule for the chart. The grid fees come from the pricing config, the same values
/// `calculate_effective_prices` adds to the planner's buy price, so the chart and the plan agree.
fn hdo_schedule_info(
    hdo: &crate::async_systems::HdoScheduleData,
    pricing_config: &fluxion_types::config::PricingConfig,
) -> HdoScheduleInfo {
    let low_tariff_czk = pricing_config.hdo_low_tariff_czk;
    let high_tariff_czk = pricing_config.hdo_high_tariff_czk;
    if hdo.low_tariff_periods.is_empty() {
        warn!(
            "⚠️ HDO schedule has 0 low tariff periods! last_updated: {:?}",
            hdo.last_updated
        );
    } else {
        debug!(
            "📊 HDO schedule for web: {} periods, low={:.2} CZK, high={:.2} CZK",
            hdo.low_tariff_periods.len(),
            low_tariff_czk,
            high_tariff_czk
        );
    }
    HdoScheduleInfo {
        low_tariff_periods: hdo.low_tariff_periods.clone(),
        low_tariff_czk,
        high_tariff_czk,
        last_updated: hdo.last_updated.map(|t| t.to_rfc3339()),
    }
}

///Build dashboard response from ECS queries
#[allow(clippy::too_many_arguments)]
fn build_dashboard_response(
    debug_config: &DebugModeConfig,
    system_config: &SystemConfig,
    timezone_config: Option<&TimezoneConfig>,
    inverters: &Query<InverterQuery>,
    schedule: &Query<&OperationSchedule>,
    price_data: &Query<&SpotPriceData>,
    price_analysis: &Query<&PriceAnalysis>,
    battery_history: &BatteryHistory,
    pv_history: &PvHistory,
    consumption_history: Option<&ConsumptionHistory>,
    consumption_history_config: Option<&ConsumptionHistoryConfig>,
    hdo_data: Option<&crate::async_systems::HdoScheduleData>,
    solar_forecast_data: Option<&crate::async_systems::SolarForecastData>,
    user_control: Option<&UserControlState>,
) -> WebQueryResponse {
    let now = Utc::now();

    // The schedule as the executor runs it: planner Self-Use is Back Up Mode in the Back Up
    // default mode. Display only; the planner's schedule stays unchanged.
    let display_schedule = schedule
        .single()
        .ok()
        .map(|sched| effective_display_schedule(sched, user_control));
    // Back Up minimum shown next to blocks that run as Back Up Mode in the Back Up default mode
    let backup_display_min_soc = user_control
        .filter(|uc| uc.default_mode == DefaultMode::Backup)
        .map(|uc| uc.backup_min_soc_pct);

    // Compute consumption statistics (EMA, imports, hourly profile) early for use in inverter data
    let consumption_stats =
        compute_consumption_stats(consumption_history, consumption_history_config, now);

    // Extract EMA for use in inverter data
    let grid_import_ema = consumption_stats.as_ref().and_then(|stats| stats.ema_kwh);

    // Query inverter data
    let inverter_data: Vec<InverterData> = inverters
        .iter()
        .map(|(inv, mode, battery, grid, pv, status, raw_state)| {
            InverterData {
                // Core identification
                id: inv.id.clone(),
                topology: get_topology_string(&inv.id, system_config),

                // Current mode (planned by FluxION)
                mode: format!("{}", mode.mode),
                mode_reason: mode.reason.clone(),
                // Actual mode from inverter hardware
                actual_mode: raw_state.map(|r| format!("{}", r.state.work_mode)),
                // Whether actual mode matches planned mode
                mode_synced: raw_state
                    .map(|r| r.state.work_mode == mode.mode)
                    .unwrap_or(false),

                // Battery
                battery_soc: battery.map(|b| b.soc_percent as f32).unwrap_or(0.0),
                battery_power_w: battery.map(|b| b.power_w as f32).unwrap_or(0.0),
                battery_voltage_v: battery.map(|b| b.voltage_v).unwrap_or(0.0),
                battery_current_a: battery.map(|b| b.current_a).unwrap_or(0.0),
                battery_temperature_c: battery.map(|b| b.temperature_c).unwrap_or(0.0),

                // Grid
                grid_power_w: grid.map(|g| g.net_import_w as f32).unwrap_or(0.0),
                grid_voltage_v: grid.map(|g| g.grid_voltage_v).unwrap_or(0.0),
                grid_frequency_hz: grid.map(|g| g.grid_frequency_hz).unwrap_or(0.0),

                // PV Generation
                pv_power_w: pv.map(|p| p.current_power_w as f32).unwrap_or(0.0),
                pv1_power_w: pv.map(|p| p.pv1_power_w as f32).unwrap_or(0.0),
                pv2_power_w: pv.map(|p| p.pv2_power_w as f32).unwrap_or(0.0),
                daily_energy_kwh: pv.map(|p| p.daily_energy_kwh).unwrap_or(0.0),
                total_energy_kwh: pv.map(|p| p.total_energy_kwh).unwrap_or(0.0),

                // Status
                online: status.map(|s| s.connection_healthy).unwrap_or(false),
                run_mode: status
                    .map(|s| format!("{:?}", s.run_mode))
                    .unwrap_or_else(|| "Unknown".to_string()),
                error_code: status.map(|s| s.error_code).unwrap_or(0),
                inverter_temperature_c: status.map(|s| s.temperature_c).unwrap_or(0.0),

                // Extended data from RawInverterState
                house_load_w: raw_state.and_then(|r| r.state.house_load_w),
                grid_import_w: raw_state.and_then(|r| r.state.grid_import_w),
                grid_export_w: raw_state.and_then(|r| r.state.grid_export_w),
                grid_import_today_kwh: raw_state.and_then(|r| r.state.grid_import_today_kwh),
                grid_export_today_kwh: raw_state.and_then(|r| r.state.grid_export_today_kwh),
                inverter_frequency_hz: raw_state.and_then(|r| r.state.inverter_frequency_hz),
                inverter_voltage_v: raw_state.and_then(|r| r.state.inverter_voltage_v),
                inverter_current_a: raw_state.and_then(|r| r.state.inverter_current_a),
                inverter_power_w: raw_state.and_then(|r| r.state.inverter_power_w),
                battery_capacity_kwh: raw_state.and_then(|r| r.state.battery_capacity_kwh),
                battery_input_energy_today_kwh: raw_state
                    .and_then(|r| r.state.battery_input_energy_today_kwh),
                battery_output_energy_today_kwh: raw_state
                    .and_then(|r| r.state.battery_output_energy_today_kwh),
                today_solar_energy_kwh: raw_state.and_then(|r| r.state.today_solar_energy_kwh),
                total_solar_energy_kwh: raw_state.and_then(|r| r.state.total_solar_energy_kwh),
                grid_import_ema_kwh: grid_import_ema,
            }
        })
        .collect();

    // Query schedule data
    let schedule_data = display_schedule.as_ref().and_then(|sched| {
        sched.get_current_mode(now).map(|current| {
            // Find next change
            let next_change = sched
                .scheduled_blocks
                .iter()
                .find(|block| block.block_start > now)
                .map(|block| block.block_start);

            // Extract strategy and profit from reason string
            // Format: "Strategy - reason (expected profit: X.XX CZK)"
            let (strategy, profit) = extract_strategy_info(&current.reason);

            // Calculate total expected profit from all blocks
            let total_profit = sched
                .scheduled_blocks
                .iter()
                .filter_map(|block| extract_strategy_info(&block.reason).1)
                .sum::<f32>();

            // Calculate schedule metadata
            let total_blocks = sched.scheduled_blocks.len();
            let schedule_hours = total_blocks as f32 / 4.0;
            let schedule_ends_at = sched.scheduled_blocks.last().map(|b| b.block_start);

            ScheduleData {
                current_mode: format!("{}", current.mode),
                current_reason: current.reason.clone(),
                current_strategy: strategy,
                expected_profit: profit,
                next_change,
                blocks_today: sched.scheduled_blocks.len(),
                target_soc_max: system_config.control_config.max_battery_soc,
                target_soc_min: system_config.control_config.min_battery_soc,
                total_expected_profit: Some(total_profit),
                total_blocks_scheduled: total_blocks,
                schedule_hours,
                schedule_generated_at: sched.generated_at,
                schedule_ends_at,
            }
        })
    });

    // Query price data and enrich with schedule info
    let price_data_result =
        price_data
            .single()
            .ok()
            .zip(price_analysis.single().ok())
            .map(|(prices, analysis)| {
                // Get schedule for matching blocks with strategy info (effective modes)
                let sched = display_schedule.as_ref();

                // Per-block PV forecast aligned with the price blocks
                let price_block_starts: Vec<DateTime<Utc>> = prices
                    .time_block_prices
                    .iter()
                    .map(|b| b.block_start)
                    .collect();
                let solar_forecast_kwh = crate::async_systems::solar_block_forecast_covered(
                    solar_forecast_data,
                    &price_block_starts,
                );
                // Raw forecast only when a correction changes it
                let solar_forecast_raw_kwh = solar_forecast_data
                    .filter(|sf| sf.correction.is_some_and(|c| c.is_applied()))
                    .and_then(|sf| {
                        crate::async_systems::solar_block_forecast_raw_covered(
                            Some(sf),
                            &price_block_starts,
                        )
                    });

                let fixed_buy = !system_config.pricing_config.use_spot_prices_to_buy;
                let sell_fee_czk = system_config.pricing_config.spot_sell_fee_czk;

                // Build price blocks with classification
                let blocks: Vec<PriceBlockData> = prices
                    .time_block_prices
                    .iter()
                    .enumerate()
                    .map(|(idx, block)| {
                        // CRITICAL: Match schedule blocks by TIMESTAMP, not array index
                        // This is essential because schedule may have filtered past blocks,
                        // causing index misalignment with price data blocks.
                        let (
                            block_type,
                            target_soc,
                            strategy,
                            profit,
                            reason,
                            decision_uid,
                            debug_info,
                        ) = sched
                            .and_then(|s| {
                                // Find the scheduled block that matches this price block's timestamp
                                s.scheduled_blocks
                                    .iter()
                                    .find(|sb| sb.block_start == block.block_start)
                            })
                            .map(|sb| {
                                let (strat, prof) = extract_strategy_info(&sb.reason);
                                let block_type_str = match sb.mode {
                                    InverterOperationMode::ForceCharge => "charge",
                                    InverterOperationMode::ForceDischarge => "discharge",
                                    InverterOperationMode::SelfUse => "self-use",
                                    InverterOperationMode::FeedinPriority => "feedin-priority",
                                    InverterOperationMode::BackUpMode => "backup",
                                    InverterOperationMode::NoChargeNoDischarge => {
                                        "no-charge-discharge"
                                    }
                                };
                                let target_soc = match sb.mode {
                                    InverterOperationMode::ForceCharge => {
                                        Some(system_config.control_config.max_battery_soc)
                                    }
                                    InverterOperationMode::ForceDischarge => {
                                        Some(system_config.control_config.min_battery_soc)
                                    }
                                    InverterOperationMode::SelfUse
                                    | InverterOperationMode::BackUpMode
                                    | InverterOperationMode::FeedinPriority
                                    | InverterOperationMode::NoChargeNoDischarge => None,
                                };
                                (
                                    block_type_str.to_string(),
                                    target_soc,
                                    strat,
                                    prof,
                                    Some(sb.reason.clone()),
                                    sb.decision_uid.clone(),
                                    sb.debug_info.clone(),
                                )
                            })
                            .unwrap_or_else(|| {
                                // Fallback: No matching schedule block found
                                // Check if this is a charge/discharge block from analysis
                                if analysis.charge_blocks.contains(&idx) {
                                    (
                                        "charge".to_string(),
                                        Some(system_config.control_config.max_battery_soc),
                                        Some("Time-Aware Charge".to_string()),
                                        None,
                                        Some(format!(
                                            "Time-Aware Charge - Cheapest block ({:.3} CZK/kWh)",
                                            block.buy_energy_price_czk_per_kwh()
                                        )),
                                        None,
                                        None,
                                    )
                                } else if analysis.discharge_blocks.contains(&idx) {
                                    (
                                        "discharge".to_string(),
                                        Some(system_config.control_config.min_battery_soc),
                                        Some("Winter-Peak-Discharge".to_string()),
                                        None,
                                        Some(format!(
                                            "Winter-Peak-Discharge - Peak price ({:.3} CZK/kWh)",
                                            block.price_czk_per_kwh
                                        )),
                                        None,
                                        None,
                                    )
                                } else {
                                    // Default to self-use with strategy name
                                    (
                                        "self-use".to_string(),
                                        None,
                                        Some("Self-Use".to_string()),
                                        None,
                                        Some(format!(
                                            "Self-Use - Normal operation ({:.3} CZK/kWh)",
                                            block.price_czk_per_kwh
                                        )),
                                        None,
                                        None,
                                    )
                                }
                            });

                        let block_type_is_backup = block_type == "backup";
                        let block_end = block.block_start
                            + chrono::Duration::minutes(i64::from(block.duration_minutes));
                        let solar_forecast_kw = solar_forecast_kwh
                            .as_ref()
                            .and_then(|f| f.get(idx).copied().flatten())
                            .filter(|_| block_end > now)
                            // Forecast values are kWh per 15-min block
                            .map(|kwh| kwh * 4.0);
                        let solar_forecast_raw_kw = solar_forecast_raw_kwh
                            .as_ref()
                            .and_then(|f| f.get(idx).copied().flatten())
                            .filter(|_| block_end > now)
                            .map(|kwh| kwh * 4.0);

                        PriceBlockData {
                            timestamp: block.block_start,
                            price: block.price_czk_per_kwh,
                            effective_buy_price: Some(block.effective_price_czk_per_kwh),
                            block_type,
                            target_soc,
                            strategy,
                            expected_profit: profit,
                            reason,
                            decision_uid,
                            debug_info,
                            is_historical: block.block_start < now, // Mark past blocks as historical (regenerated, not actual)
                            solar_forecast_kw,
                            solar_forecast_raw_kw,
                            backup_min_soc_pct: backup_display_min_soc
                                .filter(|_| block_type_is_backup),
                            price_source: prices
                                .is_fallback_block(block.block_start)
                                .then(|| crate::price_feed::PRICE_SOURCE_OTE_FALLBACK.to_owned()),
                            market_spot_price: chart_market_spot_price(
                                block,
                                fixed_buy,
                                sell_fee_czk,
                            ),
                        }
                    })
                    .collect();

                // Find current price (closest to now)
                let current_price = prices
                    .time_block_prices
                    .iter()
                    .min_by_key(|b| (b.block_start - now).num_seconds().abs())
                    .map(|b| b.price_czk_per_kwh)
                    .unwrap_or(0.0);

                // Separate today and tomorrow prices based on dates
                let today_date = now.date_naive();
                let tomorrow_date = today_date + chrono::Duration::days(1);

                let today_prices: Vec<f32> = prices
                    .time_block_prices
                    .iter()
                    .filter(|b| b.block_start.date_naive() == today_date)
                    .map(|b| b.price_czk_per_kwh)
                    .collect();

                let tomorrow_prices: Vec<f32> = prices
                    .time_block_prices
                    .iter()
                    .filter(|b| b.block_start.date_naive() == tomorrow_date)
                    .map(|b| b.price_czk_per_kwh)
                    .collect();

                // Calculate today's statistics
                let today_min_price = today_prices
                    .iter()
                    .copied()
                    .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                    .unwrap_or(0.0);
                let today_max_price = today_prices
                    .iter()
                    .copied()
                    .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                    .unwrap_or(0.0);
                let today_avg_price = if !today_prices.is_empty() {
                    today_prices.iter().sum::<f32>() / today_prices.len() as f32
                } else {
                    0.0
                };
                let today_median_price = calculate_median(&today_prices);

                // Calculate tomorrow's statistics (may not be available yet)
                let (
                    tomorrow_min_price,
                    tomorrow_max_price,
                    tomorrow_avg_price,
                    tomorrow_median_price,
                ) = if !tomorrow_prices.is_empty() {
                    let min = tomorrow_prices
                        .iter()
                        .copied()
                        .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                        .unwrap_or(0.0);
                    let max = tomorrow_prices
                        .iter()
                        .copied()
                        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                        .unwrap_or(0.0);
                    let avg = tomorrow_prices.iter().sum::<f32>() / tomorrow_prices.len() as f32;
                    let median = calculate_median(&tomorrow_prices);
                    (Some(min), Some(max), Some(avg), Some(median))
                } else {
                    (None, None, None, None)
                };

                PriceData {
                    current_price,
                    min_price: analysis.price_range.min_czk_per_kwh,
                    max_price: analysis.price_range.max_czk_per_kwh,
                    avg_price: analysis.price_range.avg_czk_per_kwh,
                    blocks,
                    today_min_price,
                    today_max_price,
                    today_avg_price,
                    today_median_price,
                    tomorrow_min_price,
                    tomorrow_max_price,
                    tomorrow_avg_price,
                    tomorrow_median_price,
                }
            });

    // Build health status
    let has_inverter_data = !inverter_data.is_empty();
    let has_price_data = price_data.single().is_ok();

    let health = SystemHealthData {
        inverter_source: has_inverter_data,
        price_source: has_price_data,
        last_update: now,
        errors: vec![],
    };

    // Fallback for today's import from live inverter data if history is missing
    let consumption_stats = if let Some(mut stats) = consumption_stats {
        if stats.today_import_kwh.is_none() {
            let live_today_import: f32 = inverter_data
                .iter()
                .filter_map(|inv| inv.grid_import_today_kwh)
                .sum();
            if live_today_import > 0.0 {
                stats.today_import_kwh = Some(live_today_import);
            }
        }
        Some(stats)
    } else {
        None
    };

    // Convert battery history to response format
    let battery_soc_history = if !battery_history.is_empty() {
        let history_points: Vec<BatterySocHistoryPoint> = battery_history
            .points_chronological()
            .iter()
            .map(|point| BatterySocHistoryPoint {
                timestamp: point.timestamp,
                soc: point.soc,
            })
            .collect();

        debug!(
            "📊 Sending {} battery history points to web (oldest: {:.1}%, newest: {:.1}%)",
            history_points.len(),
            history_points.first().map(|p| p.soc).unwrap_or(0.0),
            history_points.last().map(|p| p.soc).unwrap_or(0.0)
        );

        Some(history_points)
    } else {
        debug!("📊 No battery history available yet");
        None
    };

    // Convert PV generation history to response format
    let pv_generation_history = if !pv_history.is_empty() {
        let pv_points: Vec<PvGenerationHistoryPoint> = pv_history
            .points_chronological()
            .iter()
            .map(|point| PvGenerationHistoryPoint {
                timestamp: point.timestamp,
                power_w: point.power_w,
            })
            .collect();

        debug!(
            "☀️ Sending {} PV history points to web (oldest: {:.0}W, newest: {:.0}W)",
            pv_points.len(),
            pv_points.first().map(|p| p.power_w).unwrap_or(0.0),
            pv_points.last().map(|p| p.power_w).unwrap_or(0.0)
        );

        Some(pv_points)
    } else {
        debug!("☀️ No PV generation history available yet");
        None
    };

    trace!(
        "Built dashboard response: {} inverters, schedule={}, prices={}, battery_history={}, pv_history={}",
        inverter_data.len(),
        schedule_data.is_some(),
        price_data_result.is_some(),
        battery_soc_history.is_some(),
        pv_generation_history.is_some()
    );

    let (display_timezone, timezone_source) = resolve_display_timezone(
        timezone_config
            .and_then(|tz| tz.timezone.as_deref())
            .or(system_config.system_config.timezone.as_deref()),
        system_config.system_config.display_timezone.as_deref(),
    );
    // Night detection and yesterday's PV use local time; UTC when no timezone is known
    let prediction_timezone = display_timezone
        .as_deref()
        .and_then(|tz| tz.parse::<chrono_tz::Tz>().ok())
        .unwrap_or(chrono_tz::UTC);

    // Calculate battery SOC predictions based on schedule
    let battery_soc_prediction = display_schedule.as_ref().and_then(|sched| {
        // Get current battery SOC from first inverter
        let current_soc = inverter_data
            .first()
            .map(|inv| inv.battery_soc)
            .unwrap_or(50.0);

        // Get current house load and PV power (fallback only, near-term blocks)
        let house_load_w = inverter_data.first().and_then(|inv| inv.house_load_w);
        let pv_power_w = inverter_data.first().map(|inv| inv.pv_power_w);

        // Per-block inputs: 7-day load profile, PV forecast and yesterday's PV history
        let block_starts: Vec<DateTime<Utc>> = sched
            .scheduled_blocks
            .iter()
            .map(|b| b.block_start)
            .collect();
        let solar_block_kwh =
            crate::async_systems::solar_block_forecast(solar_forecast_data, &block_starts);
        let pv_history_w: Vec<(DateTime<Utc>, f32)> = pv_generation_history
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|p| (p.timestamp, p.power_w))
            .collect();
        let hourly_load_profile_kwh = consumption_stats
            .as_ref()
            .and_then(|stats| stats.hourly_consumption_profile.as_deref());
        let prediction_sources = crate::components::battery_predictor::PredictionSources {
            now,
            timezone: prediction_timezone,
            hourly_load_profile_kwh,
            solar_block_kwh: solar_block_kwh.as_deref(),
            pv_history_w: &pv_history_w,
            current_house_load_w: house_load_w,
            current_pv_power_w: pv_power_w,
            average_household_load_kw: system_config.control_config.average_household_load_kw,
        };
        let inputs = crate::components::battery_predictor::build_prediction_inputs(
            sched,
            &prediction_sources,
        );

        // Generate prediction using configured charge/discharge rates
        let prediction = predict_display_soc(
            sched,
            &system_config.control_config,
            current_soc,
            &inputs,
            user_control,
        );

        if prediction.is_empty() {
            debug!("📈 No battery SOC predictions generated (empty schedule)");
            None
        } else {
            let prediction_points: Vec<BatterySocPredictionPoint> = prediction
                .points()
                .iter()
                .map(|point| BatterySocPredictionPoint {
                    timestamp: point.timestamp,
                    soc: point.soc_percent,
                })
                .collect();

            debug!(
                "📈 Generated {} battery SOC predictions (start: {:.1}%, end: {:.1}%)",
                prediction_points.len(),
                prediction_points.first().map(|p| p.soc).unwrap_or(0.0),
                prediction_points.last().map(|p| p.soc).unwrap_or(0.0)
            );

            Some(prediction_points)
        }
    });

    // Build HDO schedule info for chart display
    let hdo_schedule = hdo_data.map(|hdo| hdo_schedule_info(hdo, &system_config.pricing_config));

    // Build pricing fees from config
    let pricing_fees = Some(PricingFees {
        buy_fee_czk: if system_config.pricing_config.use_spot_prices_to_buy {
            system_config.pricing_config.spot_buy_fee_czk
        } else {
            0.0
        },
        sell_fee_czk: system_config.pricing_config.spot_sell_fee_czk,
        fixed_buy: !system_config.pricing_config.use_spot_prices_to_buy,
    });

    // Build solar forecast info
    // Get actual solar energy today from inverters (sum all inverters)
    let actual_solar_today: Option<f32> = {
        let sum: f32 = inverter_data
            .iter()
            .filter_map(|inv| inv.today_solar_energy_kwh)
            .sum();
        if sum > 0.0 { Some(sum) } else { None }
    };

    let solar_forecast = solar_forecast_data.map(|sf| {
        let has_data = sf.total_today_kwh > 0.0
            || sf.remaining_today_kwh > 0.0
            || sf.tomorrow_kwh > 0.0;

        // Calculate accuracy: (actual - predicted) / predicted * 100
        // Positive = actual is higher than predicted, negative = actual is lower
        let accuracy_percent = match (actual_solar_today, sf.total_today_kwh > 0.0) {
            (Some(actual), true) => {
                let diff_percent = ((actual - sf.total_today_kwh) / sf.total_today_kwh) * 100.0;
                Some(diff_percent)
            }
            _ => None,
        };

        debug!(
            "☀️ Solar forecast for web: predicted={:.1} kWh, actual={:?} kWh, remaining={:.1} kWh, tomorrow={:.1} kWh, accuracy={:?}%",
            sf.total_today_kwh, actual_solar_today, sf.remaining_today_kwh, sf.tomorrow_kwh, accuracy_percent
        );

        SolarForecastInfo {
            total_today_kwh: sf.total_today_kwh,
            remaining_today_kwh: sf.remaining_today_kwh,
            tomorrow_kwh: sf.tomorrow_kwh,
            actual_today_kwh: actual_solar_today,
            accuracy_percent,
            available: has_data,
            correction: sf.correction,
        }
    });

    if solar_forecast.is_none() {
        debug!("☀️ Solar forecast resource not available in ECS");
    }

    WebQueryResponse {
        timestamp: now,
        debug_mode: debug_config.is_enabled(),
        mode_control_enabled: system_config.control_config.mode_control_enabled,
        inverters: inverter_data,
        schedule: schedule_data,
        prices: price_data_result,
        health,
        timezone: display_timezone,
        timezone_source,
        battery_soc_history,
        battery_soc_prediction,
        pv_generation_history,
        consumption_stats,
        hdo_schedule,
        pricing_fees,
        solar_forecast,
        battery_cost_basis: None,
        price_feed: None,
    }
}

/// Market spot price of a block for the price chart. Under fixed buy the block price is the
/// fixed buy price, so the spot price is the spot sell price plus the sell fee (None when sell
/// is fixed too); on spot buy the block price is the spot price.
fn chart_market_spot_price(
    block: &fluxion_types::pricing::TimeBlockPrice,
    fixed_buy: bool,
    sell_fee_czk: f32,
) -> Option<f32> {
    if fixed_buy {
        block
            .spot_sell_price_czk_per_kwh
            .map(|sell| sell + sell_fee_czk)
    } else {
        Some(block.price_czk_per_kwh)
    }
}

/// Calculate median of a slice of f32 values
fn calculate_median(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

/// Helper to determine topology string from config
fn get_topology_string(inverter_id: &str, config: &SystemConfig) -> String {
    if let Some(inv_config) = config.inverters.iter().find(|i| i.id == inverter_id) {
        match &inv_config.topology {
            crate::resources::InverterTopology::Independent => "Independent".to_string(),
            crate::resources::InverterTopology::Master { slave_ids } => {
                format!("Master ({} slaves)", slave_ids.len())
            }
            crate::resources::InverterTopology::Slave { master_id } => {
                format!("Slave of {}", master_id)
            }
        }
    } else {
        "Unknown".to_string()
    }
}

/// Predicted SOC for the dashboard over `display_schedule` (effective modes, see
/// [`effective_display_schedule`]), at the configured charge rate both ways. Back Up Mode
/// blocks hold the Back Up floor, the same floor the planner uses
/// (`scheduling::backup_planner_floor`), so it follows the default-mode switch on the next query.
pub fn predict_display_soc(
    display_schedule: &OperationSchedule,
    control_config: &crate::resources::ControlConfig,
    current_soc: f32,
    inputs: &crate::components::battery_predictor::PredictionInputs,
    user_control: Option<&UserControlState>,
) -> crate::components::battery_predictor::BatteryPrediction {
    crate::components::battery_predictor::predict_battery_soc_with_inputs(
        display_schedule,
        control_config,
        current_soc,
        Some(control_config.max_battery_charge_rate_kw),
        Some(control_config.max_battery_charge_rate_kw),
        inputs,
        crate::scheduling::backup_planner_floor(
            user_control,
            control_config.min_battery_soc,
            control_config.max_battery_soc,
        ),
    )
}

/// Copy of the planner schedule with each block's mode replaced by the mode the executor runs
/// ([`UserControlState::effective_mode_at`]): planner Self-Use is Back Up Mode in the Back Up
/// default mode unless a fixed slot covers the block. Used for display and the SOC prediction.
pub fn effective_display_schedule(
    schedule: &OperationSchedule,
    user_control: Option<&UserControlState>,
) -> OperationSchedule {
    let mut display = schedule.clone();
    if let Some(uc) = user_control {
        for block in &mut display.scheduled_blocks {
            block.mode = uc.effective_mode_at(block.mode, block.block_start);
        }
    }
    display
}

#[cfg(test)]
mod tests {
    use super::*;

    fn self_use_schedule(start: DateTime<Utc>, count: usize) -> OperationSchedule {
        OperationSchedule {
            scheduled_blocks: (0..count)
                .map(|i| ScheduledMode {
                    block_start: start + chrono::Duration::minutes(15 * i as i64),
                    duration_minutes: 15,
                    target_inverters: None,
                    mode: if i == 0 {
                        InverterOperationMode::ForceCharge
                    } else {
                        InverterOperationMode::SelfUse
                    },
                    reason: "Self-Use - test".to_string(),
                    decision_uid: None,
                    debug_info: None,
                })
                .collect(),
            generated_at: start,
            based_on_price_version: start,
        }
    }

    fn backup_state(min_soc: u8) -> UserControlState {
        UserControlState {
            default_mode: DefaultMode::Backup,
            backup_min_soc_pct: min_soc,
            ..Default::default()
        }
    }

    #[test]
    fn display_schedule_shows_back_up_for_self_use_blocks_in_backup_default() {
        let start = Utc::now();
        let planned = self_use_schedule(start, 4);

        let display = effective_display_schedule(&planned, Some(&backup_state(25)));
        let modes: Vec<_> = display.scheduled_blocks.iter().map(|b| b.mode).collect();
        assert_eq!(
            modes,
            vec![
                InverterOperationMode::ForceCharge,
                InverterOperationMode::BackUpMode,
                InverterOperationMode::BackUpMode,
                InverterOperationMode::BackUpMode,
            ]
        );
        // Reasons and the planner's own schedule stay unchanged
        assert_eq!(display.scheduled_blocks[1].reason, "Self-Use - test");
        assert_eq!(
            planned.scheduled_blocks[1].mode,
            InverterOperationMode::SelfUse
        );

        // Self-Use default or no user control: as planned
        let self_use = UserControlState::default();
        for uc in [Some(&self_use), None] {
            let display = effective_display_schedule(&planned, uc);
            assert_eq!(
                display.scheduled_blocks[1].mode,
                InverterOperationMode::SelfUse
            );
        }
    }

    #[test]
    fn predicted_soc_floors_at_backup_min_and_follows_the_switch() {
        let start = Utc::now();
        let mut planned = self_use_schedule(start, 12);
        planned.scheduled_blocks[0].mode = InverterOperationMode::SelfUse;
        let config = crate::resources::ControlConfig {
            min_battery_soc: 10.0,
            hardware_min_battery_soc: 10.0,
            max_battery_soc: 100.0,
            battery_capacity_kwh: 23.0,
            max_battery_charge_rate_kw: 10.0,
            ..Default::default()
        };
        // 2.3 kWh deficit per block = 10 % of the battery
        let inputs = crate::components::battery_predictor::PredictionInputs {
            load_kwh_per_block: vec![2.3; 12],
            pv_kwh_per_block: vec![0.0; 12],
        };
        let last = |uc: Option<&UserControlState>| {
            let display = effective_display_schedule(&planned, uc);
            let p = predict_display_soc(&display, &config, 60.0, &inputs, uc);
            let socs: Vec<f32> = p.points().iter().map(|pt| pt.soc_percent).collect();
            (socs.iter().copied().fold(f32::MAX, f32::min), socs[11])
        };

        let mut state = backup_state(25);
        let (min, end) = last(Some(&state));
        assert!((min - 25.0).abs() < 1e-3 && (end - 25.0).abs() < 1e-3);

        // Flip to Self-Use: the next query drains to the hardware minimum
        state.default_mode = DefaultMode::SelfUse;
        let (_, end) = last(Some(&state));
        assert!((end - 10.0).abs() < 1e-3, "{end}");

        // Back to Backup with a new minimum
        state.default_mode = DefaultMode::Backup;
        state.backup_min_soc_pct = 40;
        let (min, _) = last(Some(&state));
        assert!((min - 40.0).abs() < 1e-3, "{min}");
    }

    fn profile(hourly_avg_kwh: [f32; 24]) -> HourlyConsumptionProfile {
        HourlyConsumptionProfile {
            hourly_avg_kwh,
            days_averaged: 3,
            hourly_p75_kwh: None,
        }
    }

    #[test]
    fn consumption_stats_keep_profile_without_daily_summaries() {
        let mut hourly = [0.5; 24];
        hourly[17] = 2.0;
        let mut history = ConsumptionHistory::new(7);
        history.set_hourly_profile(profile(hourly));
        assert!(history.summaries().is_empty());

        let stats = compute_consumption_stats(Some(&history), None, Utc::now())
            .expect("profile alone is enough for stats");
        assert_eq!(stats.ema_kwh, None);
        assert_eq!(stats.today_import_kwh, None);
        assert_eq!(stats.yesterday_import_kwh, None);
        assert_eq!(stats.ema_days, 7);
        assert_eq!(stats.hourly_consumption_profile, Some(hourly.to_vec()));
    }

    #[test]
    fn consumption_stats_none_without_any_data() {
        let history = ConsumptionHistory::new(7);
        assert!(compute_consumption_stats(Some(&history), None, Utc::now()).is_none());
        assert!(compute_consumption_stats(None, None, Utc::now()).is_none());
    }

    #[test]
    fn consumption_stats_with_summaries_and_profile() {
        let now = Utc::now();
        let mut history = ConsumptionHistory::new(7);
        history.add_summary(DailyEnergySummary {
            date: now,
            consumption_kwh: 10.0,
            solar_production_kwh: 2.0,
            grid_import_kwh: 8.0,
        });
        history.set_hourly_profile(profile([1.0; 24]));
        let stats = compute_consumption_stats(Some(&history), None, now).unwrap();
        assert_eq!(stats.today_import_kwh, Some(8.0));
        assert_eq!(stats.hourly_consumption_profile, Some(vec![1.0; 24]));
    }

    #[test]
    fn hdo_schedule_fees_come_from_pricing_config() {
        // The resource may still carry the strategy's (zero) HDO fees
        let hdo = crate::async_systems::HdoScheduleData {
            low_tariff_periods: vec![("00:00".to_owned(), "06:00".to_owned())],
            high_tariff_czk: 0.0,
            low_tariff_czk: 0.0,
            ..Default::default()
        };
        let pricing = fluxion_types::config::PricingConfig {
            spot_price_entity: "sensor.spot_price".to_owned(),
            tomorrow_price_entity: None,
            buy_price_entity: Some("sensor.buy_price".to_owned()),
            use_spot_prices_to_buy: true,
            use_spot_prices_to_sell: true,
            fixed_buy_price_czk: fluxion_types::config::PriceSchedule::Flat(0.0),
            fixed_sell_price_czk: fluxion_types::config::PriceSchedule::Flat(0.0),
            spot_buy_fee_czk: 0.0,
            spot_sell_fee_czk: 0.0,
            hdo_sensor_entity: "sensor.cez_hdo_raw_data".to_owned(),
            hdo_low_tariff_czk: 0.5,
            hdo_high_tariff_czk: 1.8,
        };

        let info = hdo_schedule_info(&hdo, &pricing);

        assert!((info.low_tariff_czk - 0.5).abs() < f32::EPSILON);
        assert!((info.high_tariff_czk - 1.8).abs() < f32::EPSILON);
        assert_eq!(info.low_tariff_periods, hdo.low_tariff_periods);
    }

    #[test]
    fn chart_market_spot_price_is_the_spot_price_under_fixed_buy() {
        let block = |price: f32, sell: Option<f32>| fluxion_types::pricing::TimeBlockPrice {
            hdo_low_tariff: None,
            block_start: "2026-11-05T10:00:00Z".parse().unwrap(),
            duration_minutes: 15,
            price_czk_per_kwh: price,
            effective_price_czk_per_kwh: price,
            spot_sell_price_czk_per_kwh: sell,
            buy_price_czk_per_kwh: None,
        };

        // Fixed buy with spot sell: the block holds the fixed price, spot = sell + fee
        let fixed_buy_spot_sell = block(2.85, Some(1.0));
        assert_eq!(
            chart_market_spot_price(&fixed_buy_spot_sell, true, 0.25),
            Some(1.25)
        );
        // Fixed buy with fixed sell: no spot price
        assert_eq!(
            chart_market_spot_price(&block(2.85, None), true, 0.25),
            None
        );
        // Spot buy: the block price is the spot price
        assert_eq!(
            chart_market_spot_price(&fixed_buy_spot_sell, false, 0.25),
            Some(2.85)
        );
    }

    #[test]
    fn display_timezone_prefers_home_assistant() {
        assert_eq!(
            resolve_display_timezone(Some("Europe/Prague"), Some("Europe/Berlin")),
            (
                Some("Europe/Prague".to_owned()),
                TimezoneSource::HomeAssistant
            )
        );
    }

    #[test]
    fn display_timezone_falls_back_to_configured() {
        assert_eq!(
            resolve_display_timezone(None, Some("Europe/Berlin")),
            (Some("Europe/Berlin".to_owned()), TimezoneSource::Configured)
        );
        assert_eq!(
            resolve_display_timezone(Some("  "), Some("Europe/Berlin")),
            (Some("Europe/Berlin".to_owned()), TimezoneSource::Configured)
        );
    }

    #[test]
    fn display_timezone_unknown_when_both_unset() {
        assert_eq!(
            resolve_display_timezone(Some("Mars/Olympus"), Some("Europe/Berlin")),
            (Some("Europe/Berlin".to_owned()), TimezoneSource::Configured)
        );
        assert_eq!(
            resolve_display_timezone(None, None),
            (None, TimezoneSource::Unknown)
        );
        assert_eq!(
            resolve_display_timezone(None, Some("")),
            (None, TimezoneSource::Unknown)
        );
    }
}
