use opentelemetry::trace::SpanContext as OtelSpanContext;
use pyo3::prelude::*;
use pyo3::types::PyModule;

/// Mirrors `opentelemetry.trace.SpanContext`. `trace_id`/`span_id` are
/// exposed as Python ints (not hex strings) to match the real API, built
/// via `int(hex, 16)` the same way the C++ wrapper does.
#[pyclass(module = "otel_python_rust", name = "SpanContext", from_py_object)]
#[derive(Clone)]
pub struct PySpanContext {
    pub inner: OtelSpanContext,
}

impl PySpanContext {
    pub fn new(inner: OtelSpanContext) -> Self {
        PySpanContext { inner }
    }
}

#[pymethods]
impl PySpanContext {
    #[getter]
    fn trace_id(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let hex = format!("{}", self.inner.trace_id());
        let builtins = PyModule::import(py, "builtins")?;
        Ok(builtins.getattr("int")?.call1((hex, 16))?.unbind())
    }

    #[getter]
    fn span_id(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let hex = format!("{}", self.inner.span_id());
        let builtins = PyModule::import(py, "builtins")?;
        Ok(builtins.getattr("int")?.call1((hex, 16))?.unbind())
    }

    #[getter]
    fn trace_flags(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let trace_mod = PyModule::import(py, "opentelemetry.trace")?;
        Ok(trace_mod
            .getattr("TraceFlags")?
            .call1((self.inner.trace_flags().to_u8(),))?
            .unbind())
    }

    #[getter]
    fn is_remote(&self) -> bool {
        self.inner.is_remote()
    }

    #[getter]
    fn is_valid(&self) -> bool {
        self.inner.is_valid()
    }

    #[getter]
    fn trace_state(&self) -> String {
        self.inner.trace_state().header()
    }
}
