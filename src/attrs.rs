//! Python value <-> opentelemetry-rust value conversions.
//!
//! Span/resource/metric attributes only ever need `Value` (bool/i64/f64/
//! string/homogeneous array), matching `opentelemetry.trace.types.
//! AttributeValue`. Log bodies/attributes use the richer `AnyValue` (adds
//! nested maps/lists), matching the log data model's `AnyValue`.

use opentelemetry::logs::AnyValue;
use opentelemetry::{Array, Key, KeyValue, StringValue, Value};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

pub fn py_to_value(val: &Bound<PyAny>) -> PyResult<Value> {
    if let Ok(b) = val.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if let Ok(i) = val.cast::<PyInt>() {
        return Ok(Value::I64(i.extract::<i64>()?));
    }
    if let Ok(f) = val.cast::<PyFloat>() {
        return Ok(Value::F64(f.extract::<f64>()?));
    }
    if let Ok(s) = val.cast::<PyString>() {
        return Ok(Value::String(StringValue::from(s.extract::<String>()?)));
    }
    if val.cast::<PyList>().is_ok() || val.cast::<PyTuple>().is_ok() {
        return py_sequence_to_value(val);
    }
    Err(PyTypeError::new_err(
        "attribute value must be str, bool, int, float, or a homogeneous sequence thereof",
    ))
}

fn py_sequence_to_value(val: &Bound<PyAny>) -> PyResult<Value> {
    let items: Vec<Bound<PyAny>> = val.try_iter()?.collect::<PyResult<_>>()?;
    let Some(first) = items.first() else {
        // Empty sequence: default to an empty string array, matching the
        // C++ wrapper's behavior of silently dropping an empty attribute.
        return Ok(Value::Array(Array::String(vec![])));
    };
    if first.cast::<PyBool>().is_ok() {
        let v: Vec<bool> = items
            .iter()
            .map(|i| i.extract::<bool>())
            .collect::<PyResult<_>>()?;
        Ok(Value::Array(Array::Bool(v)))
    } else if first.cast::<PyInt>().is_ok() {
        let v: Vec<i64> = items
            .iter()
            .map(|i| i.extract::<i64>())
            .collect::<PyResult<_>>()?;
        Ok(Value::Array(Array::I64(v)))
    } else if first.cast::<PyFloat>().is_ok() {
        let v: Vec<f64> = items
            .iter()
            .map(|i| i.extract::<f64>())
            .collect::<PyResult<_>>()?;
        Ok(Value::Array(Array::F64(v)))
    } else if first.cast::<PyString>().is_ok() {
        let v: Vec<StringValue> = items
            .iter()
            .map(|i| i.extract::<String>().map(StringValue::from))
            .collect::<PyResult<_>>()?;
        Ok(Value::Array(Array::String(v)))
    } else {
        Err(PyTypeError::new_err(
            "sequence elements must be str, bool, int, or float",
        ))
    }
}

pub fn py_to_keyvalue(key: &str, val: &Bound<PyAny>) -> PyResult<KeyValue> {
    Ok(KeyValue::new(key.to_string(), py_to_value(val)?))
}

pub fn dict_to_keyvalues(dict: &Bound<PyDict>) -> PyResult<Vec<KeyValue>> {
    let mut out = Vec::with_capacity(dict.len());
    for (k, v) in dict.iter() {
        let key: String = k.extract()?;
        out.push(py_to_keyvalue(&key, &v)?);
    }
    Ok(out)
}

/// Accepts `None` (-> empty), a `dict`, or anything else is a type error.
/// Mirrors the `attributes: Optional[dict] = None` shape used throughout
/// the Python-facing API.
pub fn opt_dict_to_keyvalues(val: &Bound<PyAny>) -> PyResult<Vec<KeyValue>> {
    if val.is_none() {
        return Ok(Vec::new());
    }
    let dict = val.cast::<PyDict>().map_err(|_| {
        PyTypeError::new_err("attributes must be a dict or None")
    })?;
    dict_to_keyvalues(dict)
}

pub fn py_to_any_value(val: &Bound<PyAny>) -> PyResult<AnyValue> {
    if val.is_none() {
        // AnyValue has no "null" variant; callers that care about
        // distinguishing unset vs. None should check before calling this.
        return Ok(AnyValue::String(StringValue::from("")));
    }
    if let Ok(b) = val.cast::<PyBool>() {
        return Ok(AnyValue::Boolean(b.is_true()));
    }
    if let Ok(i) = val.cast::<PyInt>() {
        return Ok(AnyValue::Int(i.extract::<i64>()?));
    }
    if let Ok(f) = val.cast::<PyFloat>() {
        return Ok(AnyValue::Double(f.extract::<f64>()?));
    }
    if let Ok(s) = val.cast::<PyString>() {
        return Ok(AnyValue::String(StringValue::from(s.extract::<String>()?)));
    }
    if let Ok(b) = val.cast::<pyo3::types::PyBytes>() {
        return Ok(AnyValue::Bytes(Box::new(b.as_bytes().to_vec())));
    }
    if let Ok(list) = val.cast::<PyList>() {
        let items: Vec<AnyValue> = list
            .iter()
            .map(|i| py_to_any_value(&i))
            .collect::<PyResult<_>>()?;
        return Ok(AnyValue::ListAny(Box::new(items)));
    }
    if let Ok(tuple) = val.cast::<PyTuple>() {
        let items: Vec<AnyValue> = tuple
            .iter()
            .map(|i| py_to_any_value(&i))
            .collect::<PyResult<_>>()?;
        return Ok(AnyValue::ListAny(Box::new(items)));
    }
    if let Ok(dict) = val.cast::<PyDict>() {
        let mut map = std::collections::HashMap::with_capacity(dict.len());
        for (k, v) in dict.iter() {
            let key: String = k.extract()?;
            map.insert(Key::from(key), py_to_any_value(&v)?);
        }
        return Ok(AnyValue::Map(Box::new(map)));
    }
    Err(PyTypeError::new_err(
        "log value must be str, bool, int, float, bytes, dict, or a list/tuple thereof",
    ))
}

pub fn dict_to_any_attrs(dict: &Bound<PyDict>) -> PyResult<Vec<(Key, AnyValue)>> {
    let mut out = Vec::with_capacity(dict.len());
    for (k, v) in dict.iter() {
        let key: String = k.extract()?;
        out.push((Key::from(key), py_to_any_value(&v)?));
    }
    Ok(out)
}

#[allow(dead_code)] // symmetry with opt_dict_to_keyvalues; not yet needed by any call site
pub fn opt_dict_to_any_attrs(val: &Bound<PyAny>) -> PyResult<Vec<(Key, AnyValue)>> {
    if val.is_none() {
        return Ok(Vec::new());
    }
    let dict = val
        .cast::<PyDict>()
        .map_err(|_| PyTypeError::new_err("attributes must be a dict or None"))?;
    dict_to_any_attrs(dict)
}
