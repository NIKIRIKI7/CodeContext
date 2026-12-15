//! Доменные порты потокового извлечения сигнатур и графа зависимостей кода.

use crate::packing::values::dependency_graph::DependencyGraph;

/// Потоковый приёмник символов для zero-reallocation записи скелета кода.
pub trait SkeletonSink {
    fn push_str(&mut self, s: &str);
    fn push_char(&mut self, ch: char);
}

impl SkeletonSink for String {
    #[inline]
    fn push_str(&mut self, s: &str) {
        Self::push_str(self, s);
    }

    #[inline]
    fn push_char(&mut self, ch: char) {
        self.push(ch);
    }
}

/// Доменный порт потокового экстрактора сигнатур кода (`SignaturesOnly`).
///
/// Инвариант реализации: суммарное число записанных байт никогда не должно
/// превышать `raw.len()`, чтобы сохранялась гарантия единой предвыделенной аллокации.
pub trait CodeSkeletonPort: Send + Sync {
    fn write_skeleton<S: SkeletonSink>(&self, rel_path: &str, raw: &str, sink: &mut S);
}

/// Реализация-заглушка по умолчанию: передаёт исходный текст без изменений.
#[derive(Debug, Default, Clone, Copy)]
pub struct PassthroughSkeletonizer;

impl CodeSkeletonPort for PassthroughSkeletonizer {
    #[inline]
    fn write_skeleton<S: SkeletonSink>(&self, _rel_path: &str, raw: &str, sink: &mut S) {
        sink.push_str(raw);
    }
}

/// Доменный порт построения ориентированного графа зависимостей между файлами проекта.
pub trait DependencyGraphPort: Send + Sync {
    /// Строит `DependencyGraph`, где `FileId(i)` соответствует `indexed_paths[i]`.
    fn build_dependency_graph(
        &self,
        indexed_paths: &[&str],
        hydrated_files: &[(String, String)],
    ) -> DependencyGraph;
}

/// Реализация-заглушка по умолчанию: возвращает пустой граф без рёбер.
#[derive(Debug, Default, Clone, Copy)]
pub struct EmptyDependencyGraphBuilder;

impl DependencyGraphPort for EmptyDependencyGraphBuilder {
    #[inline]
    fn build_dependency_graph(
        &self,
        indexed_paths: &[&str],
        _hydrated_files: &[(String, String)],
    ) -> DependencyGraph {
        DependencyGraph::from_edges(indexed_paths.len(), &[])
    }
}
