use pyo3::prelude::*;

// Variant names match `opentelemetry.trace.StatusCode` (UNSET/OK/ERROR),
// not Rust naming conventions -- this enum is Python-API surface.
#[allow(non_camel_case_types)]
#[pyclass(module = "otel_python_rust", eq, eq_int, hash, frozen, from_py_object)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusCode {
    UNSET = 0,
    OK = 1,
    ERROR = 2,
}

#[pymethods]
impl StatusCode {
    // `eq_int` gives comparison against a bare int, but not a `.value`
    // property the way a real Python `Enum` has one -- add it to match.
    #[getter]
    fn value(&self) -> i32 {
        *self as i32
    }
}

impl StatusCode {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => StatusCode::OK,
            2 => StatusCode::ERROR,
            _ => StatusCode::UNSET,
        }
    }
}

/// Mirrors `opentelemetry.trace.status.Status`: `description` is only kept
/// when `status_code` is `ERROR`, matching the Python API's own validation.
#[pyclass(module = "otel_python_rust", from_py_object)]
#[derive(Clone)]
pub struct Status {
    #[pyo3(get)]
    pub status_code: StatusCode,
    description: Option<String>,
}

#[pymethods]
impl Status {
    #[new]
    #[pyo3(signature = (status_code, description=None))]
    pub fn new(status_code: StatusCode, description: Option<String>) -> Self {
        let description = if status_code == StatusCode::ERROR {
            description
        } else {
            None
        };
        Status {
            status_code,
            description,
        }
    }

    #[getter]
    fn description(&self) -> String {
        self.description.clone().unwrap_or_default()
    }

    #[getter]
    fn is_ok(&self) -> bool {
        self.status_code == StatusCode::OK
    }

    #[getter]
    fn is_unset(&self) -> bool {
        self.status_code == StatusCode::UNSET
    }
}

impl Status {
    pub fn to_otel(&self) -> opentelemetry::trace::Status {
        match self.status_code {
            StatusCode::UNSET => opentelemetry::trace::Status::Unset,
            StatusCode::OK => opentelemetry::trace::Status::Ok,
            StatusCode::ERROR => opentelemetry::trace::Status::Error {
                description: self.description.clone().unwrap_or_default().into(),
            },
        }
    }
}
