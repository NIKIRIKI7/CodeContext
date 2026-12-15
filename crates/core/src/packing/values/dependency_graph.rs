//! Иммутабельные Value Objects графа зависимостей между файлами проекта.

use serde::{Deserialize, Serialize};

/// Компактный идентификатор файла (индекс в отсортированном `Project::entries()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FileId(pub u32);

impl FileId {
    #[inline]
    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }

    #[inline]
    pub fn from_usize(idx: usize) -> Option<Self> {
        u32::try_from(idx).ok().map(Self)
    }
}

/// Тип обнаруженной связи между двумя файлами.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DependencyEdgeKind {
    Import,
    ModuleDecl,
    SymbolReference,
}

/// Направленное ребро зависимости `from -> to` (`from` зависит от `to`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DependencyEdge {
    pub from: FileId,
    pub to: FileId,
    pub kind: DependencyEdgeKind,
}

impl DependencyEdge {
    #[inline]
    pub const fn new(from: FileId, to: FileId, kind: DependencyEdgeKind) -> Self {
        Self { from, to, kind }
    }
}

/// Компактный ориентированный граф зависимостей на индексах `FileId`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyGraph {
    file_count: usize,
    outgoing: Vec<Vec<FileId>>,
    incoming: Vec<Vec<FileId>>,
}

impl DependencyGraph {
    /// Строит детерминированный граф без самопетель и дублирующихся рёбер.
    pub fn from_edges(file_count: usize, edges: &[DependencyEdge]) -> Self {
        let mut outgoing = vec![Vec::new(); file_count];
        let mut incoming = vec![Vec::new(); file_count];

        for &edge in edges {
            let from_idx = edge.from.as_usize();
            let to_idx = edge.to.as_usize();
            if from_idx >= file_count || to_idx >= file_count || from_idx == to_idx {
                continue;
            }
            if let Some(list) = outgoing.get_mut(from_idx) {
                list.push(edge.to);
            }
            if let Some(list) = incoming.get_mut(to_idx) {
                list.push(edge.from);
            }
        }

        for list in &mut outgoing {
            list.sort_unstable();
            list.dedup();
        }
        for list in &mut incoming {
            list.sort_unstable();
            list.dedup();
        }

        Self { file_count, outgoing, incoming }
    }

    #[inline]
    pub const fn file_count(&self) -> usize {
        self.file_count
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.file_count == 0
    }

    #[inline]
    pub fn outgoing(&self, id: FileId) -> &[FileId] {
        self.outgoing.get(id.as_usize()).map_or(&[], Vec::as_slice)
    }

    #[inline]
    pub fn incoming(&self, id: FileId) -> &[FileId] {
        self.incoming.get(id.as_usize()).map_or(&[], Vec::as_slice)
    }

    #[inline]
    pub fn edge_count(&self) -> usize {
        self.outgoing.iter().map(Vec::len).sum()
    }
}

/// Результат вычисления BFS-замыкания автозависимостей.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyClosureReport {
    /// Пары `(id_файла, минимальная_глубина >= 1)`, подтянутые по графу.
    pub added: Vec<(FileId, u8)>,
    /// Количество кандидатов, отброшенных из-за превышения `max_added_files`.
    pub skipped_due_to_limit: usize,
}

impl DependencyClosureReport {
    #[inline]
    pub const fn added_count(&self) -> usize {
        self.added.len()
    }

    #[inline]
    pub const fn is_limit_reached(&self) -> bool {
        self.skipped_due_to_limit > 0
    }
}
