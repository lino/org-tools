// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! OTLP metric instruments for `org lsp` with bounded attribute values.

use opentelemetry::metrics::{Counter, Histogram};
use opentelemetry::KeyValue;

use crate::telemetry::MetricsHandle;

/// Instrument name counting processed JSON-RPC requests.
const METRIC_REQUESTS: &str = "orgfmt.lsp.requests";
/// Instrument name recording JSON-RPC request duration.
const METRIC_REQUEST_DURATION: &str = "orgfmt.lsp.request.duration";
/// Instrument name counting published diagnostics.
const METRIC_DIAGNOSTICS: &str = "orgfmt.lsp.diagnostics.published";

/// UCUM unit for discrete requests.
const UNIT_REQUEST: &str = "{request}";
/// UCUM unit for seconds.
const UNIT_SECONDS: &str = "s";
/// UCUM unit for discrete diagnostics.
const UNIT_DIAGNOSTIC: &str = "{diagnostic}";

/// Attribute key carrying the bounded JSON-RPC method name.
const ATTR_METHOD: &str = "rpc.method";
/// Attribute key carrying the bounded request outcome (`ok` or `error`).
const ATTR_STATUS: &str = "orgfmt.lsp.request.status";
/// Attribute key carrying the diagnostic severity label.
const ATTR_SEVERITY: &str = "orgfmt.diagnostic.severity";

/// Method label substituted for any method outside [`KNOWN_METHODS`].
const METHOD_OTHER: &str = "other";

/// JSON-RPC methods served by `org lsp`; anything else is reported as `other`.
const KNOWN_METHODS: &[&str] = &[
    "initialize",
    "shutdown",
    "textDocument/formatting",
    "textDocument/rangeFormatting",
    "textDocument/codeAction",
    "textDocument/documentSymbol",
    "workspace/symbol",
    "textDocument/documentLink",
    "textDocument/definition",
    "textDocument/references",
    "textDocument/foldingRange",
    "textDocument/completion",
    "textDocument/hover",
    "textDocument/prepareRename",
    "textDocument/rename",
    "textDocument/semanticTokens/full",
];

/// Returns `method` when it is a served LSP method, otherwise the bounded `other` label.
pub(crate) fn bounded_method(method: &str) -> &'static str {
    KNOWN_METHODS
        .iter()
        .find(|known| **known == method)
        .copied()
        .unwrap_or(METHOD_OTHER)
}

/// OTLP instruments recording LSP request and diagnostics metrics.
pub(crate) struct LspTelemetry {
    /// Provider owner flushed on shutdown.
    handle: MetricsHandle,
    /// Counter of processed requests by method and status.
    requests: Counter<u64>,
    /// Histogram of request durations in seconds by method.
    duration: Histogram<f64>,
    /// Counter of published diagnostics by severity.
    diagnostics: Counter<u64>,
}

impl LspTelemetry {
    /// Creates instruments from the environment-configured OTLP provider (no-op when disabled).
    pub(crate) fn new() -> Self {
        let handle = MetricsHandle::init();
        let meter = handle.meter();
        Self {
            requests: meter
                .u64_counter(METRIC_REQUESTS)
                .with_unit(UNIT_REQUEST)
                .with_description("Total JSON-RPC LSP requests processed.")
                .build(),
            duration: meter
                .f64_histogram(METRIC_REQUEST_DURATION)
                .with_unit(UNIT_SECONDS)
                .with_description("LSP request duration in seconds.")
                .build(),
            diagnostics: meter
                .u64_counter(METRIC_DIAGNOSTICS)
                .with_unit(UNIT_DIAGNOSTIC)
                .with_description("Total diagnostics published by severity.")
                .build(),
            handle,
        }
    }

    /// Records one processed request with its bounded method label, status, and duration.
    pub(crate) fn record_request(&self, method: &str, status: &str, seconds: f64) {
        let method = bounded_method(method);
        self.requests.add(
            1,
            &[
                KeyValue::new(ATTR_METHOD, method),
                KeyValue::new(ATTR_STATUS, status.to_string()),
            ],
        );
        self.duration
            .record(seconds, &[KeyValue::new(ATTR_METHOD, method)]);
    }

    /// Records `count` published diagnostics for the given severity label.
    pub(crate) fn record_diagnostics(&self, severity: &str, count: u64) {
        self.diagnostics
            .add(count, &[KeyValue::new(ATTR_SEVERITY, severity.to_string())]);
    }

    /// Flushes and shuts down the exporter at session end.
    pub(crate) fn shutdown(&mut self) {
        self.handle.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::bounded_method;

    /// Verifies served methods pass through and unknown methods collapse to `other`.
    #[test]
    fn bounds_unknown_methods() {
        assert_eq!(bounded_method("textDocument/hover"), "textDocument/hover");
        assert_eq!(bounded_method("custom/\u{1F4A5}-unbounded"), "other");
    }
}
