use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestSelectionStrategy {
    #[default]
    ReplaceSelection,
    AddToSelection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestMatchKind {
    ExactPath,
    CaseInsensitivePath,
    DirectoryExpansion,
    UniqueSuffix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedRequestItem {
    pub raw_query: String,
    pub rel_path: String,
    pub match_kind: RequestMatchKind,
}

impl ResolvedRequestItem {
    #[inline]
    pub const fn new(raw_query: String, rel_path: String, match_kind: RequestMatchKind) -> Self {
        Self { raw_query, rel_path, match_kind }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbiguousRequestItem {
    pub raw_query: String,
    pub candidates: Vec<String>,
}

impl AmbiguousRequestItem {
    #[inline]
    pub const fn new(raw_query: String, candidates: Vec<String>) -> Self {
        Self { raw_query, candidates }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedRequestItem {
    pub raw_query: String,
    pub reason: String,
}

impl BlockedRequestItem {
    #[inline]
    pub const fn new(raw_query: String, reason: String) -> Self {
        Self { raw_query, reason }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextRequestResolution {
    pub matched: Vec<ResolvedRequestItem>,
    pub ambiguous: Vec<AmbiguousRequestItem>,
    pub not_found: Vec<String>,
    pub blocked_secrets: Vec<BlockedRequestItem>,
    pub blocked_sandbox: Vec<BlockedRequestItem>,
    pub skipped_non_packable: Vec<String>,
}

impl ContextRequestResolution {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.matched.is_empty()
            && self.ambiguous.is_empty()
            && self.not_found.is_empty()
            && self.blocked_secrets.is_empty()
            && self.blocked_sandbox.is_empty()
            && self.skipped_non_packable.is_empty()
    }

    #[inline]
    pub fn matched_count(&self) -> usize {
        self.matched.len()
    }

    #[inline]
    pub fn total_blocked_count(&self) -> usize {
        self.blocked_secrets.len() + self.blocked_sandbox.len()
    }

    #[inline]
    pub fn total_issues_count(&self) -> usize {
        self.ambiguous.len()
            + self.not_found.len()
            + self.blocked_secrets.len()
            + self.blocked_sandbox.len()
            + self.skipped_non_packable.len()
    }

    #[inline]
    pub fn matched_rel_paths(&self) -> Vec<&str> {
        self.matched.iter().map(|item| item.rel_path.as_str()).collect()
    }
}
