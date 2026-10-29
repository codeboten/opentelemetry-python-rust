# SPDX-License-Identifier: Apache-2.0

"""otel_python_rust: a PyO3 extension over opentelemetry-rust.

The Rust-SDK counterpart to honeycomb-pycpp's pybind11 wrapper over
opentelemetry-cpp -- same Python-facing API shape, different SDK
underneath. See ``_native`` (Rust) for the implementation; this module
only adds the bits that are easier to express in Python than to embed
as generated code in Rust (the ``start_as_current_span`` contextmanager
glue, see ``_span_cm`` below).
"""

import contextlib

from ._native import (  # noqa: F401
    Context,
    Counter,
    Gauge,
    Histogram,
    LogRecord,
    Logger,
    LoggerProvider,
    Meter,
    MeterProvider,
    ObservableInstrument,
    Observation,
    SDK,
    Span,
    SpanContext,
    SpanKind,
    Status,
    StatusCode,
    Tracer,
    TracerProvider,
    UpDownCounter,
)

__all__ = [
    "Context",
    "Counter",
    "Gauge",
    "Histogram",
    "LogRecord",
    "Logger",
    "LoggerProvider",
    "Meter",
    "MeterProvider",
    "ObservableInstrument",
    "Observation",
    "SDK",
    "Span",
    "SpanContext",
    "SpanKind",
    "Status",
    "StatusCode",
    "Tracer",
    "TracerProvider",
    "UpDownCounter",
]


@contextlib.contextmanager
def _span_cm(core):
    """Turns a lazy `_SpanContextManagerCore` into a real context manager.

    `Tracer.start_as_current_span(...)` needs its return value usable
    both as `with tracer.start_as_current_span("x") as span:` and as a
    decorator (`@tracer.start_as_current_span("x")`). A plain generator
    wrapped in `contextlib.contextmanager` gets both for free (the
    decorator behavior comes from `contextlib._GeneratorContextManager`
    itself); `core._clone()` is what lets the *same* returned object be
    reused across repeated calls when used as a decorator, since each
    call needs its own fresh span rather than reusing one that already
    ended. Mirrors bindings.cpp's `_span_cm_fn`, which does the same
    thing against the C++ wrapper's `SpanContextManager`.
    """
    with core._clone() as span:
        yield span


from . import distro  # noqa: E402,F401
