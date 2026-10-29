use opentelemetry::trace::{SpanContext as OtelSpanContext, TraceContextExt, TraceFlags, TraceId, SpanId, TraceState};
use opentelemetry::Context;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyModule;

use crate::span::PySpan;

/// Resolves any Python object standing in for a `context:` parameter into
/// our own `Context` -- `None` (-> current), our own `PyContext`, *or* a
/// real `opentelemetry.context.Context` (what every standard
/// instrumentation library actually passes, e.g.
/// `opentelemetry-instrumentation-asgi` calling `tracer.start_span(name,
/// context=some_real_context, ...)` once this SDK's `TracerProvider` is
/// registered via `trace.set_tracer_provider(...)`). The third case needs
/// the same duck-typed span bridging `distro/patch_api.py`'s
/// `_context_attach_rust` does for the opposite direction (Python
/// `context.attach()` -> Rust context); never fails -- falls back to
/// `Context::current()` on any mismatch, matching that module's own
/// `except Exception: pass` tolerance.
pub fn context_from_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> Context {
    if obj.is_none() {
        return Context::current();
    }
    if let Ok(ctx) = obj.extract::<PyContext>() {
        return ctx.inner;
    }

    let bridge = || -> PyResult<Option<Context>> {
        let otel_context = PyModule::import(py, "opentelemetry.context")?;
        let propagation = PyModule::import(py, "opentelemetry.trace.propagation")?;
        let span_key = propagation.getattr("_SPAN_KEY")?;
        let span = otel_context.getattr("get_value")?.call1((span_key, obj))?;
        if span.is_none() {
            return Ok(None);
        }
        if span.hasattr("get_context")? {
            let inner_ctx = span.getattr("get_context")?.call0()?;
            if let Ok(pc) = inner_ctx.extract::<PyContext>() {
                return Ok(Some(pc.inner));
            }
        }
        if span.hasattr("get_span_context")? {
            let sc = span.getattr("get_span_context")?.call0()?;
            let trace_id_hex = format!("{:032x}", sc.getattr("trace_id")?.extract::<u128>()?);
            let span_id_hex = format!("{:016x}", sc.getattr("span_id")?.extract::<u64>()?);
            let trace_flags: u8 = sc.getattr("trace_flags")?.extract()?;
            let is_remote: bool = sc.getattr("is_remote").and_then(|v| v.extract()).unwrap_or(true);
            if let (Ok(tid), Ok(sid)) = (TraceId::from_hex(&trace_id_hex), SpanId::from_hex(&span_id_hex)) {
                let otel_sc = OtelSpanContext::new(
                    tid,
                    sid,
                    TraceFlags::new(trace_flags),
                    is_remote,
                    TraceState::default(),
                );
                return Ok(Some(Context::current().with_remote_span_context(otel_sc)));
            }
        }
        Ok(None)
    };
    bridge().ok().flatten().unwrap_or_else(Context::current)
}

/// Token returned by `Context.attach()`. Holds the `ContextGuard` that
/// restores the previous context on drop; `Context.detach()` drops it
/// explicitly rather than relying on Rust scope exit, since Python code
/// controls the attach/detach pairing, not a lexical block here.
#[pyclass(module = "otel_python_rust", name = "_ContextToken", unsendable)]
pub struct PyContextToken {
    guard: Option<opentelemetry::ContextGuard>,
}

/// Mirrors `opentelemetry.context.Context`, backed by opentelemetry-rust's
/// own thread-local current-context stack (entirely separate from
/// Python's own `opentelemetry.context` thread-local -- bridging the two
/// is what `otel_python_rust.distro.patch_api` is for, the same role the C++
/// wrapper's `RuntimeContext` bridge plays for honeycomb-pycpp).
#[pyclass(module = "otel_python_rust", name = "Context", from_py_object)]
#[derive(Clone)]
pub struct PyContext {
    pub inner: Context,
}

impl PyContext {
    pub fn from_context(inner: Context) -> Self {
        PyContext { inner }
    }
}

#[pymethods]
impl PyContext {
    #[new]
    fn new() -> Self {
        PyContext {
            inner: Context::current(),
        }
    }

    #[staticmethod]
    fn get_current() -> Self {
        PyContext {
            inner: Context::current(),
        }
    }

    fn attach(&self) -> PyContextToken {
        PyContextToken {
            guard: Some(self.inner.clone().attach()),
        }
    }

    #[staticmethod]
    fn detach(mut token: PyRefMut<'_, PyContextToken>) {
        token.guard.take();
    }

    fn get_span(&self) -> Option<PySpan> {
        if self.inner.has_active_span() {
            Some(PySpan::from_context(self.inner.clone()))
        } else {
            None
        }
    }

    #[staticmethod]
    #[pyo3(signature = (trace_id_hex, span_id_hex, trace_flags=1, is_remote=true))]
    fn create_with_span_context(
        trace_id_hex: String,
        span_id_hex: String,
        trace_flags: u8,
        is_remote: bool,
    ) -> PyResult<Self> {
        let trace_id = TraceId::from_hex(&trace_id_hex)
            .map_err(|e| PyValueError::new_err(format!("invalid trace_id_hex: {e}")))?;
        let span_id = SpanId::from_hex(&span_id_hex)
            .map_err(|e| PyValueError::new_err(format!("invalid span_id_hex: {e}")))?;
        let sc = OtelSpanContext::new(
            trace_id,
            span_id,
            TraceFlags::new(trace_flags),
            is_remote,
            TraceState::default(),
        );
        let base = Context::current();
        Ok(PyContext {
            inner: base.with_remote_span_context(sc),
        })
    }
}
