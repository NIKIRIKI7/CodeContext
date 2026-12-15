//! Инфраструктурный адаптер высокоскоростного обхода ФС, анализа сигнатур, зависимостей и сборки буфера.

mod analysis;
mod content;
mod dependencies;
mod discovery;

pub use analysis::CodeSkeletonizer;
pub use dependencies::CodeDependencyAnalyzer;
pub use discovery::{
    CompiledFilterPlan, FolderWalkVerdict, IgnoreFileScanner, ScannedFile, ScannerError,
    is_valid_regex_pattern,
};
