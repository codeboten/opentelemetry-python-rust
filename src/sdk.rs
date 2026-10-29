//! `SDK`: configures all three signals from one YAML file in one call,
//! mirroring the C++ wrapper's `SDKWrapper` / `ConfiguredSdk::Create`.
//!
//! opentelemetry-rust has no declarative-config (YAML) loader of its own
//! (unlike opentelemetry-cpp's `WITH_YAML_CONFIGURATION` build), so this
//! module hand-rolls the subset of the spec this project's fixtures use:
//! parse (`yaml_config`), substitute env vars and run resource detectors
//! (`resource_detect`), then build real SDK providers from the result.
//!
//! All exporters/processors are built and run behind one private Tokio
//! runtime owned by the `SDK`, for the same reason `otel_ffi`'s
//! `OtelHandle` owns one: tonic/hyper need a live reactor, and nothing
//! else here provides one.
//!
//! OTLP exporters always batch, regardless of whether the YAML says
//! `batch` or `simple` -- a real `SimpleSpanProcessor` exports inline on
//! the calling thread, which for an async tonic/hyper client would mean
//! blocking on IO driven by a *different* thread's reactor loop, a
//! pattern that's fragile enough to not be worth it when batch is what
//! every production config actually wants. `simple` is only honored for
//! `console`, which is genuinely synchronous and has no such problem --
//! and is the only exporter this project's fixtures ever pair it with.

use std::sync::Arc;

use opentelemetry::propagation::TextMapCompositePropagator;
use opentelemetry::KeyValue;
use opentelemetry_otlp::{LogExporter, MetricExporter, SpanExporter, WithExportConfig, WithHttpConfig, WithTonicConfig};
use opentelemetry_sdk::logs::{SdkLoggerProvider, SimpleLogProcessor};
use opentelemetry_sdk::metrics::periodic_reader_with_async_runtime::PeriodicReader;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::propagation::{BaggagePropagator, TraceContextPropagator};
use opentelemetry_sdk::runtime::Tokio;
use opentelemetry_sdk::trace::span_processor_with_async_runtime::BatchSpanProcessor;
use opentelemetry_sdk::trace::{SdkTracerProvider, Sampler, SimpleSpanProcessor};
use opentelemetry_sdk::Resource;
use pyo3::prelude::*;

use crate::logs::LoggerProvider as PyLoggerProvider;
use crate::metrics::MeterProvider as PyMeterProvider;
use crate::resource_detect::{
    detect_container, detect_host, detect_process, detect_service, parse_key_value_list,
    substitute_env_vars,
};
use crate::tracer::PyTracerProvider;
use crate::yaml_config::{self, Config, ExporterConfig, ProcessorConfig};

fn build_resource(cfg: &Config) -> Resource {
    let mut attrs: Vec<KeyValue> = Vec::new();

    if let Some(detection) = &cfg.resource.detection {
        if let Some(detectors) = &detection.detectors {
            for d in detectors {
                for key in d.keys() {
                    match key.as_str() {
                        "service" => detect_service(&mut attrs),
                        "host" => detect_host(&mut attrs),
                        "process" => detect_process(&mut attrs),
                        "container" => detect_container(&mut attrs),
                        _ => {}
                    }
                }
            }
        }
    }

    if let Some(list) = &cfg.resource.attributes_list {
        for (k, v) in parse_key_value_list(list) {
            attrs.push(KeyValue::new(k, v));
        }
    }

    Resource::builder_empty().with_attributes(attrs).build()
}

fn setup_propagator(cfg: &Config) {
    let Some(propagator) = &cfg.propagator else {
        return;
    };
    let Some(composite) = &propagator.composite else {
        return;
    };
    let mut propagators: Vec<Box<dyn opentelemetry::propagation::TextMapPropagator + Send + Sync>> =
        Vec::new();
    for entry in composite {
        for key in entry.keys() {
            match key.as_str() {
                "tracecontext" => propagators.push(Box::new(TraceContextPropagator::new())),
                "baggage" => propagators.push(Box::new(BaggagePropagator::new())),
                _ => {}
            }
        }
    }
    if !propagators.is_empty() {
        opentelemetry::global::set_text_map_propagator(TextMapCompositePropagator::new(propagators));
    }
}

fn parse_sampler(v: &serde_yaml::Value) -> Sampler {
    let Some(map) = v.as_mapping() else {
        return Sampler::ParentBased(Box::new(Sampler::AlwaysOn));
    };
    for (k, val) in map {
        let Some(key) = k.as_str() else { continue };
        match key {
            "always_on" => return Sampler::AlwaysOn,
            "always_off" => return Sampler::AlwaysOff,
            "trace_id_ratio_based" => {
                let ratio = val.get("ratio").and_then(|r| r.as_f64()).unwrap_or(1.0);
                return Sampler::TraceIdRatioBased(ratio);
            }
            "parent_based" => {
                let root = val
                    .get("root")
                    .map(parse_sampler)
                    .unwrap_or(Sampler::AlwaysOn);
                return Sampler::ParentBased(Box::new(root));
            }
            _ => continue,
        }
    }
    Sampler::ParentBased(Box::new(Sampler::AlwaysOn))
}

fn headers_map(headers_list: &Option<String>) -> std::collections::HashMap<String, String> {
    headers_list
        .as_ref()
        .map(|s| parse_key_value_list(s).into_iter().collect())
        .unwrap_or_default()
}

fn headers_to_metadata(headers: &std::collections::HashMap<String, String>) -> tonic::metadata::MetadataMap {
    let mut map = tonic::metadata::MetadataMap::new();
    for (k, v) in headers {
        if let (Ok(key), Ok(val)) = (
            tonic::metadata::MetadataKey::from_bytes(k.as_bytes()),
            tonic::metadata::MetadataValue::try_from(v.as_str()),
        ) {
            map.insert(key, val);
        }
    }
    map
}

fn build_tracer_provider(resource: Resource, cfg: Option<&yaml_config::TracerProviderConfig>) -> Result<SdkTracerProvider, String> {
    let Some(cfg) = cfg else {
        return Ok(SdkTracerProvider::builder().with_resource(resource).build());
    };
    let mut builder = SdkTracerProvider::builder().with_resource(resource);
    if let Some(sampler_cfg) = &cfg.sampler {
        builder = builder.with_sampler(parse_sampler(sampler_cfg));
    }
    for proc in cfg.processors.as_deref().unwrap_or(&[]) {
        builder = add_span_processor(builder, proc)?;
    }
    Ok(builder.build())
}

fn add_span_processor(
    builder: opentelemetry_sdk::trace::TracerProviderBuilder,
    proc: &ProcessorConfig,
) -> Result<opentelemetry_sdk::trace::TracerProviderBuilder, String> {
    if let Some(holder) = &proc.batch {
        return add_span_processor_for(builder, &holder.exporter, true);
    }
    if let Some(holder) = &proc.simple {
        return add_span_processor_for(builder, &holder.exporter, false);
    }
    Ok(builder)
}

fn add_span_processor_for(
    builder: opentelemetry_sdk::trace::TracerProviderBuilder,
    exporter_cfg: &ExporterConfig,
    batch: bool,
) -> Result<opentelemetry_sdk::trace::TracerProviderBuilder, String> {
    if exporter_cfg.console.is_some() {
        let exporter = opentelemetry_stdout::SpanExporter::default();
        return Ok(builder.with_span_processor(SimpleSpanProcessor::new(exporter)));
    }
    if let Some(otlp) = &exporter_cfg.otlp_http {
        let exporter = build_span_exporter_http(otlp)?;
        return Ok(builder.with_span_processor(BatchSpanProcessor::builder(exporter, Tokio).build()));
    }
    if let Some(otlp) = &exporter_cfg.otlp_grpc {
        let exporter = build_span_exporter_grpc(otlp)?;
        return Ok(builder.with_span_processor(BatchSpanProcessor::builder(exporter, Tokio).build()));
    }
    let _ = batch;
    Ok(builder)
}

fn build_span_exporter_http(cfg: &yaml_config::OtlpExporterConfig) -> Result<SpanExporter, String> {
    let mut b = SpanExporter::builder().with_http();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_headers(headers_map(&cfg.headers_list));
    b.build().map_err(|e| format!("span exporter (http): {e}"))
}

fn build_span_exporter_grpc(cfg: &yaml_config::OtlpExporterConfig) -> Result<SpanExporter, String> {
    let mut b = SpanExporter::builder().with_tonic();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_metadata(headers_to_metadata(&headers_map(&cfg.headers_list)));
    b.build().map_err(|e| format!("span exporter (grpc): {e}"))
}

fn build_meter_provider(resource: Resource, cfg: Option<&yaml_config::MeterProviderConfig>) -> Result<SdkMeterProvider, String> {
    let mut builder = SdkMeterProvider::builder().with_resource(resource);
    for reader in cfg.and_then(|c| c.readers.as_deref()).unwrap_or(&[]) {
        let Some(periodic) = &reader.periodic else {
            continue;
        };
        let Some(exporter_cfg) = &periodic.exporter else {
            continue;
        };
        if exporter_cfg.console.is_some() {
            let exporter = opentelemetry_stdout::MetricExporter::default();
            let mut r = opentelemetry_sdk::metrics::PeriodicReader::builder(exporter);
            if let Some(i) = periodic.interval {
                r = r.with_interval(std::time::Duration::from_millis(i));
            }
            builder = builder.with_reader(r.build());
            continue;
        }
        let exporter = if let Some(otlp) = &exporter_cfg.otlp_http {
            build_metric_exporter_http(otlp)?
        } else if let Some(otlp) = &exporter_cfg.otlp_grpc {
            build_metric_exporter_grpc(otlp)?
        } else {
            continue;
        };
        let mut r = PeriodicReader::builder(exporter, Tokio);
        if let Some(i) = periodic.interval {
            r = r.with_interval(std::time::Duration::from_millis(i));
        }
        if let Some(t) = periodic.timeout {
            r = r.with_timeout(std::time::Duration::from_millis(t));
        }
        builder = builder.with_reader(r.build());
    }
    Ok(builder.build())
}

fn build_metric_exporter_http(cfg: &yaml_config::OtlpExporterConfig) -> Result<MetricExporter, String> {
    let mut b = MetricExporter::builder().with_http();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_headers(headers_map(&cfg.headers_list));
    b.build().map_err(|e| format!("metric exporter (http): {e}"))
}

fn build_metric_exporter_grpc(cfg: &yaml_config::OtlpExporterConfig) -> Result<MetricExporter, String> {
    let mut b = MetricExporter::builder().with_tonic();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_metadata(headers_to_metadata(&headers_map(&cfg.headers_list)));
    b.build().map_err(|e| format!("metric exporter (grpc): {e}"))
}

fn build_logger_provider(resource: Resource, cfg: Option<&yaml_config::LoggerProviderConfig>) -> Result<SdkLoggerProvider, String> {
    let mut builder = SdkLoggerProvider::builder().with_resource(resource);
    for proc in cfg.and_then(|c| c.processors.as_deref()).unwrap_or(&[]) {
        if let Some(holder) = &proc.batch {
            builder = add_log_processor(builder, &holder.exporter, true)?;
        } else if let Some(holder) = &proc.simple {
            builder = add_log_processor(builder, &holder.exporter, false)?;
        }
    }
    Ok(builder.build())
}

fn add_log_processor(
    builder: opentelemetry_sdk::logs::LoggerProviderBuilder,
    exporter_cfg: &ExporterConfig,
    _batch: bool,
) -> Result<opentelemetry_sdk::logs::LoggerProviderBuilder, String> {
    if exporter_cfg.console.is_some() {
        let exporter = opentelemetry_stdout::LogExporter::default();
        return Ok(builder.with_log_processor(SimpleLogProcessor::new(exporter)));
    }
    if let Some(otlp) = &exporter_cfg.otlp_http {
        let exporter = build_log_exporter_http(otlp)?;
        return Ok(builder.with_log_processor(
            opentelemetry_sdk::logs::log_processor_with_async_runtime::BatchLogProcessor::builder(exporter, Tokio).build(),
        ));
    }
    if let Some(otlp) = &exporter_cfg.otlp_grpc {
        let exporter = build_log_exporter_grpc(otlp)?;
        return Ok(builder.with_log_processor(
            opentelemetry_sdk::logs::log_processor_with_async_runtime::BatchLogProcessor::builder(exporter, Tokio).build(),
        ));
    }
    Ok(builder)
}

fn build_log_exporter_http(cfg: &yaml_config::OtlpExporterConfig) -> Result<LogExporter, String> {
    let mut b = LogExporter::builder().with_http();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_headers(headers_map(&cfg.headers_list));
    b.build().map_err(|e| format!("log exporter (http): {e}"))
}

fn build_log_exporter_grpc(cfg: &yaml_config::OtlpExporterConfig) -> Result<LogExporter, String> {
    let mut b = LogExporter::builder().with_tonic();
    if let Some(ep) = &cfg.endpoint {
        b = b.with_endpoint(ep.clone());
    }
    if let Some(t) = cfg.timeout {
        b = b.with_timeout(std::time::Duration::from_millis(t));
    }
    b = b.with_metadata(headers_to_metadata(&headers_map(&cfg.headers_list)));
    b.build().map_err(|e| format!("log exporter (grpc): {e}"))
}

#[pyclass(module = "otel_python_rust", name = "SDK")]
pub struct Sdk {
    // Kept alive for the lifetime of the SDK: dropping it would tear down
    // the reactor every batch/periodic background task depends on. `Arc`
    // so `shutdown()` can consume the providers while this stays put.
    _runtime: Arc<tokio::runtime::Runtime>,
    tracer_provider_obj: Py<PyTracerProvider>,
    meter_provider_obj: Py<PyMeterProvider>,
    logger_provider_obj: Py<PyLoggerProvider>,
}

#[pymethods]
impl Sdk {
    #[new]
    fn new(py: Python<'_>, path: String) -> PyResult<Self> {
        // Raised as RuntimeError, not OSError/ValueError: matches honeycomb-pycpp's
        // SDK constructor, where pybind11's default translator turns any C++
        // exception (both "can't open the file" and "can't parse it") into a
        // plain Python RuntimeError.
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(format!("{path}: {e}")))?;
        let substituted = substitute_env_vars(&raw);
        let cfg: Config = yaml_config::parse(&substituted)
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(format!("{path}: {e}")))?;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(format!("failed to start Tokio runtime: {e}")))?;
        let _guard = runtime.enter();

        let resource = build_resource(&cfg);
        setup_propagator(&cfg);

        let to_err = |e: String| pyo3::exceptions::PyRuntimeError::new_err(e);
        let tracer_provider = build_tracer_provider(resource.clone(), cfg.tracer_provider.as_ref()).map_err(to_err)?;
        let meter_provider = build_meter_provider(resource.clone(), cfg.meter_provider.as_ref()).map_err(to_err)?;
        let logger_provider = build_logger_provider(resource, cfg.logger_provider.as_ref()).map_err(to_err)?;

        drop(_guard);

        Ok(Sdk {
            _runtime: Arc::new(runtime),
            tracer_provider_obj: Py::new(py, PyTracerProvider { inner: Some(tracer_provider) })?,
            meter_provider_obj: Py::new(py, PyMeterProvider { inner: Some(meter_provider) })?,
            logger_provider_obj: Py::new(py, PyLoggerProvider { inner: Some(logger_provider) })?,
        })
    }

    fn shutdown(&self, py: Python<'_>) -> PyResult<()> {
        self.tracer_provider_obj.bind(py).call_method0("shutdown")?;
        self.meter_provider_obj.bind(py).call_method0("shutdown")?;
        self.logger_provider_obj.bind(py).call_method0("shutdown")?;
        Ok(())
    }

    /// No-op here: there's no separate config-model/registry object to
    /// free the way the C++ wrapper's `ConfiguredSdk` has one. Kept for
    /// API parity so callers that call it unconditionally don't need an
    /// `if hasattr` guard.
    fn release_config(&self) {}

    #[getter]
    fn tracer_provider(&self, py: Python<'_>) -> Py<PyTracerProvider> {
        self.tracer_provider_obj.clone_ref(py)
    }

    #[getter]
    fn meter_provider(&self, py: Python<'_>) -> Py<PyMeterProvider> {
        self.meter_provider_obj.clone_ref(py)
    }

    #[getter]
    fn logger_provider(&self, py: Python<'_>) -> Py<PyLoggerProvider> {
        self.logger_provider_obj.clone_ref(py)
    }
}
