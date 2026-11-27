// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Collector-optional OpenTelemetry OTLP metrics bootstrap shared by `org lsp` and
//! `org update dep batch`.
//!
//! Metrics are pushed over OTLP/HTTP (`/v1/metrics`) using the official Rust
//! OpenTelemetry crates. When `OTEL_EXPORTER_OTLP_ENDPOINT` (or the metrics-specific
//! variant) is unset or empty, or `OTEL_SDK_DISABLED=true`, no exporter is built, no
//! files are written, and no network connection is attempted: instruments become no-ops.

use opentelemetry::metrics::Meter;
use opentelemetry::{global, KeyValue};
use opentelemetry_otlp::MetricExporter;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::Resource;

/// Environment variable holding the base OTLP collector endpoint.
pub(crate) const ENV_OTLP_ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";

/// Environment variable holding the signal-specific OTLP metrics endpoint.
pub(crate) const ENV_OTLP_METRICS_ENDPOINT: &str = "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT";

/// Environment variable that disables the OpenTelemetry SDK when set to `true`.
pub(crate) const ENV_SDK_DISABLED: &str = "OTEL_SDK_DISABLED";

/// Environment variable overriding the `service.name` resource attribute.
pub(crate) const ENV_SERVICE_NAME: &str = "OTEL_SERVICE_NAME";

/// Default `service.name` resource attribute attached to every exported metric.
pub(crate) const DEFAULT_SERVICE_NAME: &str = "org";

/// Instrumentation scope name used to obtain meters.
pub(crate) const METER_SCOPE_NAME: &str = "org-tools";

/// Value of [`ENV_SDK_DISABLED`] (case-insensitive) that disables telemetry.
const SDK_DISABLED_TRUE: &str = "true";

/// Returns whether OTLP metrics export is enabled according to `lookup`.
///
/// Export is enabled only when `OTEL_SDK_DISABLED` is not `true` and either
/// `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` or `OTEL_EXPORTER_OTLP_ENDPOINT` is non-empty.
pub(crate) fn metrics_enabled_with<F>(lookup: F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    let disabled =
        lookup(ENV_SDK_DISABLED).is_some_and(|v| v.trim().eq_ignore_ascii_case(SDK_DISABLED_TRUE));
    if disabled {
        return false;
    }
    [ENV_OTLP_METRICS_ENDPOINT, ENV_OTLP_ENDPOINT]
        .iter()
        .any(|key| lookup(key).is_some_and(|v| !v.trim().is_empty()))
}

/// Returns whether OTLP metrics export is enabled in the process environment.
pub(crate) fn metrics_enabled() -> bool {
    metrics_enabled_with(|key| std::env::var(key).ok())
}

/// Owns the optional OTLP meter provider and hands out meters for instrumentation.
pub(crate) struct MetricsHandle {
    /// Active SDK provider, or `None` when export is disabled.
    provider: Option<SdkMeterProvider>,
}

impl MetricsHandle {
    /// Builds a handle that exports over OTLP/HTTP when enabled and is inert otherwise.
    ///
    /// Exporter construction failures degrade silently to the disabled mode so the
    /// command's primary behavior is never affected by telemetry.
    pub(crate) fn init() -> Self {
        if !metrics_enabled() {
            return Self { provider: None };
        }
        Self {
            provider: build_provider(),
        }
    }

    /// Returns whether an exporting provider is active.
    #[allow(dead_code)]
    pub(crate) fn is_active(&self) -> bool {
        self.provider.is_some()
    }

    /// Returns a meter bound to the active provider, or a no-op meter when disabled.
    pub(crate) fn meter(&self) -> Meter {
        match &self.provider {
            Some(provider) => {
                opentelemetry::metrics::MeterProvider::meter(provider, METER_SCOPE_NAME)
            }
            None => global::meter(METER_SCOPE_NAME),
        }
    }

    /// Shuts the provider down, performing a final export and ignoring export errors.
    pub(crate) fn shutdown(&mut self) {
        if let Some(provider) = self.provider.take() {
            let _ = provider.shutdown();
        }
    }
}

/// Builds the OTLP/HTTP blocking exporter and meter provider, or `None` on failure.
fn build_provider() -> Option<SdkMeterProvider> {
    let exporter = MetricExporter::builder().with_http().build().ok()?;
    let service_name =
        std::env::var(ENV_SERVICE_NAME).unwrap_or_else(|_| DEFAULT_SERVICE_NAME.to_string());
    let resource = Resource::builder()
        .with_attribute(KeyValue::new("service.name", service_name))
        .build();
    Some(
        SdkMeterProvider::builder()
            .with_periodic_exporter(exporter)
            .with_resource(resource)
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a lookup closure over a fixed list of `(key, value)` pairs.
    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    /// Verifies export stays disabled when no endpoint variable is set.
    #[test]
    fn disabled_when_endpoint_unset() {
        assert!(!metrics_enabled_with(env_of(&[])));
    }

    /// Verifies export stays disabled when the endpoint is empty or whitespace.
    #[test]
    fn disabled_when_endpoint_empty() {
        assert!(!metrics_enabled_with(env_of(&[(ENV_OTLP_ENDPOINT, "  ")])));
    }

    /// Verifies `OTEL_SDK_DISABLED=true` wins over a configured endpoint.
    #[test]
    fn disabled_when_sdk_disabled_flag_true() {
        let env = env_of(&[
            (ENV_OTLP_ENDPOINT, "http://127.0.0.1:4318"),
            (ENV_SDK_DISABLED, "TRUE"),
        ]);
        assert!(!metrics_enabled_with(env));
    }

    /// Verifies either the base or the metrics-specific endpoint enables export.
    #[test]
    fn enabled_with_base_or_metrics_endpoint() {
        let base = env_of(&[(ENV_OTLP_ENDPOINT, "http://127.0.0.1:4318")]);
        assert!(metrics_enabled_with(base));
        let specific = env_of(&[
            (
                ENV_OTLP_METRICS_ENDPOINT,
                "http://127.0.0.1:4318/v1/metrics",
            ),
            (ENV_SDK_DISABLED, "false"),
        ]);
        assert!(metrics_enabled_with(specific));
    }
}
