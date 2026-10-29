use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opentelemetry::trace::{Status as OtelStatus, TraceContextExt};
use opentelemetry::Context;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule, PyTraceback, PyType};

use crate::attrs::{opt_dict_to_keyvalues, py_to_keyvalue};
use crate::context::PyContext;
use crate::span_context::PySpanContext;
use crate::status::{Status, StatusCode};

// Variant names match `opentelemetry.trace.SpanKind` (INTERNAL/SERVER/...),
// not Rust naming conventions -- this enum is Python-API surface.
#[allow(non_camel_case_types)]
#[pyclass(module = "otel_python_rust", eq, eq_int, hash, frozen, from_py_object)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpanKind {
    INTERNAL = 0,
    SERVER = 1,
    CLIENT = 2,
    PRODUCER = 3,
    CONSUMER = 4,
}

#[pymethods]
impl SpanKind {
    // `eq_int` gives comparison against a bare int, but not a `.value`
    // property the way a real Python `Enum` has one -- add it to match.
    #[getter]
    fn value(&self) -> i32 {
        *self as i32
    }
}

impl SpanKind {
    pub fn to_otel(self) -> opentelemetry::trace::SpanKind {
        match self {
            SpanKind::INTERNAL => opentelemetry::trace::SpanKind::Internal,
            SpanKind::SERVER => opentelemetry::trace::SpanKind::Server,
            SpanKind::CLIENT => opentelemetry::trace::SpanKind::Client,
            SpanKind::PRODUCER => opentelemetry::trace::SpanKind::Producer,
            SpanKind::CONSUMER => opentelemetry::trace::SpanKind::Consumer,
        }
    }

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => SpanKind::SERVER,
            2 => SpanKind::CLIENT,
            3 => SpanKind::PRODUCER,
            4 => SpanKind::CONSUMER,
            _ => SpanKind::INTERNAL,
        }
    }
}

fn systemtime_from_ns(ns: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(ns)
}

/// A span, represented as an `opentelemetry::Context` with this span
/// activated -- not as an owned concrete SDK span. This lets `Context::
/// get_span()` hand back a fully-functional `Span` for *any* context
/// (including one bridging a remote/propagated span context), the same
/// way the real Python API and the C++ wrapper's `RuntimeContext`-backed
/// `ContextWrapper::get_span()` do. All mutation goes through the generic
/// `Span` trait via `Context::span()`, which is why `&self` (not `&mut
/// self`) is enough for every method here except the __exit__ flags.
#[pyclass(module = "otel_python_rust", name = "Span")]
pub struct PySpan {
    pub context: Context,
    kind: SpanKind,
    parent_span_id: String,
    record_exception_flag: bool,
    set_status_on_exception_flag: bool,
    end_on_exit_flag: bool,
}

impl PySpan {
    pub fn from_parts(context: Context, kind: SpanKind, parent_span_id: String) -> Self {
        PySpan {
            context,
            kind,
            parent_span_id,
            record_exception_flag: true,
            set_status_on_exception_flag: true,
            end_on_exit_flag: true,
        }
    }

    /// Used by `Context::get_span()`: kind/parent are unknowable from a
    /// bare context, so they default to Internal/empty -- best-effort,
    /// same as reconstructing a span handle from an arbitrary context in
    /// the real API.
    pub fn from_context(context: Context) -> Self {
        Self::from_parts(context, SpanKind::INTERNAL, String::new())
    }

    fn record_exception_event(
        &self,
        py: Python<'_>,
        exc_type: &Bound<PyType>,
        exc_value: &Bound<PyAny>,
        traceback: Option<&Bound<PyTraceback>>,
        extra_attrs: Option<&Bound<PyDict>>,
        escaped: bool,
        timestamp: Option<u64>,
    ) -> PyResult<()> {
        let type_str: String = if exc_type.hasattr("__qualname__")? {
            exc_type.getattr("__qualname__")?.extract()?
        } else {
            exc_type.getattr("__name__")?.extract()?
        };
        let message_str: String = exc_value.str()?.extract()?;
        let mut stacktrace_str = String::new();
        if let Some(tb) = traceback {
            if let Ok(tb_mod) = PyModule::import(py, "traceback") {
                if let Ok(lines) = tb_mod
                    .getattr("format_exception")
                    .and_then(|f| f.call1((exc_type, exc_value, tb)))
                {
                    let empty = pyo3::types::PyString::new(py, "");
                    if let Ok(joined) = empty.call_method1("join", (lines,)) {
                        stacktrace_str = joined.extract().unwrap_or_default();
                    }
                }
            }
        }

        let attrs = pyo3::types::PyDict::new(py);
        attrs.set_item("exception.type", &type_str)?;
        attrs.set_item("exception.message", &message_str)?;
        if !stacktrace_str.is_empty() {
            attrs.set_item("exception.stacktrace", &stacktrace_str)?;
        }
        if escaped {
            attrs.set_item("exception.escaped", true)?;
        }
        if let Some(extra) = extra_attrs {
            for (k, v) in extra.iter() {
                attrs.set_item(k, v)?;
            }
        }

        let kvs = crate::attrs::dict_to_keyvalues(&attrs)?;
        if let Some(ts) = timestamp {
            self.context
                .span()
                .add_event_with_timestamp("exception", systemtime_from_ns(ts), kvs);
        } else {
            self.context.span().add_event("exception", kvs);
        }
        Ok(())
    }
}

#[pymethods]
impl PySpan {
    #[pyo3(signature = (key, value))]
    fn set_attribute(&self, key: &str, value: &Bound<PyAny>) -> PyResult<()> {
        self.context.span().set_attribute(py_to_keyvalue(key, value)?);
        Ok(())
    }

    fn set_attributes(&self, attributes: &Bound<PyDict>) -> PyResult<()> {
        self.context
            .span()
            .set_attributes(crate::attrs::dict_to_keyvalues(attributes)?);
        Ok(())
    }

    #[pyo3(signature = (name, attributes=None, timestamp=None))]
    fn add_event(
        &self,
        name: String,
        attributes: Option<&Bound<PyAny>>,
        timestamp: Option<u64>,
    ) -> PyResult<()> {
        let attrs = match attributes {
            Some(a) => opt_dict_to_keyvalues(a)?,
            None => Vec::new(),
        };
        match timestamp {
            Some(ts) => self
                .context
                .span()
                .add_event_with_timestamp(name, systemtime_from_ns(ts), attrs),
            None => self.context.span().add_event(name, attrs),
        }
        Ok(())
    }

    #[pyo3(signature = (exception, attributes=None, timestamp=None, escaped=false))]
    fn record_exception(
        &self,
        py: Python<'_>,
        exception: &Bound<PyAny>,
        attributes: Option<&Bound<PyDict>>,
        timestamp: Option<u64>,
        escaped: bool,
    ) -> PyResult<()> {
        let exc_type = exception.get_type();
        let traceback = exception
            .getattr("__traceback__")
            .ok()
            .and_then(|t| t.cast_into::<PyTraceback>().ok());
        self.record_exception_event(
            py,
            &exc_type,
            exception,
            traceback.as_ref(),
            attributes,
            escaped,
            timestamp,
        )
    }

    #[pyo3(signature = (status, description=None))]
    fn set_status(&self, status: &Bound<PyAny>, description: Option<String>) -> PyResult<()> {
        let resolved: Status = if let Ok(s) = status.extract::<Status>() {
            if let Some(desc) = description {
                Status::new(s.status_code, Some(desc))
            } else {
                s
            }
        } else if status.hasattr("status_code")? && status.hasattr("description")? {
            let status_code_obj = status.getattr("status_code")?;
            let code_value: i32 = if status_code_obj.hasattr("value")? {
                status_code_obj.getattr("value")?.extract()?
            } else {
                status_code_obj.extract()?
            };
            let desc = if let Some(d) = description {
                Some(d)
            } else {
                let d = status.getattr("description")?;
                if d.is_none() {
                    None
                } else {
                    Some(d.extract()?)
                }
            };
            Status::new(StatusCode::from_i32(code_value), desc)
        } else if status.extract::<i32>().is_ok() || status.hasattr("value")? {
            let code_value: i32 = if status.hasattr("value")? {
                status.getattr("value")?.extract()?
            } else {
                status.extract()?
            };
            Status::new(StatusCode::from_i32(code_value), description)
        } else {
            return Err(PyTypeError::new_err(
                "set_status expects a Status object or a StatusCode enum value",
            ));
        };
        self.context.span().set_status(resolved.to_otel());
        Ok(())
    }

    fn update_name(&self, name: String) {
        self.context.span().update_name(name);
    }

    #[pyo3(signature = (end_time=None))]
    fn end(&self, end_time: Option<u64>) {
        match end_time {
            Some(ts) => self.context.span().end_with_timestamp(systemtime_from_ns(ts)),
            None => self.context.span().end(),
        }
    }

    fn is_recording(&self) -> bool {
        self.context.span().is_recording()
    }

    fn get_trace_id(&self) -> String {
        format!("{}", self.context.span().span_context().trace_id())
    }

    fn get_span_id(&self) -> String {
        format!("{}", self.context.span().span_context().span_id())
    }

    fn get_parent_span_id(&self) -> String {
        self.parent_span_id.clone()
    }

    #[getter]
    fn kind(&self) -> SpanKind {
        self.kind
    }

    fn get_context(&self) -> PyContext {
        PyContext::from_context(self.context.clone())
    }

    fn get_span_context(&self) -> PySpanContext {
        PySpanContext::new(self.context.span().span_context().clone())
    }

    #[pyo3(signature = (context, attributes=None))]
    fn add_link(&self, context: &PySpanContext, attributes: Option<&Bound<PyAny>>) -> PyResult<()> {
        let attrs = match attributes {
            Some(a) => opt_dict_to_keyvalues(a)?,
            None => Vec::new(),
        };
        self.context.span().add_link(context.inner.clone(), attrs);
        Ok(())
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (exc_type, exc_value, traceback))]
    fn __exit__(
        &self,
        py: Python<'_>,
        exc_type: &Bound<PyAny>,
        exc_value: &Bound<PyAny>,
        traceback: &Bound<PyAny>,
    ) -> PyResult<bool> {
        if !exc_type.is_none() {
            if self.record_exception_flag {
                let ty = exc_type.cast::<PyType>().map_err(|_| {
                    PyTypeError::new_err("__exit__ exc_type must be a type")
                })?;
                let tb = traceback.cast::<PyTraceback>().ok();
                self.record_exception_event(py, ty, exc_value, tb, None, true, None)?;
            }
            if self.set_status_on_exception_flag {
                let message: String = exc_value.str()?.extract()?;
                self.context
                    .span()
                    .set_status(OtelStatus::Error { description: message.into() });
            }
        }
        if self.end_on_exit_flag {
            self.context.span().end();
        }
        Ok(false)
    }

    pub(crate) fn set_record_exception_flag(&mut self, v: bool) {
        self.record_exception_flag = v;
    }

    pub(crate) fn set_status_on_exception_flag(&mut self, v: bool) {
        self.set_status_on_exception_flag = v;
    }

    pub(crate) fn set_end_on_exit_flag(&mut self, v: bool) {
        self.end_on_exit_flag = v;
    }

    fn get_record_exception_flag(&self) -> bool {
        self.record_exception_flag
    }

    fn get_set_status_on_exception_flag(&self) -> bool {
        self.set_status_on_exception_flag
    }

    fn get_end_on_exit_flag(&self) -> bool {
        self.end_on_exit_flag
    }
}
