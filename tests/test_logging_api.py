# SPDX-License-Identifier: Apache-2.0

"""
Comprehensive tests for the otel_python_rust logging API surface, mirroring the
opentelemetry-api Python spec at:
https://opentelemetry-python.readthedocs.io/en/latest/api/logs.html

Ported from honeycomb-pycpp's tests/test_logging_api.py. Severity numbers
use `opentelemetry._logs.SeverityNumber` (the real API's own enum) rather
than a second copy of it -- see the note in src/logs.rs for why this
crate doesn't define its own `SeverityNumber` Python class the way
honeycomb-pycpp's C++ wrapper does. One test per method / per optional
parameter where applicable.
"""

import time
import pytest
import otel_python_rust
from opentelemetry._logs import SeverityNumber


# ---------------------------------------------------------------------------
# Fixtures
# ---------------------------------------------------------------------------

@pytest.fixture(scope="module")
def provider():
    p = otel_python_rust.SDK("./tests/testdata/otel.yaml").logger_provider
    yield p
    p.shutdown()


@pytest.fixture(scope="module")
def logger(provider):
    return provider.get_logger("test-logger")


# ===========================================================================
# LoggerProvider
# ===========================================================================

class TestLoggerProvider:
    def test_init(self):
        p = otel_python_rust.SDK("./tests/testdata/otel.yaml").logger_provider
        p.shutdown()

    def test_get_logger_name_only(self, provider):
        lg = provider.get_logger("my-lib")
        assert lg is not None

    def test_get_logger_with_version(self, provider):
        lg = provider.get_logger("my-lib", version="1.2.3")
        assert lg is not None

    def test_get_logger_with_schema_url(self, provider):
        lg = provider.get_logger("my-lib", schema_url="https://example.com/schema/1.0.0")
        assert lg is not None

    def test_get_logger_with_attributes(self, provider):
        lg = provider.get_logger("my-lib", attributes={"key": "value"})
        assert lg is not None

    def test_get_logger_with_all_optional_params(self, provider):
        lg = provider.get_logger(
            "my-lib",
            version="2.0.0",
            schema_url="https://example.com/schema",
            attributes={"foo": "bar"},
        )
        assert lg is not None

    def test_shutdown(self):
        p = otel_python_rust.SDK("./tests/testdata/otel.yaml").logger_provider
        p.shutdown()


# ===========================================================================
# LogRecord
# ===========================================================================

class TestLogRecord:
    def test_default_constructor(self):
        r = otel_python_rust.LogRecord()
        assert r is not None

    def test_with_timestamp(self):
        ts = time.time_ns()
        r = otel_python_rust.LogRecord(timestamp=ts)
        assert r.timestamp == ts

    def test_with_observed_timestamp(self):
        ts = time.time_ns()
        r = otel_python_rust.LogRecord(observed_timestamp=ts)
        assert r.observed_timestamp == ts

    def test_with_severity_number(self):
        r = otel_python_rust.LogRecord(severity_number=SeverityNumber.INFO)
        assert r.severity_number == SeverityNumber.INFO

    def test_with_severity_text(self):
        r = otel_python_rust.LogRecord(severity_text="INFO")
        assert r.severity_text == "INFO"

    def test_with_body_str(self):
        r = otel_python_rust.LogRecord(body="something happened")
        assert r.body == "something happened"

    def test_with_body_int(self):
        r = otel_python_rust.LogRecord(body=42)
        assert r.body == 42

    def test_with_body_float(self):
        r = otel_python_rust.LogRecord(body=3.14)
        assert r.body == 3.14

    def test_with_body_bool(self):
        r = otel_python_rust.LogRecord(body=True)
        assert r.body is True

    def test_with_attributes_str(self):
        r = otel_python_rust.LogRecord(attributes={"key": "value"})
        assert r.attributes["key"] == "value"

    def test_with_attributes_int(self):
        r = otel_python_rust.LogRecord(attributes={"count": 5})
        assert r.attributes["count"] == 5

    def test_with_attributes_bool(self):
        r = otel_python_rust.LogRecord(attributes={"flag": True})
        assert r.attributes["flag"] is True

    def test_with_attributes_float(self):
        r = otel_python_rust.LogRecord(attributes={"ratio": 0.5})
        assert r.attributes["ratio"] == 0.5

    def test_with_multiple_attributes(self):
        r = otel_python_rust.LogRecord(attributes={"a": "1", "b": 2, "c": True})
        assert r.attributes["a"] == "1"
        assert r.attributes["b"] == 2
        assert r.attributes["c"] is True

    def test_with_event_name(self):
        r = otel_python_rust.LogRecord(event_name="user.login")
        assert r.event_name == "user.login"

    def test_with_exception(self):
        try:
            raise ValueError("something went wrong")
        except ValueError as e:
            r = otel_python_rust.LogRecord(exception=e)
            assert r.exception is e

    def test_with_all_params(self):
        ts = time.time_ns()
        r = otel_python_rust.LogRecord(
            timestamp=ts,
            severity_number=SeverityNumber.ERROR,
            severity_text="ERROR",
            body="database connection failed",
            attributes={"db.system": "postgresql"},
            event_name="db.error",
        )
        assert r.timestamp == ts
        assert r.severity_number == SeverityNumber.ERROR
        assert r.severity_text == "ERROR"
        assert r.body == "database connection failed"


# ===========================================================================
# Logger — emit via LogRecord
# ===========================================================================

class TestLoggerEmitRecord:
    def test_emit_empty_record(self, logger):
        r = otel_python_rust.LogRecord()
        logger.emit(r)

    def test_emit_with_severity_info(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.INFO,
            body="info message",
        )
        logger.emit(r)

    def test_emit_with_severity_warn(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.WARN,
            body="warn message",
        )
        logger.emit(r)

    def test_emit_with_severity_error(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.ERROR,
            body="error message",
        )
        logger.emit(r)

    def test_emit_with_severity_debug(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.DEBUG,
            body="debug message",
        )
        logger.emit(r)

    def test_emit_with_severity_fatal(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.FATAL,
            body="fatal message",
        )
        logger.emit(r)

    def test_emit_with_attributes(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.INFO,
            body="user logged in",
            attributes={"user.id": "abc123", "user.role": "admin"},
        )
        logger.emit(r)

    def test_emit_with_timestamp(self, logger):
        r = otel_python_rust.LogRecord(
            timestamp=time.time_ns(),
            severity_number=SeverityNumber.INFO,
            body="timed message",
        )
        logger.emit(r)

    def test_emit_with_event_name(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.INFO,
            body="user action",
            event_name="user.action",
        )
        logger.emit(r)

    def test_emit_with_exception(self, logger):
        try:
            raise RuntimeError("db connection refused")
        except RuntimeError as e:
            r = otel_python_rust.LogRecord(
                severity_number=SeverityNumber.ERROR,
                body="database error",
                exception=e,
            )
            logger.emit(r)

    def test_emit_with_severity_text(self, logger):
        r = otel_python_rust.LogRecord(
            severity_number=SeverityNumber.WARN,
            severity_text="WARN",
            body="low disk space",
        )
        logger.emit(r)


# ===========================================================================
# Logger — emit via keyword arguments
# ===========================================================================

class TestLoggerEmitKeywords:
    def test_emit_body_only(self, logger):
        logger.emit(body="simple log message")

    def test_emit_severity_info(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            body="info message",
        )

    def test_emit_severity_warn(self, logger):
        logger.emit(
            severity_number=SeverityNumber.WARN,
            body="warn message",
        )

    def test_emit_severity_error(self, logger):
        logger.emit(
            severity_number=SeverityNumber.ERROR,
            body="error message",
        )

    def test_emit_with_severity_text(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            severity_text="INFO",
            body="message with severity text",
        )

    def test_emit_with_timestamp(self, logger):
        logger.emit(
            timestamp=time.time_ns(),
            severity_number=SeverityNumber.INFO,
            body="timed message",
        )

    def test_emit_with_observed_timestamp(self, logger):
        logger.emit(
            observed_timestamp=time.time_ns(),
            severity_number=SeverityNumber.INFO,
            body="observed timed message",
        )

    def test_emit_with_str_attributes(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            body="attributed message",
            attributes={"service.name": "my-service", "env": "production"},
        )

    def test_emit_with_int_attributes(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            body="attributed message",
            attributes={"http.status_code": 500},
        )

    def test_emit_with_bool_attributes(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            body="attributed message",
            attributes={"cache.hit": False},
        )

    def test_emit_with_event_name(self, logger):
        logger.emit(
            severity_number=SeverityNumber.INFO,
            body="user signed up",
            event_name="user.signup",
        )

    def test_emit_with_exception(self, logger):
        try:
            raise ValueError("invalid input")
        except ValueError as e:
            logger.emit(
                severity_number=SeverityNumber.ERROR,
                body="validation error",
                exception=e,
            )

    def test_emit_with_all_params(self, logger):
        ts = time.time_ns()
        logger.emit(
            timestamp=ts,
            observed_timestamp=ts,
            severity_number=SeverityNumber.ERROR,
            severity_text="ERROR",
            body="complete log record",
            attributes={"service.name": "my-service", "http.status_code": 500},
            event_name="http.error",
        )
