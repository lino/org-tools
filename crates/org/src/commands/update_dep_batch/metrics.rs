// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! OTLP metric instruments for `org update dep batch` with bounded attribute values.

use opentelemetry::metrics::Meter;
use opentelemetry::KeyValue;

use crate::telemetry::MetricsHandle;

/// Instrument name counting batch dependency runs.
const METRIC_RUNS: &str = "orgfmt.dep_batch.runs";
/// Instrument name recording batch execution duration.
const METRIC_DURATION: &str = "orgfmt.dep_batch.duration";
/// Instrument name counting edges processed.
const METRIC_EDGES: &str = "orgfmt.dep_batch.edges";
/// Instrument name counting minted heading IDs.
const METRIC_IDS_MINTED: &str = "orgfmt.dep_batch.ids_minted";
/// Instrument name counting Org files changed or planned.
const METRIC_FILES_CHANGED: &str = "orgfmt.dep_batch.files_changed";

/// UCUM unit for discrete runs.
const UNIT_RUN: &str = "{run}";
/// UCUM unit for seconds.
const UNIT_SECONDS: &str = "s";
/// UCUM unit for discrete edges.
const UNIT_EDGE: &str = "{edge}";
/// UCUM unit for discrete identifiers.
const UNIT_ID: &str = "{id}";
/// UCUM unit for discrete files.
const UNIT_FILE: &str = "{file}";

/// Attribute key carrying the bounded batch outcome label.
const ATTR_OUTCOME: &str = "orgfmt.dep_batch.outcome";

/// Bounded numeric summary of one batch run (no heading text, paths, or UUIDs).
pub(super) struct BatchMetrics {
    /// Bounded outcome label (`applied`, `noop`, `planned`, `rejected`, `partial`).
    pub(super) outcome: &'static str,
    /// Wall-clock duration in seconds.
    pub(super) duration_secs: f64,
    /// Number of edges in the request.
    pub(super) edges: u64,
    /// Number of heading IDs minted.
    pub(super) ids_minted: u64,
    /// Number of files changed or planned.
    pub(super) files_changed: u64,
}

/// Builds a monotonic `u64` counter with `unit` and `description`.
fn counter(
    meter: &Meter,
    name: &'static str,
    unit: &'static str,
    description: &'static str,
) -> opentelemetry::metrics::Counter<u64> {
    meter
        .u64_counter(name)
        .with_unit(unit)
        .with_description(description)
        .build()
}

/// Exports `metrics` over OTLP when a collector endpoint is configured; otherwise does nothing.
pub(super) fn export_batch_metrics(metrics: &BatchMetrics) {
    let mut handle = MetricsHandle::init();
    let meter = handle.meter();
    let attrs = [KeyValue::new(ATTR_OUTCOME, metrics.outcome)];
    counter(
        &meter,
        METRIC_RUNS,
        UNIT_RUN,
        "Total batch dependency runs by bounded outcome.",
    )
    .add(1, &attrs);
    meter
        .f64_histogram(METRIC_DURATION)
        .with_unit(UNIT_SECONDS)
        .with_description("Batch dependency execution duration in seconds.")
        .build()
        .record(metrics.duration_secs, &attrs);
    counter(
        &meter,
        METRIC_EDGES,
        UNIT_EDGE,
        "Edges processed in the batch dependency run.",
    )
    .add(metrics.edges, &attrs);
    counter(
        &meter,
        METRIC_IDS_MINTED,
        UNIT_ID,
        "Heading IDs minted in the batch dependency run.",
    )
    .add(metrics.ids_minted, &attrs);
    counter(
        &meter,
        METRIC_FILES_CHANGED,
        UNIT_FILE,
        "Org files changed in the batch dependency run.",
    )
    .add(metrics.files_changed, &attrs);
    handle.shutdown();
}
