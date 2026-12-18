//! Server-side Auto-Print on Stable Weight state machine and GS1 `310n` formatter.
//!
//! All weight comparisons, tolerance checks, hysteresis thresholds, and GS1 AI
//! `310n` conversions execute exclusively with signed 64-bit integer milligrams
//! (`i64`) and zero floating-point arithmetic.

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing::{Level, event};

use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::events::{AutoPrintTriggeredEvent, EdgeEvent, EdgeSubscriptionError};
use crate::print_pipeline::{EdgePrintPipeline, PrintScaleMetadata};
use crate::scale::{ScaleStatus, ScaleWeightSnapshot};
use crate::station::{StationProfileRecord, StationSessionManager, StationStateSnapshot};
use crate::station_reprint::RecordStationPrintJobInput;
use crate::station_routes::{build_station_label_variables, build_station_print_request};

/// Default stability debounce window in milliseconds before Auto-Print fires.
///
/// Chosen to reject transient load-cell settling jitter while keeping tray
/// labeling sub-second on high-throughput catch-weight lines.
pub const DEFAULT_AUTO_PRINT_DEBOUNCE_MS: u64 = 300;

/// Default minimum net weight in milligrams required to begin a weighing cycle (5 g).
pub const DEFAULT_AUTO_PRINT_MIN_WEIGHT_MG: i64 = 5_000;

/// Default zero-return hysteresis threshold in milligrams required to re-arm (2 g).
pub const DEFAULT_AUTO_PRINT_ZERO_RETURN_MG: i64 = 2_000;

/// Default implied decimal count for GS1 AI `310n` (`3103` = grams).
pub const DEFAULT_GS1_310N_DECIMALS: u8 = 3;

/// Maximum supported implied decimal count for GS1 AI `310n` (`3106` = 1 mg).
pub const MAX_GS1_310N_DECIMALS: u8 = 6;

/// Maximum 6-digit integer value representable in a GS1 AI `310n` data field.
const MAX_GS1_310N_VALUE: i128 = 999_999;

/// Milligrams per gram (`1_000` mg = 1 g).
const MG_PER_GRAM: i64 = 1_000;

/// Milligrams per kilogram (`1_000_000` mg = 1 kg).
const MG_PER_KG: i64 = 1_000_000;

/// Station Auto-Print on Stable Weight configuration stored in `station_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPrintConfig {
    /// Whether Auto-Print on Stable Weight is enabled by default for this station.
    #[serde(default)]
    pub enabled: bool,
    /// Continuous stability duration required before dispatching a print (ms).
    #[serde(default = "default_debounce_ms")]
    pub debounce_ms: u64,
    /// Minimum net weight in milligrams required to trigger a weighing cycle.
    #[serde(default = "default_min_weight_mg")]
    pub min_weight_mg: i64,
    /// Maximum net weight in milligrams allowed to re-arm after a printed tray.
    #[serde(default = "default_zero_return_mg")]
    pub zero_return_mg: i64,
    /// Implied decimal places (`0..=6`) for GS1 AI `310n` net weight injection.
    #[serde(default = "default_gs1_310n_decimals")]
    pub gs1_310n_decimals: u8,
}

impl Default for AutoPrintConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            debounce_ms: DEFAULT_AUTO_PRINT_DEBOUNCE_MS,
            min_weight_mg: DEFAULT_AUTO_PRINT_MIN_WEIGHT_MG,
            zero_return_mg: DEFAULT_AUTO_PRINT_ZERO_RETURN_MG,
            gs1_310n_decimals: DEFAULT_GS1_310N_DECIMALS,
        }
    }
}

impl AutoPrintConfig {
    /// Parses an [`AutoPrintConfig`] from a station profile JSON value with safe defaults.
    #[must_use]
    pub fn from_json_value(value: &serde_json::Value) -> Self {
        serde_json::from_value::<Self>(value.clone())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Clamps configuration fields to safe metrological bounds.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.min_weight_mg = self.min_weight_mg.max(0);
        self.zero_return_mg = self.zero_return_mg.clamp(0, self.min_weight_mg);
        self.gs1_310n_decimals = self.gs1_310n_decimals.min(MAX_GS1_310N_DECIMALS);
        self
    }
}

/// Optional product net-weight tolerance bounds in integer milligrams.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightToleranceBounds {
    /// Optional inclusive minimum target net weight in milligrams.
    pub min_target_mg: Option<i64>,
    /// Optional inclusive maximum target net weight in milligrams.
    pub max_target_mg: Option<i64>,
}

/// Server-side Auto-Print on Stable Weight state machine phase.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AutoPrintPhase {
    /// Platter is empty or below `min_weight_mg`, ready for the next tray.
    #[default]
    Idle,
    /// Load is present on the platter and still settling (motion or disarmed).
    Weighing,
    /// Load is stable and in tolerance; waiting for `debounce_ms` to elapse.
    StablePending,
    /// Print was just dispatched for the current weighing cycle.
    Printed,
    /// Waiting for net weight to drop to or below `zero_return_mg` to re-arm.
    WaitZeroReturn,
    /// Stabilized load fell outside the active product tolerance window.
    OutOfTolerance,
    /// Scale reported `OVERLOAD`, `UNDERLOAD`, or `DISCONNECTED`.
    ScaleFault,
}

impl AutoPrintPhase {
    /// Returns the canonical uppercase string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Weighing => "WEIGHING",
            Self::StablePending => "STABLE_PENDING",
            Self::Printed => "PRINTED",
            Self::WaitZeroReturn => "WAIT_ZERO_RETURN",
            Self::OutOfTolerance => "OUT_OF_TOLERANCE",
            Self::ScaleFault => "SCALE_FAULT",
        }
    }
}

impl Display for AutoPrintPhase {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Formatted GS1 Application Identifier `310n` net-weight element (kilograms).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gs1Weight310n {
    /// Four-digit Application Identifier (`"3100"`..=`"3106"`).
    pub ai: String,
    /// Six-digit zero-padded implicit-decimal value (e.g. `"001250"`).
    pub value: String,
    /// Raw concatenated GS1 element string (e.g. `"3103001250"`).
    pub element_string: String,
    /// Human-readable interpretation with parenthesized AI (e.g. `"(3103)001250"`).
    pub hri: String,
}

/// Action emitted by [`AutoPrintStateMachine::evaluate`] or [`AutoPrintStateMachine::tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoPrintAction {
    /// No print dispatch required on this transition.
    None,
    /// Stability debounce held; dispatch a single thermal label for this cycle.
    TriggerPrint {
        /// Monotonic weighing cycle counter for this station.
        cycle_id: u64,
        /// Deterministic idempotency key preventing duplicate cycle prints.
        idempotency_key: String,
        /// Captured net weight in integer milligrams.
        net_mg: i64,
        /// Captured active tare weight in integer milligrams.
        tare_mg: i64,
        /// Captured gross weight in integer milligrams.
        gross_mg: i64,
        /// Logical identifier of the scale that produced the reading.
        scale_id: String,
    },
}

/// Result of one [`AutoPrintStateMachine`] evaluation step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoPrintStep {
    /// Resulting state machine phase after evaluation.
    pub phase: AutoPrintPhase,
    /// Whether the visible phase or alert message changed on this step.
    pub phase_changed: bool,
    /// Optional human-readable operator alert for fault or out-of-tolerance states.
    pub alert: Option<String>,
    /// Optional print trigger action emitted when debounce completes.
    pub action: AutoPrintAction,
}

/// Pure-integer server-side Auto-Print on Stable Weight state machine.
#[derive(Debug, Clone, Default)]
pub struct AutoPrintStateMachine {
    phase: AutoPrintPhase,
    stable_since_ms: Option<i64>,
    require_zero_return: bool,
    cycle_counter: u64,
    last_alert: Option<String>,
    last_snapshot: Option<ScaleWeightSnapshot>,
}

impl AutoPrintStateMachine {
    /// Creates a new state machine initialized in [`AutoPrintPhase::Idle`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current [`AutoPrintPhase`].
    #[must_use]
    pub const fn phase(&self) -> AutoPrintPhase {
        self.phase
    }

    /// Returns the active alert message, if any.
    #[must_use]
    pub fn alert(&self) -> Option<&str> {
        self.last_alert.as_deref()
    }

    /// Evaluates an incoming live [`ScaleWeightSnapshot`] against station weighing rules.
    pub fn evaluate(
        &mut self,
        station_id: &str,
        snapshot: &ScaleWeightSnapshot,
        config: &AutoPrintConfig,
        bounds: WeightToleranceBounds,
        now_ms: i64,
        armed_and_ready: bool,
    ) -> AutoPrintStep {
        self.last_snapshot = Some(snapshot.clone());
        self.evaluate_internal(
            station_id,
            snapshot,
            config,
            bounds,
            now_ms,
            armed_and_ready,
        )
    }

    /// Re-evaluates the latest cached reading when waiting on stability debounce.
    pub fn tick(
        &mut self,
        station_id: &str,
        config: &AutoPrintConfig,
        bounds: WeightToleranceBounds,
        now_ms: i64,
        armed_and_ready: bool,
    ) -> Option<AutoPrintStep> {
        if self.phase != AutoPrintPhase::StablePending {
            return None;
        }
        let snapshot = self.last_snapshot.clone()?;
        Some(self.evaluate_internal(
            station_id,
            &snapshot,
            config,
            bounds,
            now_ms,
            armed_and_ready,
        ))
    }

    fn evaluate_internal(
        &mut self,
        station_id: &str,
        snapshot: &ScaleWeightSnapshot,
        config: &AutoPrintConfig,
        bounds: WeightToleranceBounds,
        now_ms: i64,
        armed_and_ready: bool,
    ) -> AutoPrintStep {
        let prev_phase = self.phase;
        let prev_alert = self.last_alert.clone();

        let (next_phase, next_alert, action) = match snapshot.status {
            ScaleStatus::Overload => {
                self.stable_since_ms = None;
                (
                    AutoPrintPhase::ScaleFault,
                    Some("Scale overload — remove excess load".to_owned()),
                    AutoPrintAction::None,
                )
            }
            ScaleStatus::Underload => {
                self.stable_since_ms = None;
                (
                    AutoPrintPhase::ScaleFault,
                    Some("Scale underload — check platter and zero".to_owned()),
                    AutoPrintAction::None,
                )
            }
            ScaleStatus::Disconnected => {
                self.stable_since_ms = None;
                (
                    AutoPrintPhase::ScaleFault,
                    Some("Scale disconnected — check serial or Ethernet link".to_owned()),
                    AutoPrintAction::None,
                )
            }
            ScaleStatus::Ok | ScaleStatus::Motion => self.evaluate_active_reading(
                station_id,
                snapshot,
                config,
                bounds,
                now_ms,
                armed_and_ready,
            ),
        };

        self.phase = next_phase;
        self.last_alert.clone_from(&next_alert);
        let phase_changed = prev_phase != next_phase || prev_alert != next_alert;

        AutoPrintStep {
            phase: next_phase,
            phase_changed,
            alert: next_alert,
            action,
        }
    }

    fn evaluate_active_reading(
        &mut self,
        station_id: &str,
        snapshot: &ScaleWeightSnapshot,
        config: &AutoPrintConfig,
        bounds: WeightToleranceBounds,
        now_ms: i64,
        armed_and_ready: bool,
    ) -> (AutoPrintPhase, Option<String>, AutoPrintAction) {
        if self.require_zero_return {
            self.stable_since_ms = None;
            if snapshot.net_mg <= config.zero_return_mg {
                self.require_zero_return = false;
                return (AutoPrintPhase::Idle, None, AutoPrintAction::None);
            }
            return (AutoPrintPhase::WaitZeroReturn, None, AutoPrintAction::None);
        }
        if snapshot.net_mg < config.min_weight_mg {
            self.stable_since_ms = None;
            return (AutoPrintPhase::Idle, None, AutoPrintAction::None);
        }
        if !snapshot.stable || snapshot.status == ScaleStatus::Motion {
            self.stable_since_ms = None;
            return (AutoPrintPhase::Weighing, None, AutoPrintAction::None);
        }
        if let Some(min_mg) = bounds.min_target_mg
            && snapshot.net_mg < min_mg
        {
            self.stable_since_ms = None;
            return (
                AutoPrintPhase::OutOfTolerance,
                Some(format!(
                    "Underweight: {} < min {}",
                    format_mg_as_grams(snapshot.net_mg),
                    format_mg_as_grams(min_mg)
                )),
                AutoPrintAction::None,
            );
        }
        if let Some(max_mg) = bounds.max_target_mg
            && snapshot.net_mg > max_mg
        {
            self.stable_since_ms = None;
            return (
                AutoPrintPhase::OutOfTolerance,
                Some(format!(
                    "Overweight: {} > max {}",
                    format_mg_as_grams(snapshot.net_mg),
                    format_mg_as_grams(max_mg)
                )),
                AutoPrintAction::None,
            );
        }
        if !armed_and_ready {
            self.stable_since_ms = None;
            return (AutoPrintPhase::Weighing, None, AutoPrintAction::None);
        }

        let since = *self.stable_since_ms.get_or_insert(now_ms);
        let elapsed_ms = u64::try_from(now_ms.saturating_sub(since)).unwrap_or(0);
        if elapsed_ms < config.debounce_ms {
            return (AutoPrintPhase::StablePending, None, AutoPrintAction::None);
        }

        self.cycle_counter = self.cycle_counter.saturating_add(1);
        let cycle_id = self.cycle_counter;
        self.stable_since_ms = None;
        self.require_zero_return = true;
        let idempotency_key = format!(
            "autoprint:{station_id}:{}:c{cycle_id}:{}",
            snapshot.scale_id, snapshot.net_mg
        );
        (
            AutoPrintPhase::WaitZeroReturn,
            None,
            AutoPrintAction::TriggerPrint {
                cycle_id,
                idempotency_key,
                net_mg: snapshot.net_mg,
                tare_mg: snapshot.tare_mg,
                gross_mg: snapshot.gross_mg,
                scale_id: snapshot.scale_id.clone(),
            },
        )
    }
}

/// Formats integer milligrams into a GS1 AI `310n` kilogram weight element.
///
/// Uses pure integer half-up rounding with zero floating-point arithmetic.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] when `decimals > 6`, `net_mg < 0`, or the
/// scaled weight exceeds the 6-digit GS1 `310n` maximum (`999999`).
pub fn format_gs1_310n(net_mg: i64, decimals: u8) -> Result<Gs1Weight310n, EdgeError> {
    if decimals > MAX_GS1_310N_DECIMALS {
        return Err(EdgeError::BadRequest(format!(
            "GS1 310n decimals `{decimals}` exceeds maximum `{MAX_GS1_310N_DECIMALS}`"
        )));
    }
    if net_mg < 0 {
        return Err(EdgeError::BadRequest(format!(
            "GS1 310n net weight must be non-negative (got {net_mg} mg)"
        )));
    }

    let exponent = u32::from(MAX_GS1_310N_DECIMALS - decimals);
    let divisor = 10_i128.pow(exponent);
    let scaled = (i128::from(net_mg) + (divisor / 2)) / divisor;
    if scaled > MAX_GS1_310N_VALUE {
        return Err(EdgeError::BadRequest(format!(
            "GS1 310{decimals} weight overflow: {net_mg} mg exceeds 6-digit GS1 field"
        )));
    }

    let ai = format!("310{decimals}");
    let value = format!("{scaled:06}");
    let element_string = format!("{ai}{value}");
    let hri = format!("({ai}){value}");

    Ok(Gs1Weight310n {
        ai,
        value,
        element_string,
        hri,
    })
}

/// Formats integer milligrams as an exact gram string without floating-point math.
#[must_use]
pub fn format_mg_as_grams(mg: i64) -> String {
    let sign = if mg < 0 { "-" } else { "" };
    let abs = mg.unsigned_abs();
    let divisor = MG_PER_GRAM.unsigned_abs();
    let whole = abs / divisor;
    let rem = abs % divisor;
    if rem == 0 {
        format!("{sign}{whole} g")
    } else {
        let mut frac = format!("{rem:03}");
        while frac.ends_with('0') {
            frac.pop();
        }
        format!("{sign}{whole}.{frac} g")
    }
}

/// Formats integer milligrams as a 3-decimal kilogram string without floating-point math.
#[must_use]
pub fn format_mg_as_kg(mg: i64) -> String {
    let sign = if mg < 0 { "-" } else { "" };
    let abs = mg.unsigned_abs();
    let kg_divisor = MG_PER_KG.unsigned_abs();
    let g_divisor = MG_PER_GRAM.unsigned_abs();
    // Round half-up to nearest gram for 3-decimal kg display
    let rounded_g = (abs + (g_divisor / 2)) / g_divisor;
    let whole_kg = rounded_g / 1_000;
    let rem_g = rounded_g % 1_000;
    let _ = kg_divisor;
    format!("{sign}{whole_kg}.{rem_g:03}")
}

/// Injects pure-integer scale weight and GS1 AI `310n` variables into a JSON map.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the net weight cannot be formatted as GS1 `310n`.
pub fn inject_scale_weight_variables(
    variables: &mut serde_json::Map<String, serde_json::Value>,
    snapshot: &ScaleWeightSnapshot,
    decimals: u8,
) -> Result<Gs1Weight310n, EdgeError> {
    let gs1 = format_gs1_310n(snapshot.net_mg, decimals)?;
    variables.insert(
        "scale_id".to_owned(),
        serde_json::Value::String(snapshot.scale_id.clone()),
    );
    variables.insert(
        "weight_net_mg".to_owned(),
        serde_json::Value::Number(snapshot.net_mg.into()),
    );
    variables.insert(
        "weight_gross_mg".to_owned(),
        serde_json::Value::Number(snapshot.gross_mg.into()),
    );
    variables.insert(
        "weight_tare_mg".to_owned(),
        serde_json::Value::Number(snapshot.tare_mg.into()),
    );
    variables.insert(
        "weight_net_g".to_owned(),
        serde_json::Value::String(format_mg_as_grams(snapshot.net_mg)),
    );
    variables.insert(
        "weight_net_kg".to_owned(),
        serde_json::Value::String(format_mg_as_kg(snapshot.net_mg)),
    );
    variables.insert(
        "gs1_310n_ai".to_owned(),
        serde_json::Value::String(gs1.ai.clone()),
    );
    variables.insert(
        "gs1_310n_value".to_owned(),
        serde_json::Value::String(gs1.value.clone()),
    );
    variables.insert(
        "gs1_310n".to_owned(),
        serde_json::Value::String(gs1.element_string.clone()),
    );
    variables.insert(
        "gs1_310n_hri".to_owned(),
        serde_json::Value::String(gs1.hri.clone()),
    );
    variables.insert(gs1.ai.clone(), serde_json::Value::String(gs1.value.clone()));
    Ok(gs1)
}

const fn default_debounce_ms() -> u64 {
    DEFAULT_AUTO_PRINT_DEBOUNCE_MS
}

const fn default_min_weight_mg() -> i64 {
    DEFAULT_AUTO_PRINT_MIN_WEIGHT_MG
}

const fn default_zero_return_mg() -> i64 {
    DEFAULT_AUTO_PRINT_ZERO_RETURN_MG
}

const fn default_gs1_310n_decimals() -> u8 {
    DEFAULT_GS1_310N_DECIMALS
}

/// Periodic debounce tick interval in milliseconds for pending stable weights.
///
/// Ensures debounce completes promptly even if a scale stops emitting frames
/// while a load sits motionless on the platter.
const DEBOUNCE_TICK_INTERVAL_MS: u64 = 25;

/// Background coordinator executing server-side Auto-Print state machines.
#[derive(Debug)]
pub(crate) struct AutoPrintCoordinatorHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl AutoPrintCoordinatorHandle {
    /// Spawns the background Auto-Print coordinator bound to `pipeline` and `station_manager`.
    pub(crate) fn spawn(
        pipeline: EdgePrintPipeline,
        station_manager: Arc<StationSessionManager>,
    ) -> Self {
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let join_handle = tokio::spawn(run_auto_print_coordinator(
            pipeline,
            station_manager,
            shutdown_rx,
        ));
        Self {
            shutdown_tx: Some(shutdown_tx),
            join_handle,
        }
    }

    /// Gracefully stops the background Auto-Print coordinator task.
    pub(crate) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

async fn run_auto_print_coordinator(
    pipeline: EdgePrintPipeline,
    station_manager: Arc<StationSessionManager>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut sub = pipeline.subscribe_events();
    let mut machines: BTreeMap<String, AutoPrintStateMachine> = BTreeMap::new();
    let mut tick_interval = tokio::time::interval(Duration::from_millis(DEBOUNCE_TICK_INTERVAL_MS));
    tick_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => break,
            _ = tick_interval.tick() => {
                tick_pending_stations(&pipeline, &station_manager, &mut machines).await;
            }
            evt = sub.recv() => {
                match evt {
                    Ok(EdgeEvent::ScaleWeight(snapshot)) => {
                        handle_scale_weight_event(&pipeline, &station_manager, &mut machines, &snapshot).await;
                    }
                    Ok(_) | Err(EdgeSubscriptionError::Lagged { .. }) => {}
                    Err(EdgeSubscriptionError::Closed) => break,
                }
            }
        }
    }
}

async fn handle_scale_weight_event(
    pipeline: &EdgePrintPipeline,
    station_manager: &StationSessionManager,
    machines: &mut BTreeMap<String, AutoPrintStateMachine>,
    snapshot: &ScaleWeightSnapshot,
) {
    let store = pipeline.store();
    let Ok(profiles) = store.list_station_profiles() else {
        return;
    };
    for profile in profiles {
        if profile.scale_id.as_deref() != Some(snapshot.scale_id.as_str()) {
            continue;
        }
        let config = AutoPrintConfig::from_json_value(&profile.auto_print_config);
        let runtime = station_manager.get_runtime(&profile.id);
        let auto_print_enabled = runtime.auto_print_enabled.unwrap_or(config.enabled);
        let active_wo = runtime
            .active_work_order_id
            .as_deref()
            .and_then(|id| store.get_station_work_order(id).ok().flatten());
        let bounds = active_wo
            .as_ref()
            .map(|wo| WeightToleranceBounds {
                min_target_mg: wo.product.min_target_mg,
                max_target_mg: wo.product.max_target_mg,
            })
            .unwrap_or_default();
        let armed_and_ready = auto_print_enabled
            && runtime.active_operator.is_some()
            && station_manager
                .check_match_verify_print_gate(&store, &profile.id)
                .is_ok();
        let now_ms = pipeline.clock_unix_ms();

        let machine = machines.entry(profile.id.clone()).or_default();
        let step = machine.evaluate(
            &profile.id,
            snapshot,
            &config,
            bounds,
            now_ms,
            armed_and_ready,
        );
        apply_step(
            pipeline,
            station_manager,
            &profile,
            &config,
            Some(snapshot),
            step,
            now_ms,
            active_wo.map(|wo| wo.work_order.id),
        )
        .await;
    }
}

async fn tick_pending_stations(
    pipeline: &EdgePrintPipeline,
    station_manager: &StationSessionManager,
    machines: &mut BTreeMap<String, AutoPrintStateMachine>,
) {
    let pending_ids: Vec<String> = machines
        .iter()
        .filter(|(_, sm)| sm.phase() == AutoPrintPhase::StablePending)
        .map(|(id, _)| id.clone())
        .collect();
    if pending_ids.is_empty() {
        return;
    }

    let store = pipeline.store();
    for station_id in pending_ids {
        let Ok(Some(profile)) = store.get_station_profile(&station_id) else {
            continue;
        };
        let config = AutoPrintConfig::from_json_value(&profile.auto_print_config);
        let runtime = station_manager.get_runtime(&profile.id);
        let auto_print_enabled = runtime.auto_print_enabled.unwrap_or(config.enabled);
        let active_wo = runtime
            .active_work_order_id
            .as_deref()
            .and_then(|id| store.get_station_work_order(id).ok().flatten());
        let bounds = active_wo
            .as_ref()
            .map(|wo| WeightToleranceBounds {
                min_target_mg: wo.product.min_target_mg,
                max_target_mg: wo.product.max_target_mg,
            })
            .unwrap_or_default();
        let armed_and_ready = auto_print_enabled
            && runtime.active_operator.is_some()
            && station_manager
                .check_match_verify_print_gate(&store, &profile.id)
                .is_ok();
        let now_ms = pipeline.clock_unix_ms();

        let step = machines.get_mut(&station_id).and_then(|machine| {
            machine.tick(&profile.id, &config, bounds, now_ms, armed_and_ready)
        });
        if let Some(step) = step {
            let last_weight = runtime.last_weight;
            apply_step(
                pipeline,
                station_manager,
                &profile,
                &config,
                last_weight.as_ref(),
                step,
                now_ms,
                active_wo.map(|wo| wo.work_order.id),
            )
            .await;
        }
    }
}

struct AutoPrintTrigger {
    cycle_id: u64,
    idempotency_key: String,
    net_mg: i64,
    tare_mg: i64,
    gross_mg: i64,
    scale_id: String,
    active_wo_id: Option<String>,
    triggered_at: String,
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal auto-print step executor forwards station state and scale trigger context"
)]
async fn apply_step(
    pipeline: &EdgePrintPipeline,
    station_manager: &StationSessionManager,
    profile: &StationProfileRecord,
    config: &AutoPrintConfig,
    snapshot: Option<&ScaleWeightSnapshot>,
    step: AutoPrintStep,
    now_ms: i64,
    active_wo_id: Option<String>,
) {
    let updated_at = format_unix_ms_rfc3339(now_ms);
    station_manager.set_weighing_state(
        &profile.id,
        step.phase,
        step.alert.clone(),
        snapshot.cloned(),
        updated_at.clone(),
    );

    match step.action {
        AutoPrintAction::None => {
            if step.phase_changed
                && let Ok(state_snap) =
                    station_manager.build_state_snapshot(&pipeline.store(), &profile.id)
            {
                pipeline.publish_event(EdgeEvent::StationState(Box::new(state_snap)));
            }
        }
        AutoPrintAction::TriggerPrint {
            cycle_id,
            idempotency_key,
            net_mg,
            tare_mg,
            gross_mg,
            scale_id,
        } => {
            dispatch_auto_print_job(
                pipeline,
                station_manager,
                profile,
                config,
                snapshot,
                AutoPrintTrigger {
                    cycle_id,
                    idempotency_key,
                    net_mg,
                    tare_mg,
                    gross_mg,
                    scale_id,
                    active_wo_id,
                    triggered_at: updated_at,
                },
            )
            .await;
        }
    }
}

async fn dispatch_auto_print_job(
    pipeline: &EdgePrintPipeline,
    station_manager: &StationSessionManager,
    profile: &StationProfileRecord,
    config: &AutoPrintConfig,
    snapshot: Option<&ScaleWeightSnapshot>,
    trigger: AutoPrintTrigger,
) {
    let store = pipeline.store();
    if let Err(err) = station_manager.check_match_verify_print_gate(&store, &profile.id) {
        event!(
            Level::DEBUG,
            station_id = %profile.id,
            error = %err,
            "auto-print blocked by Match & Verify gate"
        );
        return;
    }
    let Ok(state_snap) = station_manager.build_state_snapshot(&store, &profile.id) else {
        return;
    };
    let actor_id = state_snap.active_operator.as_ref().map_or_else(
        || format!("station_auto:{}", profile.id),
        |op| format!("station_op:{}", op.id),
    );
    let Some(commit_id) = store
        .get_template(&profile.template_id)
        .ok()
        .flatten()
        .and_then(|tpl| tpl.active_commit_id)
    else {
        event!(
            Level::WARN,
            station_id = %profile.id,
            template_id = %profile.template_id,
            "auto-print skipped: bound template missing or has no active commit"
        );
        return;
    };

    let weight_snap = build_auto_print_weight_snapshot(snapshot, &trigger);

    let mut variables = build_station_label_variables(&state_snap, None);
    let Some(map) = variables.as_object_mut() else {
        return;
    };
    let Ok(gs1) = inject_scale_weight_variables(map, &weight_snap, config.gs1_310n_decimals) else {
        event!(
            Level::WARN,
            station_id = %profile.id,
            "auto-print skipped: failed to format GS1 310n"
        );
        return;
    };

    let scale_meta = PrintScaleMetadata {
        scale_id: trigger.scale_id.clone(),
        weight_mg: trigger.net_mg,
        tare_mg: trigger.tare_mg,
    };

    let print_req = build_station_print_request(
        profile.pool_id.clone(),
        trigger.idempotency_key,
        commit_id.clone(),
        variables.clone(),
        1,
        actor_id,
        Some(scale_meta),
    );

    match pipeline.dispatch(print_req).await {
        Ok(job_resp) if !job_resp.deduplicated => {
            publish_auto_print_success(
                pipeline,
                station_manager,
                &state_snap,
                &commit_id,
                &variables,
                trigger.active_wo_id.as_deref(),
                AutoPrintTriggeredEvent {
                    station_id: profile.id.clone(),
                    scale_id: trigger.scale_id,
                    job_id: job_resp.job_id,
                    cycle_id: trigger.cycle_id,
                    weight_net_mg: trigger.net_mg,
                    weight_tare_mg: trigger.tare_mg,
                    weight_gross_mg: trigger.gross_mg,
                    gs1_310n_ai: gs1.ai,
                    gs1_310n_value: gs1.value,
                    ledger_ref: job_resp.ledger_ref,
                    triggered_at: trigger.triggered_at,
                },
            );
        }
        Ok(_) => {}
        Err(err) => {
            event!(
                Level::WARN,
                station_id = %profile.id,
                error = %err,
                "auto-print dispatch failed"
            );
        }
    }
}

fn build_auto_print_weight_snapshot(
    snapshot: Option<&ScaleWeightSnapshot>,
    trigger: &AutoPrintTrigger,
) -> ScaleWeightSnapshot {
    snapshot.cloned().unwrap_or_else(|| ScaleWeightSnapshot {
        scale_id: trigger.scale_id.clone(),
        weight_mg: trigger.net_mg,
        gross_mg: trigger.gross_mg,
        tare_mg: trigger.tare_mg,
        net_mg: trigger.net_mg,
        unit: crate::scale::SCALE_WEIGHT_UNIT.to_owned(),
        unit_raw: crate::scale::SCALE_WEIGHT_UNIT.to_owned(),
        stable: true,
        status: ScaleStatus::Ok,
        timestamp_utc: trigger.triggered_at.clone(),
    })
}

fn publish_auto_print_success(
    pipeline: &EdgePrintPipeline,
    station_manager: &StationSessionManager,
    state_snap: &StationStateSnapshot,
    commit_id: &str,
    variables: &serde_json::Value,
    active_wo_id: Option<&str>,
    event_payload: AutoPrintTriggeredEvent,
) {
    let store = pipeline.store();
    let station_id = &state_snap.station_id;
    if let Err(err) = store.record_station_print_job(RecordStationPrintJobInput {
        job_id: event_payload.job_id.clone(),
        station_id: station_id.clone(),
        pool_id: state_snap.pool_id.clone(),
        template_commit_id: Some(commit_id.to_owned()),
        variables: variables.clone(),
        quantity: 1,
        work_order_id: state_snap
            .active_work_order
            .as_ref()
            .map(|wo| wo.work_order.id.clone()),
        of_number: state_snap
            .active_work_order
            .as_ref()
            .map(|wo| wo.work_order.of_number.clone()),
        sku: state_snap
            .active_work_order
            .as_ref()
            .map(|wo| wo.product.sku.clone()),
        locked_lot: state_snap
            .active_work_order
            .as_ref()
            .map(|wo| wo.work_order.locked_lot.clone()),
        operator_id: state_snap.active_operator.as_ref().map(|op| op.id.clone()),
    }) {
        event!(
            Level::WARN,
            station_id = %station_id,
            job_id = %event_payload.job_id,
            error = %err,
            "failed to record auto-print job in station reprint history"
        );
    }
    if let Some(wo_id) = active_wo_id {
        let _ = store.increment_work_order_printed_quantity(wo_id, 1);
    }
    station_manager.record_last_job(
        station_id,
        event_payload.job_id.clone(),
        event_payload.triggered_at.clone(),
    );
    if let Err(err) = station_manager.arm_post_print_if_enabled(
        &store,
        station_id,
        state_snap,
        variables,
        &event_payload.job_id,
        event_payload.triggered_at.clone(),
    ) {
        event!(
            Level::WARN,
            station_id = %station_id,
            job_id = %event_payload.job_id,
            error = %err,
            "failed to arm post-print Match & Verify after auto-print"
        );
    }
    pipeline.publish_event(EdgeEvent::AutoPrintTriggered(Box::new(event_payload)));
    if let Ok(updated_snapshot) = station_manager.build_state_snapshot(&store, station_id) {
        pipeline.publish_event(EdgeEvent::StationState(Box::new(updated_snapshot)));
    }
}
