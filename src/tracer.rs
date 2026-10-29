use std::time::{Duration, UNIX_EPOCH};

use opentelemetry::trace::{Link, SpanBuilder, TraceContextExt, TracerProvider as _};
use opentelemetry::{Context, InstrumentationScope, KeyValue};
use opentelemetry_sdk::trace::{SdkTracer, SdkTracerProvider};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyModule};

use crate::attrs::opt_dict_to_keyvalues;
use crate::context::context_from_py;
use crate::span::{PySpan, SpanKind};
use crate::span_context::PySpanContext;

fn parse_kind(kind: Option<&Bound<PyAny>>) -> PyResult<SpanKind> {
    let Some(kind) = kind else {
        return Ok(SpanKind::INTERNAL);
    };
    if kind.is_none() {
        return Ok(SpanKind::INTERNAL);
    }
    if let Ok(k) = kind.extract::<SpanKind>() {
        return Ok(k);
    }
    let v: i32 = if kind.hasattr("value")? {
        kind.getattr("value")?.extract()?
    } else {
        kind.extract()?
    };
    Ok(SpanKind::from_i32(v))
}

fn parse_links(links: Option<&Bound<PyAny>>) -> PyResult<Vec<Link>> {
    let Some(links) = links else {
        return Ok(Vec::new());
    };
    if links.is_none() {
        return Ok(Vec::new());
    }
    let list = links.cast::<PyList>().map_err(|_| {
        pyo3::exceptions::PyTypeError::new_err("links must be a list or None")
    })?;
    let mut out = Vec::with_capacity(list.len());
    for item in list.iter() {
        if !item.hasattr("context")? {
            continue;
        }
        let ctx = item.getattr("context")?;
        let Ok(sc) = ctx.extract::<PySpanContext>() else {
            continue;
        };
        let attrs = if item.hasattr("attributes")? {
            let a = item.getattr("attributes")?;
            opt_dict_to_keyvalues(&a)?
        } else {
            Vec::new()
        };
        out.push(Link::new(sc.inner, attrs, 0));
    }
    Ok(out)
}

/// Shared by `Tracer.start_span` and `_SpanContextManagerCore.__enter__`:
/// builds and starts a span as a child of `parent_ctx`, without attaching
/// it. Returns the new context (with the span set) and the parent's span
/// id, since the generic `Span` trait has no way to recover "my parent"
/// once built -- it has to be captured before the child exists.
pub fn build_span(
    tracer: &SdkTracer,
    name: String,
    parent_ctx: &Context,
    kind: SpanKind,
    attributes: Vec<KeyValue>,
    links: Vec<Link>,
    start_time: Option<u64>,
) -> (Context, String) {
    // Empty string for a root span (no parent), matching the real API's
    // `Span.parent.span_id` being `None` -- not the formatted-but-invalid
    // all-zero span id `SpanId::INVALID` would otherwise print as.
    let parent_span_id = {
        let id = parent_ctx.span().span_context().span_id();
        if id == opentelemetry::trace::SpanId::INVALID {
            String::new()
        } else {
            format!("{id}")
        }
    };

    let mut builder = SpanBuilder::from_name(name).with_kind(kind.to_otel());
    if !attributes.is_empty() {
        builder = builder.with_attributes(attributes);
    }
    if !links.is_empty() {
        builder = builder.with_links(links);
    }
    if let Some(ts) = start_time {
        builder = builder.with_start_time(UNIX_EPOCH + Duration::from_nanos(ts));
    }

    let span = builder.start_with_context(tracer, parent_ctx);
    let new_ctx = parent_ctx.with_span(span);
    (new_ctx, parent_span_id)
}

#[pyclass(module = "otel_python_rust", name = "Tracer", from_py_object)]
#[derive(Clone)]
pub struct PyTracer {
    pub inner: SdkTracer,
}

#[pymethods]
impl PyTracer {
    #[pyo3(signature = (name, context=None, kind=None, attributes=None, links=None, start_time=None, record_exception=true, set_status_on_exception=true))]
    #[allow(clippy::too_many_arguments)]
    fn start_span(
        &self,
        py: Python<'_>,
        name: String,
        context: Option<&Bound<PyAny>>,
        kind: Option<&Bound<PyAny>>,
        attributes: Option<&Bound<PyAny>>,
        links: Option<&Bound<PyAny>>,
        start_time: Option<u64>,
        record_exception: bool,
        set_status_on_exception: bool,
    ) -> PyResult<PySpan> {
        let parent_ctx = resolve_context(py, context);
        let kind = parse_kind(kind)?;
        let attrs = match attributes {
            Some(a) => opt_dict_to_keyvalues(a)?,
            None => Vec::new(),
        };
        let link_vec = parse_links(links)?;

        let (new_ctx, parent_span_id) =
            build_span(&self.inner, name, &parent_ctx, kind, attrs, link_vec, start_time);
        let mut span = PySpan::from_parts(new_ctx, kind, parent_span_id);
        span.set_record_exception_flag(record_exception);
        span.set_status_on_exception_flag(set_status_on_exception);
        Ok(span)
    }

    #[pyo3(signature = (name, context=None, kind=None, attributes=None, links=None, start_time=None, record_exception=true, set_status_on_exception=true, end_on_exit=true))]
    #[allow(clippy::too_many_arguments)]
    fn start_as_current_span(
        &self,
        py: Python<'_>,
        name: String,
        context: Option<Py<PyAny>>,
        kind: Option<Py<PyAny>>,
        attributes: Option<Py<PyAny>>,
        links: Option<Py<PyAny>>,
        start_time: Option<u64>,
        record_exception: bool,
        set_status_on_exception: bool,
        end_on_exit: bool,
    ) -> PyResult<Py<PyAny>> {
        let core = SpanContextManagerCore {
            tracer: self.inner.clone(),
            name,
            context,
            kind,
            attributes,
            links,
            start_time,
            record_exception,
            set_status_on_exception,
            end_on_exit,
            span: None,
            guard: None,
        };
        let core_obj = Py::new(py, core)?;
        let module = PyModule::import(py, "otel_python_rust")?;
        let span_cm = module.getattr("_span_cm")?;
        Ok(span_cm.call1((core_obj,))?.unbind())
    }
}

fn resolve_context(py: Python<'_>, context: Option<&Bound<PyAny>>) -> Context {
    match context {
        Some(c) => context_from_py(py, c),
        None => Context::current(),
    }
}

/// Backs `Tracer.start_as_current_span`'s return value. Lazy (span is only
/// created in `__enter__`) so the same object can be used as a decorator
/// (`@tracer.start_as_current_span("name")`), re-entering via `_clone()`
/// on every call -- mirrors the C++ wrapper's `SpanContextManager` exactly
/// (see bindings.cpp), just without needing a `py::exec`'d contextlib
/// shim: the Python-side glue lives in `otel_python_rust/__init__.py` instead.
#[pyclass(module = "otel_python_rust", name = "_SpanContextManagerCore", unsendable, from_py_object)]
struct SpanContextManagerCore {
    tracer: SdkTracer,
    name: String,
    context: Option<Py<PyAny>>,
    kind: Option<Py<PyAny>>,
    attributes: Option<Py<PyAny>>,
    links: Option<Py<PyAny>>,
    start_time: Option<u64>,
    record_exception: bool,
    set_status_on_exception: bool,
    end_on_exit: bool,
    span: Option<Py<PySpan>>,
    // Holds the attach() guard from __enter__ until __exit__ drops it,
    // restoring whatever context was current before this span activated.
    guard: Option<opentelemetry::ContextGuard>,
}

impl Clone for SpanContextManagerCore {
    fn clone(&self) -> Self {
        Python::attach(|py| SpanContextManagerCore {
            tracer: self.tracer.clone(),
            name: self.name.clone(),
            context: self.context.as_ref().map(|c| c.clone_ref(py)),
            kind: self.kind.as_ref().map(|c| c.clone_ref(py)),
            attributes: self.attributes.as_ref().map(|c| c.clone_ref(py)),
            links: self.links.as_ref().map(|c| c.clone_ref(py)),
            start_time: self.start_time,
            record_exception: self.record_exception,
            set_status_on_exception: self.set_status_on_exception,
            end_on_exit: self.end_on_exit,
            span: None,
            guard: None,
        })
    }
}

#[pymethods]
impl SpanContextManagerCore {
    fn __enter__(&mut self, py: Python<'_>) -> PyResult<Py<PySpan>> {
        let context_bound = self.context.as_ref().map(|c| c.bind(py).clone());
        let kind_bound = self.kind.as_ref().map(|c| c.bind(py).clone());
        let attrs_bound = self.attributes.as_ref().map(|c| c.bind(py).clone());
        let links_bound = self.links.as_ref().map(|c| c.bind(py).clone());

        let parent_ctx = resolve_context(py, context_bound.as_ref());
        let kind = parse_kind(kind_bound.as_ref())?;
        let attrs = match &attrs_bound {
            Some(a) => opt_dict_to_keyvalues(a)?,
            None => Vec::new(),
        };
        let link_vec = parse_links(links_bound.as_ref())?;

        let (new_ctx, parent_span_id) = build_span(
            &self.tracer,
            self.name.clone(),
            &parent_ctx,
            kind,
            attrs,
            link_vec,
            self.start_time,
        );
        let mut span = PySpan::from_parts(new_ctx.clone(), kind, parent_span_id);
        span.set_record_exception_flag(self.record_exception);
        span.set_status_on_exception_flag(self.set_status_on_exception);
        span.set_end_on_exit_flag(self.end_on_exit);
        self.guard = Some(new_ctx.attach());

        let span_py = Py::new(py, span)?;
        self.span = Some(span_py.clone_ref(py));
        Ok(span_py)
    }

    #[pyo3(signature = (exc_type, exc_value, traceback))]
    fn __exit__(
        &mut self,
        py: Python<'_>,
        exc_type: &Bound<PyAny>,
        exc_value: &Bound<PyAny>,
        traceback: &Bound<PyAny>,
    ) -> PyResult<bool> {
        let Some(span) = self.span.take() else {
            return Ok(false);
        };
        let span_bound = span.bind(py);
        let result = span_bound.call_method1("__exit__", (exc_type, exc_value, traceback))?;
        // Drop the guard *after* the span's own __exit__ (which may end()
        // it) but before returning, restoring whatever context was
        // current prior to __enter__.
        self.guard.take();
        result.extract()
    }

    /// Called by the pure-Python `_span_cm` glue on every `with`/decorator
    /// invocation, so repeated use (as a decorator applied to a function
    /// called more than once) gets a fresh span each time rather than
    /// reusing one that already ended.
    fn _clone(&self) -> Self {
        self.clone()
    }
}

#[pyclass(module = "otel_python_rust", name = "TracerProvider")]
pub struct PyTracerProvider {
    pub inner: Option<SdkTracerProvider>,
}

#[pymethods]
impl PyTracerProvider {
    #[pyo3(signature = (instrumenting_module_name, instrumenting_library_version=None, schema_url=None, attributes=None, provider=None))]
    fn get_tracer(
        &self,
        instrumenting_module_name: String,
        instrumenting_library_version: Option<String>,
        schema_url: Option<String>,
        attributes: Option<&Bound<PyDict>>,
        provider: Option<&Bound<PyAny>>,
    ) -> PyResult<PyTracer> {
        let _ = provider;
        let Some(sdk_provider) = &self.inner else {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "TracerProvider is not configured",
            ));
        };
        let mut builder = InstrumentationScope::builder(instrumenting_module_name);
        if let Some(v) = instrumenting_library_version {
            builder = builder.with_version(v);
        }
        if let Some(s) = schema_url {
            builder = builder.with_schema_url(s);
        }
        if let Some(a) = attributes {
            builder = builder.with_attributes(crate::attrs::dict_to_keyvalues(a)?);
        }
        let scope = builder.build();
        Ok(PyTracer {
            inner: sdk_provider.tracer_with_scope(scope),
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
