# otel-python-rust

PyO3 bindings over [opentelemetry-rust](https://github.com/open-telemetry/opentelemetry-rust). The Rust-SDK counterpart to [honeycomb-pycpp](https://pypi.org/project/honeycomb-pycpp/)'s pybind11 wrapper over `opentelemetry-cpp` — same Python-facing API shape, different native SDK underneath. Ships as an OpenTelemetry [distro](https://opentelemetry.io/docs/concepts/distributions/) for drop-in use with auto-instrumentation.

This library is **experimental** and not yet published to PyPI.

## Installation

Build a wheel from source with [maturin](https://www.maturin.rs/):

```bash
pip install maturin
maturin build --release
pip install target/wheels/otel_python_rust-*.whl
```

Or install directly into the current virtualenv for local development:

```bash
maturin develop --release
```

The crate builds against PyO3's `abi3-py39` stable ABI, so a single wheel built on any CPython >= 3.9 installs on any later CPython 3.x — no per-minor-version rebuild needed. To cross-build a Linux (manylinux) wheel from macOS, use the official container image:

```bash
docker run --rm -v "$(pwd)":/io ghcr.io/pyo3/maturin build --release
```

## Configuration

The SDK is configured via a YAML file following a subset of the [OpenTelemetry Configuration File Format](https://opentelemetry.io/docs/specs/otel/configuration/file-configuration/) — see `src/yaml_config.rs` for exactly which keys are understood; anything outside that subset is ignored rather than rejected. A default config is embedded in the package (`python/otel_python_rust/distro/embedded/otel.yaml`) and used when no override is provided.

| Environment variable | Description |
|---|---|
| `OTEL_CONFIG_FILE` | Path to a custom configuration YAML. Overrides the embedded default. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | OTLP endpoint (default: `http://localhost:4318`) |
| `OTEL_EXPORTER_OTLP_HEADERS` | Headers to send with OTLP requests |
| `OTEL_RESOURCE_ATTRIBUTES` | Comma-separated resource attributes |
| `OTEL_SERVICE_NAME` | Service name (picked up by the embedded config's `service` resource detector) |
| `OTEL_METRIC_EXPORT_INTERVAL` / `OTEL_METRIC_EXPORT_TIMEOUT` | Periodic metric reader export interval/timeout, in ms |

## Usage

### As a distro (auto-instrumentation)

```bash
opentelemetry-instrument python app.py
```

The distro registers itself automatically via entry points (`otel_python_rust_distro` / `otel_python_rust_configurator`) — no code changes required.

### Tracing

```python
import otel_python_rust as otel

sdk = otel.SDK("path/to/otel.yaml")
tracer = sdk.tracer_provider.get_tracer("my-tracer")

with tracer.start_as_current_span("my-span") as span:
    span.set_attribute("key", "value")
    # ... do work ...

sdk.shutdown()
```

### Metrics

```python
import otel_python_rust as otel

sdk = otel.SDK("path/to/otel.yaml")
meter = sdk.meter_provider.get_meter("my-meter")

requests = meter.create_counter("requests", unit="1", description="request count")
requests.add(1, attributes={"route": "/widgets"})

sdk.shutdown()
```

`create_histogram`, `create_gauge`, `create_up_down_counter`, and the observable (`create_observable_*`) variants are also available, matching the shapes of their `opentelemetry.metrics` counterparts.

### Logs

```python
import otel_python_rust as otel
from opentelemetry._logs import SeverityNumber

sdk = otel.SDK("path/to/otel.yaml")
logger = sdk.logger_provider.get_logger("my-logger")

# Emit using keyword arguments
logger.emit(body="something happened", severity_number=SeverityNumber.INFO)

# Emit using a LogRecord object
record = otel.LogRecord()
record.body = "request failed"
record.severity_number = SeverityNumber.ERROR
record.attributes = {"user.id": "u-123", "http.status_code": 500}
logger.emit(record)

sdk.shutdown()
```

The `LoggerProvider` can also be used via bridges such that `opentelemetry-instrumentation-logging` works:

```python
import logging
from opentelemetry.instrumentation.logging.handler import LoggingHandler

handler = LoggingHandler(logger_provider=sdk.logger_provider)
logging.getLogger().addHandler(handler)

logging.getLogger("myapp").warning("watch out")
```

### Deploying alongside the standard OpenTelemetry Python distro

Both `otel-python-rust` and the standard `opentelemetry-distro` can be installed at the same time. When both are present, `opentelemetry-instrument` may pick up either one. Use `OTEL_PYTHON_DISTRO` and `OTEL_PYTHON_CONFIGURATOR` to explicitly select which runs.

```bash
pip install otel-python-rust opentelemetry-distro
```

To use this Rust distro:

```bash
OTEL_PYTHON_DISTRO=otel_python_rust_distro \
OTEL_PYTHON_CONFIGURATOR=otel_python_rust_configurator \
opentelemetry-instrument python app.py
```

To use the standard Python SDK distro:

```bash
OTEL_PYTHON_DISTRO=distro \
OTEL_PYTHON_CONFIGURATOR=configurator \
opentelemetry-instrument python app.py
```

If neither variable is set and both distros are installed, the one selected is non-deterministic — always set them explicitly in multi-distro environments.

## Current limitations

- **Only `otlp_http` and `console` exporters** are supported in the YAML config (no OTLP gRPC exporter wired up yet, despite the `tonic`/gRPC dependencies present for internal OTLP-over-gRPC plumbing).
- **`resource.attributes_list` only** — the list-of-maps form of `resource.attributes` that some other OTel declarative-config implementations accept is not supported; use the `key=value,key2=value2` string form.
- **No exemplar attribution** — metric instruments accept a `context` argument (for API-shape parity with `opentelemetry.metrics`) but ignore it; passing the real `opentelemetry.context.Context` works without raising, it just has no effect.
- **`explicit_bucket_boundaries_advisory`** on `create_histogram` is accepted but currently ignored.

## Building from source

Requirements: a recent stable Rust toolchain, Python >= 3.9.

```bash
git clone <this repo>
cd otel-python-rust
pip install maturin
maturin develop --release
```

Run the Python test suite (uses a local virtualenv with the dev build installed):

```bash
pip install pytest
pytest tests/
```

## License

Apache License 2.0
