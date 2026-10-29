use opentelemetry::metrics::{AsyncInstrument, MeterProvider as _};
use opentelemetry::{InstrumentationScope, KeyValue};
use opentelemetry_sdk::metrics::SdkMeterProvider;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::attrs::{dict_to_keyvalues, opt_dict_to_keyvalues};

/// Mirrors `opentelemetry.metrics.Observation`: a value plus optional
/// attributes, handed back from an observable-instrument callback.
#[pyclass(module = "otel_python_rust", name = "Observation", from_py_object)]
#[derive(Clone)]
pub struct Observation {
    #[pyo3(get)]
    pub value: f64,
    attributes: Vec<KeyValue>,
}

#[pymethods]
impl Observation {
    #[new]
    #[pyo3(signature = (value, attributes=None))]
    fn new(value: f64, attributes: Option<&Bound<PyAny>>) -> PyResult<Self> {
        let attrs = match attributes {
            Some(a) => opt_dict_to_keyvalues(a)?,
            None => Vec::new(),
        };
        Ok(Observation {
            value,
            attributes: attrs,
        })
    }
}

macro_rules! sync_instrument {
    ($name:ident, $pyname:literal, $otel_ty:ty, $py_method:ident, $otel_method:ident) => {
        #[pyclass(module = "otel_python_rust", name = $pyname)]
        pub struct $name {
            pub inner: $otel_ty,
        }

        #[pymethods]
        impl $name {
            // `context` is accepted for API-shape parity with the real
            // `opentelemetry.metrics` instruments (which use it for
            // exemplar attribution) but otherwise unused: this SDK
            // doesn't implement exemplars, and accepting any object here
            // (rather than requiring our own `Context` type) means
            // passing the real `opentelemetry.context.Context` -- which
            // is what callers actually have -- just works.
            #[pyo3(signature = (amount, attributes=None, context=None))]
            fn $py_method(
                &self,
                amount: f64,
                attributes: Option<&Bound<PyAny>>,
                context: Option<&Bound<PyAny>>,
            ) -> PyResult<()> {
                let _ = context;
                let attrs = match attributes {
                    Some(a) => opt_dict_to_keyvalues(a)?,
                    None => Vec::new(),
                };
                self.inner.$otel_method(amount, &attrs);
                Ok(())
            }
        }
    };
}

sync_instrument!(Counter, "Counter", opentelemetry::metrics::Counter<f64>, add, add);
sync_instrument!(UpDownCounter, "UpDownCounter", opentelemetry::metrics::UpDownCounter<f64>, add, add);
sync_instrument!(Histogram, "Histogram", opentelemetry::metrics::Histogram<f64>, record, record);
// Python-facing method is `set` (matching the real `opentelemetry.metrics.Gauge.set`
// API), but the underlying opentelemetry-rust instrument's method is `record`.
sync_instrument!(Gauge, "Gauge", opentelemetry::metrics::Gauge<f64>, set, record);

/// Handle returned by `create_observable_*`. The real work (registering the
/// Python callbacks) already happened at creation time -- this object
/// exists only so the API shape matches `opentelemetry.metrics.
/// ObservableCounter` et al., which also return an opaque handle callers
/// normally just discard or hold a reference to (to keep it alive).
#[pyclass(module = "otel_python_rust", name = "ObservableInstrument")]
pub struct ObservableInstrument {}

/// Invokes each registered Python callback (no-arg, returning an iterable
/// of `Observation`) and forwards results into the SDK's `AsyncInstrument`.
/// Errors from a callback are printed (matching "log and skip" semantics
/// most OTel SDKs use for callback failures, rather than aborting the
/// whole collection cycle) and otherwise ignored.
fn run_callbacks(py: Python<'_>, callbacks: &[Py<PyAny>], instrument: &dyn AsyncInstrument<f64>) {
    for cb in callbacks {
        match cb.call0(py) {
            Ok(result) => {
                let bound = result.bind(py);
                if let Ok(iter) = bound.try_iter() {
                    for item in iter.flatten() {
                        if let Ok(obs) = item.extract::<PyRef<Observation>>() {
                            instrument.observe(obs.value, &obs.attributes);
                        }
                    }
                }
            }
            Err(e) => {
                e.print(py);
            }
        }
    }
}

fn collect_callbacks(callbacks: Option<&Bound<PyAny>>) -> PyResult<Vec<Py<PyAny>>> {
    let Some(callbacks) = callbacks else {
        return Ok(Vec::new());
    };
    if callbacks.is_none() {
        return Ok(Vec::new());
    }
    let list = callbacks
        .cast::<PyList>()
        .map_err(|_| pyo3::exceptions::PyTypeError::new_err("callbacks must be a list or None"))?;
    Ok(list.iter().map(|c| c.unbind()).collect())
}

#[pyclass(module = "otel_python_rust", name = "Meter")]
pub struct Meter {
    pub inner: opentelemetry::metrics::Meter,
}

#[pymethods]
impl Meter {
    #[pyo3(signature = (name, unit=None, description=None))]
    fn create_counter(&self, name: String, unit: Option<String>, description: Option<String>) -> Counter {
        let mut b = self.inner.f64_counter(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        Counter { inner: b.build() }
    }

    #[pyo3(signature = (name, unit=None, description=None))]
    fn create_up_down_counter(
        &self,
        name: String,
        unit: Option<String>,
        description: Option<String>,
    ) -> UpDownCounter {
        let mut b = self.inner.f64_up_down_counter(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        UpDownCounter { inner: b.build() }
    }

    #[pyo3(signature = (name, unit=None, description=None, explicit_bucket_boundaries_advisory=None))]
    fn create_histogram(
        &self,
        name: String,
        unit: Option<String>,
        description: Option<String>,
        explicit_bucket_boundaries_advisory: Option<&Bound<PyAny>>,
    ) -> PyResult<Histogram> {
        let _ = explicit_bucket_boundaries_advisory;
        let mut b = self.inner.f64_histogram(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        Ok(Histogram { inner: b.build() })
    }

    #[pyo3(signature = (name, unit=None, description=None))]
    fn create_gauge(&self, name: String, unit: Option<String>, description: Option<String>) -> Gauge {
        let mut b = self.inner.f64_gauge(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        Gauge { inner: b.build() }
    }

    #[pyo3(signature = (name, callbacks=None, unit=None, description=None))]
    fn create_observable_counter(
        &self,
        name: String,
        callbacks: Option<&Bound<PyAny>>,
        unit: Option<String>,
        description: Option<String>,
    ) -> PyResult<ObservableInstrument> {
        let cbs = collect_callbacks(callbacks)?;
        let mut b = self.inner.f64_observable_counter(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        b = b.with_callback(move |instrument| {
            Python::attach(|py| run_callbacks(py, &cbs, instrument));
        });
        let _ = b.build();
        Ok(ObservableInstrument {})
    }

    #[pyo3(signature = (name, callbacks=None, unit=None, description=None))]
    fn create_observable_up_down_counter(
        &self,
        name: String,
        callbacks: Option<&Bound<PyAny>>,
        unit: Option<String>,
        description: Option<String>,
    ) -> PyResult<ObservableInstrument> {
        let cbs = collect_callbacks(callbacks)?;
        let mut b = self.inner.f64_observable_up_down_counter(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        b = b.with_callback(move |instrument| {
            Python::attach(|py| run_callbacks(py, &cbs, instrument));
        });
        let _ = b.build();
        Ok(ObservableInstrument {})
    }

    #[pyo3(signature = (name, callbacks=None, unit=None, description=None))]
    fn create_observable_gauge(
        &self,
        name: String,
        callbacks: Option<&Bound<PyAny>>,
        unit: Option<String>,
        description: Option<String>,
    ) -> PyResult<ObservableInstrument> {
        let cbs = collect_callbacks(callbacks)?;
        let mut b = self.inner.f64_observable_gauge(name);
        if let Some(u) = unit {
            b = b.with_unit(u);
        }
        if let Some(d) = description {
            b = b.with_description(d);
        }
        b = b.with_callback(move |instrument| {
            Python::attach(|py| run_callbacks(py, &cbs, instrument));
        });
        let _ = b.build();
        Ok(ObservableInstrument {})
    }
}

#[pyclass(module = "otel_python_rust", name = "MeterProvider")]
pub struct MeterProvider {
    pub inner: Option<SdkMeterProvider>,
}

#[pymethods]
impl MeterProvider {
    #[pyo3(signature = (name, version=None, schema_url=None, attributes=None))]
    fn get_meter(
        &self,
        name: String,
        version: Option<String>,
        schema_url: Option<String>,
        attributes: Option<&Bound<PyDict>>,
    ) -> PyResult<Meter> {
        let Some(provider) = &self.inner else {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "MeterProvider is not configured",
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
            builder = builder.with_attributes(dict_to_keyvalues(a)?);
        }
        Ok(Meter {
            inner: provider.meter_with_scope(builder.build()),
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
