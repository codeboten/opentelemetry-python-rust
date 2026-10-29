//! Env var substitution (the declarative-config spec's `${VAR}` / `${VAR:-
//! default}` syntax) and the `service`/`host`/`process`/`container`
//! resource detectors referenced by `resource.detection/development.
//! detectors` in the YAML config. opentelemetry-rust's SDK crate only
//! ships the `OTEL_RESOURCE_ATTRIBUTES` env-var detector (`resource::
//! EnvResourceDetector`); these four are specific to the declarative
//! config spec and have no upstream equivalent, so they're hand-rolled
//! here the same way the C++ SDK's `WITH_YAML_CONFIGURATION` build
//! implements them itself.

use opentelemetry::{Array, KeyValue, StringValue};

/// Substitutes `${VAR}` (-> env var or empty) and `${VAR:-default}` (->
/// env var or `default`) throughout `input`. Operates on the raw document
/// text, matching the declarative-config spec's own substitution model
/// (which is defined over the file's bytes, not specific fields).
pub fn substitute_env_vars(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            if let Some(rel_end) = input[i + 2..].find('}') {
                let inner = &input[i + 2..i + 2 + rel_end];
                let (name, default) = match inner.split_once(":-") {
                    Some((n, d)) => (n, Some(d)),
                    None => (inner, None),
                };
                match std::env::var(name) {
                    Ok(v) => out.extend_from_slice(v.as_bytes()),
                    Err(_) => out.extend_from_slice(default.unwrap_or("").as_bytes()),
                }
                i = i + 2 + rel_end + 1;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Parses `OTEL_RESOURCE_ATTRIBUTES`-style `key=value,key2=value2` text
/// (used for both `resource.attributes_list` and the OTLP exporters'
/// `headers_list`) into pairs, trimming surrounding whitespace.
pub fn parse_key_value_list(s: &str) -> Vec<(String, String)> {
    s.split(',')
        .filter_map(|pair| {
            let pair = pair.trim();
            if pair.is_empty() {
                return None;
            }
            pair.split_once('=')
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

pub fn detect_service(attrs: &mut Vec<KeyValue>) {
    let name = std::env::var("OTEL_SERVICE_NAME").unwrap_or_else(|_| "unknown_service:rust".to_string());
    attrs.push(KeyValue::new("service.name", name));
    attrs.push(KeyValue::new(
        "service.instance.id",
        uuid::Uuid::new_v4().to_string(),
    ));
}

pub fn detect_host(attrs: &mut Vec<KeyValue>) {
    if let Ok(name) = hostname::get().map(|h| h.to_string_lossy().into_owned()) {
        attrs.push(KeyValue::new("host.name", name));
    }
}

pub fn detect_process(attrs: &mut Vec<KeyValue>) {
    attrs.push(KeyValue::new("process.pid", std::process::id() as i64));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(name) = exe.file_name().and_then(|n| n.to_str()) {
            attrs.push(KeyValue::new("process.executable.name", name.to_string()));
        }
        attrs.push(KeyValue::new(
            "process.executable.path",
            exe.to_string_lossy().into_owned(),
        ));
    }
    let args: Vec<StringValue> = std::env::args().skip(1).map(StringValue::from).collect();
    if !args.is_empty() {
        attrs.push(KeyValue::new(
            "process.command_args",
            opentelemetry::Value::Array(Array::String(args)),
        ));
    }
    attrs.push(KeyValue::new("process.runtime.name", "rust"));
}

/// Best-effort container id from cgroup info; a no-op outside Linux
/// containers (e.g. on a developer's Mac, or bare-metal Linux), matching
/// how little value the C++ `container:` detector adds outside real
/// container runtimes.
pub fn detect_container(attrs: &mut Vec<KeyValue>) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(contents) = std::fs::read_to_string("/proc/self/cgroup") {
            for line in contents.lines() {
                if let Some(id) = line.rsplit('/').next() {
                    if id.len() >= 64 && id.chars().all(|c| c.is_ascii_hexdigit()) {
                        attrs.push(KeyValue::new("container.id", id.to_string()));
                        return;
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = attrs;
    }
}
