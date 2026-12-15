use core::packing::ports::analyzer::{CodeSkeletonPort, SkeletonSink};

use super::brace_dialect::write_brace_skeleton;
use super::indent_dialect::write_python_skeleton;
use super::lexer_fsm::LanguageKind;

/// Потоковый zero-alloc экстрактор сигнатур кода для `PackContentMode::SignaturesOnly`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodeSkeletonizer;

impl CodeSkeletonizer {
    #[inline]
    pub const fn new() -> Self {
        Self
    }

    #[inline]
    pub fn extract_to_string(&self, rel_path: &str, raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        self.write_skeleton(rel_path, raw, &mut out);
        out
    }
}

impl CodeSkeletonPort for CodeSkeletonizer {
    #[inline]
    fn write_skeleton<S: SkeletonSink>(&self, rel_path: &str, raw: &str, sink: &mut S) {
        if raw.is_empty() {
            return;
        }
        match LanguageKind::from_path(rel_path) {
            LanguageKind::Passthrough => sink.push_str(raw),
            LanguageKind::Python => write_python_skeleton(raw, sink),
            brace_lang => write_brace_skeleton(raw, brace_lang, sink),
        }
    }
}
