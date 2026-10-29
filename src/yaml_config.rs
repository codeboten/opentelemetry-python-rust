//! Serde shape for the subset of the OTel declarative-configuration
//! schema (https://github.com/open-telemetry/opentelemetry-configuration)
//! this SDK understands -- the same subset the embedded default config
//! and the test fixtures under `tests/testdata/` use. Anything outside
//! this subset is ignored rather than rejected, same as the "best effort,
//! unknown keys ignored" posture most OTel declarative-config
//! implementations take.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Default)]
pub struct Config {
    #[allow(dead_code)]
    pub file_format: Option<String>,
    #[serde(default)]
    pub resource: ResourceConfig,
    pub propagator: Option<PropagatorConfig>,
    pub tracer_provider: Option<TracerProviderConfig>,
    pub meter_provider: Option<MeterProviderConfig>,
    pub logger_provider: Option<LoggerProviderConfig>,
}

#[derive(Deserialize, Default)]
pub struct ResourceConfig {
    pub attributes_list: Option<String>,
    #[serde(rename = "detection/development")]
    pub detection: Option<DetectionConfig>,
}

#[derive(Deserialize, Default)]
pub struct DetectionConfig {
    pub detectors: Option<Vec<HashMap<String, serde_yaml::Value>>>,
}

#[derive(Deserialize, Default)]
pub struct PropagatorConfig {
    pub composite: Option<Vec<HashMap<String, serde_yaml::Value>>>,
}

#[derive(Deserialize, Default)]
pub struct TracerProviderConfig {
    pub sampler: Option<serde_yaml::Value>,
    pub processors: Option<Vec<ProcessorConfig>>,
}

#[derive(Deserialize, Default)]
pub struct MeterProviderConfig {
    pub readers: Option<Vec<ReaderConfig>>,
}

#[derive(Deserialize, Default)]
pub struct LoggerProviderConfig {
    pub processors: Option<Vec<ProcessorConfig>>,
}

#[derive(Deserialize)]
pub struct ProcessorConfig {
    pub batch: Option<ExporterHolder>,
    pub simple: Option<ExporterHolder>,
}

#[derive(Deserialize)]
pub struct ExporterHolder {
    pub exporter: ExporterConfig,
}

#[derive(Deserialize)]
pub struct ReaderConfig {
    pub periodic: Option<PeriodicReaderConfig>,
}

#[derive(Deserialize, Default)]
pub struct PeriodicReaderConfig {
    pub interval: Option<u64>,
    pub timeout: Option<u64>,
    pub exporter: Option<ExporterConfig>,
}

#[derive(Deserialize, Default)]
pub struct ExporterConfig {
    pub otlp_http: Option<OtlpExporterConfig>,
    pub otlp_grpc: Option<OtlpExporterConfig>,
    pub console: Option<serde_yaml::Value>,
}

#[derive(Deserialize, Default)]
pub struct OtlpExporterConfig {
    pub endpoint: Option<String>,
    pub headers_list: Option<String>,
    pub timeout: Option<u64>,
    /// Accepted for schema compatibility; not wired to an actual TLS
    /// client config (every exporter this SDK has been pointed at so far
    /// is plain HTTP/gRPC to a local collector).
    #[allow(dead_code)]
    pub tls: Option<serde_yaml::Value>,
}

pub fn parse(raw: &str) -> Result<Config, serde_yaml::Error> {
    serde_yaml::from_str(raw)
}
