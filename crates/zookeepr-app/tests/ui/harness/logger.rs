//! A stderr logger that remembers the renderer's adapter line (TEST-PLAN §1.2 rule 8).
//!
//! `gpui_renderer_wgpu` logs `Selected GPU adapter: "<name>" (<backend>)` at info level when it creates the
//! device; the device is cached per process, so the line appears once per test binary.

use std::sync::{LazyLock, Mutex};

static ADAPTER: Mutex<Option<String>> = Mutex::new(None);

struct HarnessLogger {
    level: log::LevelFilter,
}

static LOGGER: LazyLock<HarnessLogger> = LazyLock::new(|| HarnessLogger {
    level: match std::env::var("ZOOKEEPR_TEST_UI_LOG").as_deref() {
        Ok("trace") => log::LevelFilter::Trace,
        Ok("debug") => log::LevelFilter::Debug,
        Ok("info") => log::LevelFilter::Info,
        _ => log::LevelFilter::Warn,
    },
});

const ADAPTER_PREFIX: &str = "Selected GPU adapter: ";

impl log::Log for HarnessLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level
            || (metadata.level() <= log::Level::Info && metadata.target().starts_with("gpui_renderer_wgpu"))
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        if let Some(adapter) = message.strip_prefix(ADAPTER_PREFIX) {
            *ADAPTER.lock().unwrap_or_else(|e| e.into_inner()) = Some(adapter.to_string());
        }
        if record.level() <= self.level {
            eprintln!("[{} {}] {message}", record.level(), record.target());
        }
    }

    fn flush(&self) {}
}

/// Installs the logger once per process.
pub fn init() {
    if log::set_logger(&*LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

/// `"<adapter name>" (<backend>)` once a GPU renderer exists.
pub fn adapter() -> Option<String> {
    ADAPTER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether `adapter` contains every comma-separated term of `expected`, case-insensitively
/// (`ZOOKEEPR_TEST_UI_ADAPTER=llvmpipe,(vulkan)`).
pub fn adapter_matches(adapter: &str, expected: &str) -> bool {
    let adapter = adapter.to_lowercase();
    expected
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .all(|term| adapter.contains(&term.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::adapter_matches;

    #[test]
    fn harness_adapter_expectation_needs_every_term() {
        let lavapipe = "\"llvmpipe (LLVM 23.1.5, 256 bits)\" (Vulkan)";
        assert!(adapter_matches(lavapipe, "llvmpipe,(vulkan)"));
        assert!(!adapter_matches(lavapipe, "llvmpipe,(gl)"));
        assert!(adapter_matches("\"llvmpipe\" (Gl)", " LLVMPIPE , (gl) "));
    }
}
