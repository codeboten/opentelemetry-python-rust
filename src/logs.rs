use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opentelemetry::logs::{LogRecord as _, Logger as _, LoggerProvider as _, Severity};
use opentelemetry::InstrumentationScope;
use opentelemetry_proto::tonic::logs::v1::SeverityNumber as ProtoSeverity;
use opentelemetry_sdk::logs::{SdkLogger, SdkLoggerProvider};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

use crate::attrs::{dict_to_any_attrs, py_to_any_value};

/// No Python-facing severity enum lives here: callers already have one in
/// `opentelemetry._logs.SeverityNumber` (or can pass a bare int), and the
/// int<->name table itself already exists as `opentelemetry_proto::tonic::
/// logs::v1::SeverityNumber` (generated from the OTLP proto) -- redefining
/// it a third time here would just be another copy to keep in sync. The
/// only thing we own is the one-line bridge from that wire enum to the
/// API crate's `Severity`, since the two are different types in different
/// crates and nothing upstream converts between them.
fn severity_from_i32(v: i32) -> Option<Severity> {
    match ProtoSeverity::try_from(v).ok()? {
        ProtoSeverity::Unspecified => None,
        ProtoSeverity::Trace => Some(Severity::Trace),
        ProtoSeverity::Trace2 => Some(Severity::Trace2),
        ProtoSeverity::Trace3 => Some(Severity::Trace3),
        ProtoSeverity::Trace4 => Some(Severity::Trace4),
        ProtoSeverity::Debug => Some(Severity::Debug),
        ProtoSeverity::Debug2 => Some(Severity::Debug2),
        ProtoSeverity::Debug3 => Some(Severity::Debug3),
        ProtoSeverity::Debug4 => Some(Severity::Debug4),
        ProtoSeverity::Info => Some(Severity::Info),
        ProtoSeverity::Info2 => Some(Severity::Info2),
        ProtoSeverity::Info3 => Some(Severity::Info3),
        ProtoSeverity::Info4 => Some(Severity::Info4),
        ProtoSeverity::Warn => Some(Severity::Warn),
        ProtoSeverity::Warn2 => Some(Severity::Warn2),
        ProtoSeverity::Warn3 => Some(Severity::Warn3),
        ProtoSeverity::Warn4 => Some(Severity::Warn4),
        ProtoSeverity::Error => Some(Severity::Error),
        ProtoSeverity::Error2 => Some(Severity::Error2),
        ProtoSeverity::Error3 => Some(Severity::Error3),
        ProtoSeverity::Error4 => Some(Severity::Error4),
        ProtoSeverity::Fatal => Some(Severity::Fatal),
        ProtoSeverity::Fatal2 => Some(Severity::Fatal2),
        ProtoSeverity::Fatal3 => Some(Severity::Fatal3),
        ProtoSeverity::Fatal4 => Some(Severity::Fatal4),
    }
}

/// Extracts an int severity number from a bare int or anything duck-typed
/// with a `.value` (e.g. Python's own `opentelemetry._logs.SeverityNumber`).
fn extract_severity_i32(val: &Bound<PyAny>) -> PyResult<i32> {
    if val.hasattr("value")? {
        return val.getattr("value")?.extract();
    }
    val.extract()
}

fn leak_str(s: String) -> &'static str {
    // `LogRecord::set_severity_text`/`set_event_name` require `&'static
    // str` (the trait is written for compile-time-known SDK/instrumentation
    // strings). Values here come from Python at call time, so there is no
    // way to get a genuinely static borrow; leaking is the only option
    // that fits the trait, same trade-off `Box::leak` callers elsewhere in
    // the ecosystem make for this exact trait shape.
    Box::leak(s.into_boxed_str())
}

/// Python-facing data bag for a log record, mirroring the C++ wrapper's
/// `LogRecordWrapper`: fields are plain Python objects until `emit()`
/// time, when `Logger.emit` populates a real SDK log record from them.
#[pyclass(module = "otel_python_rust", name = "LogRecord")]
pub struct PyLogRecord {
    #[pyo3(get, set)]
    pub timestamp: u64,
    #[pyo3(get, set)]
    pub observed_timestamp: u64,
    pub severity_number: i32,
    #[pyo3(get, set)]
    pub severity_text: Option<String>,
    #[pyo3(get, set)]
    pub body: Option<Py<PyAny>>,
    #[pyo3(get, set)]
    pub attributes: Option<Py<PyDict>>,
    #[pyo3(get, set)]
    pub event_name: Option<String>,
    /// Kept as the exact object passed in (not re-derived) so `r.exception
    /// is e` holds, matching the real API's `LogRecord.exception` property.
    #[pyo3(get, set)]
    pub exception: Option<Py<PyAny>>,
}

#[pymethods]
impl PyLogRecord {
    #[new]
    #[pyo3(signature = (timestamp=None, observed_timestamp=None, severity_number=None, severity_text=None, body=None, attributes=None, event_name=None, exception=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        timestamp: Option<u64>,
        observed_timestamp: Option<u64>,
        severity_number: Option<&Bound<PyAny>>,
        severity_text: Option<String>,
        body: Option<Py<PyAny>>,
        attributes: Option<Py<PyDict>>,
        event_name: Option<String>,
        exception: Option<Py<PyAny>>,
    ) -> PyResult<Self> {
        let severity_number = match severity_number {
            Some(s) => extract_severity_i32(s)?,
            None => 0,
        };
        Ok(PyLogRecord {
            timestamp: timestamp.unwrap_or(0),
            observed_timestamp: observed_timestamp.unwrap_or(0),
            severity_number,
            severity_text,
            body,
            attributes,
            event_name,
            exception,
        })
    }

    /// Returns the real `opentelemetry._logs.SeverityNumber` member (not a
    /// bare int), matching the real Python API's `LogRecord.severity_number`
    /// property -- that's the ecosystem's own enum for this (see the
    /// module-level note on why this crate doesn't define its own copy).
    #[getter]
    fn get_severity_number(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let module = PyModule::import(py, "opentelemetry._logs")?;
        let enum_cls = module.getattr("SeverityNumber")?;
        Ok(enum_cls.call1((self.severity_number,))?.unbind())
    }

    #[setter]
    fn set_severity_number(&mut self, val: &Bound<PyAny>) -> PyResult<()> {
        self.severity_number = extract_severity_i32(val)?;
        Ok(())
    }
}

#[pyclass(module = "otel_python_rust", name = "Logger")]
pub struct Logger {
    pub inner: SdkLogger,
}

#[pymethods]
impl Logger {
    #[pyo3(signature = (record=None, timestamp=None, observed_timestamp=None, severity_number=None, severity_text=None, body=None, attributes=None, event_name=None, exception=None))]
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &self,
        py: Python<'_>,
        record: Option<&Bound<PyAny>>,
        timestamp: Option<u64>,
        observed_timestamp: Option<u64>,
        severity_number: Option<&Bound<PyAny>>,
        severity_text: Option<String>,
        body: Option<&Bound<PyAny>>,
        attributes: Option<&Bound<PyDict>>,
        event_name: Option<String>,
        exception: Option<&Bound<PyAny>>,
    ) -> PyResult<()> {
        let _ = exception;

        if let Some(rec) = record {
            if !rec.is_none() {
                if let Ok(bound) = rec.cast::<PyLogRecord>() {
                    let r = bound.borrow();
                    return self.emit_record(py, &r);
                }
                // Duck-typed Python OTel LogRecord bridge: pull the same
                // fields off whatever object was handed in.
                if rec.hasattr("severity_number")? {
                    let r = PyLogRecord {
                        timestamp: opt_u64_attr(rec, "timestamp")?,
                        observed_timestamp: opt_u64_attr(rec, "observed_timestamp")?,
                        severity_number: {
                            let sn = rec.getattr("severity_number")?;
                            if sn.is_none() { 0 } else { extract_severity_i32(&sn)? }
                        },
                        severity_text: opt_str_attr(rec, "severity_text")?,
                        body: opt_any_attr(rec, "body")?,
                        attributes: opt_dict_attr(rec, "attributes")?,
                        event_name: opt_str_attr(rec, "event_name")?,
                        exception: opt_any_attr(rec, "exception")?,
                    };
                    return self.emit_record(py, &r);
                }
            }
        }

        let mut out = self.inner.create_log_record();
        let sev = match severity_number {
            Some(s) if !s.is_none() => extract_severity_i32(s)?,
            _ => 0,
        };
        if let Some(sev) = severity_from_i32(sev) {
            out.set_severity_number(sev);
        }
        if let Some(t) = severity_text {
            out.set_severity_text(leak_str(t));
        }
        if let Some(n) = event_name {
            out.set_event_name(leak_str(n));
        }
        if timestamp.unwrap_or(0) != 0 {
            out.set_timestamp(systemtime_from_ns(timestamp.unwrap()));
        }
        if observed_timestamp.unwrap_or(0) != 0 {
            out.set_observed_timestamp(systemtime_from_ns(observed_timestamp.unwrap()));
        }
        if let Some(b) = body {
            if !b.is_none() {
                out.set_body(py_to_any_value(b)?);
            }
        }
        if let Some(a) = attributes {
            for (k, v) in dict_to_any_attrs(a)? {
                out.add_attribute(k, v);
            }
        }
        self.inner.emit(out);
        Ok(())
    }
}

impl Logger {
    fn emit_record(&self, py: Python<'_>, r: &PyLogRecord) -> PyResult<()> {
        let mut out = self.inner.create_log_record();
        if let Some(sev) = severity_from_i32(r.severity_number) {
            out.set_severity_number(sev);
        }
        if let Some(t) = &r.severity_text {
            out.set_severity_text(leak_str(t.clone()));
        }
        if let Some(n) = &r.event_name {
            out.set_event_name(leak_str(n.clone()));
        }
        if r.timestamp != 0 {
            out.set_timestamp(systemtime_from_ns(r.timestamp));
        }
        if r.observed_timestamp != 0 {
            out.set_observed_timestamp(systemtime_from_ns(r.observed_timestamp));
        }
        if let Some(b) = &r.body {
            let bound = b.bind(py);
            if !bound.is_none() {
                out.set_body(py_to_any_value(bound)?);
            }
        }
        if let Some(a) = &r.attributes {
            for (k, v) in dict_to_any_attrs(a.bind(py))? {
                out.add_attribute(k, v);
            }
        }
        self.inner.emit(out);
        Ok(())
    }
}

fn systemtime_from_ns(ns: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(ns)
}

fn opt_u64_attr(obj: &Bound<PyAny>, name: &str) -> PyResult<u64> {
    if !obj.hasattr(name)? {
        return Ok(0);
    }
    let v = obj.getattr(name)?;
    if v.is_none() {
        Ok(0)
    } else {
        v.extract()
    }
}

fn opt_str_attr(obj: &Bound<PyAny>, name: &str) -> PyResult<Option<String>> {
    if !obj.hasattr(name)? {
        return Ok(None);
    }
    let v = obj.getattr(name)?;
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(v.extract()?))
    }
}

fn opt_any_attr(obj: &Bound<PyAny>, name: &str) -> PyResult<Option<Py<PyAny>>> {
    if !obj.hasattr(name)? {
        return Ok(None);
    }
    let v = obj.getattr(name)?;
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(v.unbind()))
    }
}

fn opt_dict_attr(obj: &Bound<PyAny>, name: &str) -> PyResult<Option<Py<PyDict>>> {
    if !obj.hasattr(name)? {
        return Ok(None);
    }
    let v = obj.getattr(name)?;
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(v.cast::<PyDict>()?.clone().unbind()))
    }
}

#[pyclass(module = "otel_python_rust", name = "LoggerProvider")]
pub struct LoggerProvider {
    pub inner: Option<SdkLoggerProvider>,
}

#[pymethods]
impl LoggerProvider {
    #[pyo3(signature = (name, version=None, schema_url=None, attributes=None))]
    fn get_logger(
        &self,
        name: String,
        version: Option<String>,
        schema_url: Option<String>,
        attributes: Option<&Bound<PyDict>>,
    ) -> PyResult<Logger> {
        let Some(provider) = &self.inner else {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "LoggerProvider is not configured",
            ));
        };
        let mut builder = InstrumentationScope::builder(name);
        if let Some(v) = version {
            builder = builder.with_version(v);
        }
        if let Some(s) = schema_url {
            builder = builder.with_schema_url(s);
        }
        if let Some(a) = attributes {
            builder = builder.with_attributes(crate::attrs::dict_to_keyvalues(a)?);
        }
        Ok(Logger {
            inner: provider.logger_with_scope(builder.build()),
        })
    }

    // Export failures during shutdown (no live collector, connection
    // refused mid-flush, etc.) are logged, not raised: matching
    // honeycomb-pycpp, whose C++ shutdown doesn't surface a Python
    // exception for them either, and consistent with the batch
    // processors' own "best effort" export philosophy elsewhere in
    // this SDK.
    fn shutdown(&mut self) -> PyResult<()> {
        if let Some(p) = self.inner.take() {
            if let Err(e) = p.shutdown() {
                eprintln!("otel_python_rust: shutdown: {e}");
            }
        }
        Ok(())
    }

    #[getter]
    fn configured(&self) -> bool {
        self.inner.is_some()
    }
}

