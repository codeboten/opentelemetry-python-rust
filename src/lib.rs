//! otel_python_rust: a PyO3 extension wrapping opentelemetry-rust directly
//! (no C ABI, no libffi) -- the Rust-SDK counterpart to honeycomb-pycpp's
//! pybind11 wrapper over opentelemetry-cpp. See each submodule for the
//! piece of the Python-facing API it implements; `sdk.rs` is the one spot
//! that ties them together into a working provider set, and has the
//! fullest account of the design trade-offs (no YAML declarative-config
//! loader upstream, OTLP-always-batches, etc).

mod attrs;
mod context;
mod logs;
mod metrics;
mod resource_detect;
mod sdk;
mod span;
mod span_context;
mod status;
mod tracer;
mod yaml_config;

use pyo3::prelude::*;

#[pymodule]
fn _native(_py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<status::StatusCode>()?;
    m.add_class::<status::Status>()?;
    m.add_class::<span_context::PySpanContext>()?;
    m.add_class::<context::PyContext>()?;
    m.add_class::<span::SpanKind>()?;
    m.add_class::<span::PySpan>()?;
    m.add_class::<tracer::PyTracer>()?;
    m.add_class::<tracer::PyTracerProvider>()?;
    m.add_class::<metrics::Observation>()?;
    m.add_class::<metrics::Counter>()?;
    m.add_class::<metrics::UpDownCounter>()?;
    m.add_class::<metrics::Histogram>()?;
    m.add_class::<metrics::Gauge>()?;
    m.add_class::<metrics::ObservableInstrument>()?;
    m.add_class::<metrics::Meter>()?;
    m.add_class::<metrics::MeterProvider>()?;
    m.add_class::<logs::PyLogRecord>()?;
    m.add_class::<logs::Logger>()?;
    m.add_class::<logs::LoggerProvider>()?;
    m.add_class::<sdk::Sdk>()?;
    Ok(())
}
