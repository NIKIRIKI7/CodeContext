use std::collections::HashSet;

use crate::packing::aggregates::file_entry::FileEntry;
use crate::packing::aggregates::project::{Project, compare_paths_folders_first};
use crate::packing::services::secret_guard::SecretGuard;
use crate::packing::values::context_request::{
    AmbiguousRequestItem, BlockedRequestItem, ContextRequestResolution, RequestMatchKind,
    RequestSelectionStrategy, ResolvedRequestItem,
};
use crate::shared_kernel::fs::file_kind::{FileKind, starts_with_ignore_ascii_case};

const CODE_FENCE: &str = "\x60\x60\x60";

const CANONICAL_OPEN_MARKERS: &[&str] =
    &["=== REQUEST FILES ===", "=== REQUEST ===", "=== NEED FILES ===", "=== CONTEXT REQUEST ==="];

const CANONICAL_CLOSE_MARKERS: &[&str] =
    &["=== END REQUEST ===", "=== END REQUEST FILES ===", "=== END ==="];

const EXTENSIONLESS_FILENAMES: &[&str] = &[
    "justfile",
    "makefile",
    "gnumakefile",
    "dockerfile",
    "containerfile",
    "vagrantfile",
    "procfile",
    "gemfile",
    "rakefile",
    "brewfile",
    "podfile",
    "workspace",
    "build",
    "version",
    "license",
    "licence",
    "copying",
    "notice",
    "authors",
    "contributors",
    "codeowners",
    "readme",
    "changelog",
    "todo",
    "roadmap",
    "security",
];

pub type RequestPathExtractorFn = fn(&str) -> Vec<String>;

pub const DEFAULT_REQUEST_EXTRACTOR_CHAIN: &[RequestPathExtractorFn] = &[
    extract_canonical_request_blocks,
    extract_fenced_and_markdown_list_paths,
    extract_raw_path_tokens,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct ContextRequestResolver;

impl ContextRequestResolver {
    #[inline]
    pub fn extract_raw_paths(raw_response: &str) -> Vec<String> {
        Self::extract_raw_paths_with_chain(raw_response, DEFAULT_REQUEST_EXTRACTOR_CHAIN)
    }

    pub fn extract_raw_paths_with_chain(
        raw_response: &str,
        chain: &[RequestPathExtractorFn],
    ) -> Vec<String> {
        if raw_response.trim().is_empty() {
            return Vec::new();
        }
        if contains_canonical_request_header(raw_response) {
            return extract_canonical_request_blocks(raw_response);
        }
        for &extractor in chain {
            let extracted = extractor(raw_response);
            if !extracted.is_empty() {
                return extracted;
            }
        }
        Vec::new()
    }

    #[inline]
    pub fn resolve_for_project(project: &Project, raw_response: &str) -> ContextRequestResolution {
        Self::resolve_for_project_with_chain(project, raw_response, DEFAULT_REQUEST_EXTRACTOR_CHAIN)
    }

    pub fn resolve_for_project_with_chain(
        project: &Project,
        raw_response: &str,
        chain: &[RequestPathExtractorFn],
    ) -> ContextRequestResolution {
        let raw_candidates = Self::extract_raw_paths_with_chain(raw_response, chain);
        if raw_candidates.is_empty() {
            return ContextRequestResolution::default();
        }

        let root_folder_name = project.root().file_name().and_then(|n| n.to_str());
        let mut seen_normalized_queries: HashSet<String> =
            HashSet::with_capacity(raw_candidates.len());
        let mut acc = ResolutionAccumulator::with_capacity(raw_candidates.len());

        for raw_query in raw_candidates {
            let clean_query = match sanitize_and_validate_sandbox(&raw_query) {
                Ok(path) => path,
                Err(reason) => {
                    acc.record_sandbox_blocked(raw_query, reason);
                    continue;
                }
            };

            let effective_query =
                strip_project_root_prefix_if_helpful(&clean_query, root_folder_name, project);
            if effective_query.is_empty() {
                continue;
            }

            if !seen_normalized_queries.insert(effective_query.to_ascii_lowercase()) {
                continue;
            }

            if let Some(secret_reason) = SecretGuard::inspect_path(&effective_query)
                && !project.preset().is_secret_explicitly_allowed(&effective_query)
            {
                acc.record_secret_blocked(
                    effective_query,
                    raw_query,
                    secret_reason.as_str().to_owned(),
                );
                continue;
            }

            acc.resolve_single_query(project, &raw_query, &effective_query);
        }

        acc.resolution
    }

    pub fn apply_resolution_to_project(
        project: &mut Project,
        resolution: &ContextRequestResolution,
        strategy: RequestSelectionStrategy,
        resolved_ambiguous_choices: &[String],
    ) -> usize {
        let mut target_paths: Vec<&str> =
            Vec::with_capacity(resolution.matched.len() + resolved_ambiguous_choices.len());
        for item in &resolution.matched {
            target_paths.push(item.rel_path.as_str());
        }
        for chosen in resolved_ambiguous_choices {
            if !chosen.is_empty() && !target_paths.contains(&chosen.as_str()) {
                target_paths.push(chosen.as_str());
            }
        }

        if target_paths.is_empty() {
            return 0;
        }

        if strategy == RequestSelectionStrategy::ReplaceSelection {
            project.set_directory_selected("", false);
        }

        let mut selected_ok = 0_usize;
        for rel_path in target_paths {
            let already_selected = project
                .entries()
                .binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), rel_path))
                .ok()
                .and_then(|idx| project.entries().get(idx))
                .is_some_and(|e| e.is_selected);

            if already_selected || project.set_file_selected(rel_path, true) {
                selected_ok += 1;
            }
        }
        selected_ok
    }
}

#[derive(Default)]
struct ResolutionAccumulator {
    resolution: ContextRequestResolution,
    seen_matched_paths: HashSet<String>,
    seen_blocked_sandbox: HashSet<String>,
    seen_blocked_secrets: HashSet<String>,
    seen_not_found: HashSet<String>,
    seen_skipped: HashSet<String>,
    seen_ambiguous: HashSet<String>,
}

impl ResolutionAccumulator {
    fn with_capacity(cap: usize) -> Self {
        Self {
            resolution: ContextRequestResolution::default(),
            seen_matched_paths: HashSet::with_capacity(cap),
            seen_blocked_sandbox: HashSet::new(),
            seen_blocked_secrets: HashSet::new(),
            seen_not_found: HashSet::new(),
            seen_skipped: HashSet::new(),
            seen_ambiguous: HashSet::new(),
        }
    }

    fn record_sandbox_blocked(&mut self, raw_query: String, reason: &'static str) {
        if self.seen_blocked_sandbox.insert(raw_query.clone()) {
            self.resolution
                .blocked_sandbox
                .push(BlockedRequestItem::new(raw_query, reason.to_owned()));
        }
    }

    fn record_secret_blocked(&mut self, key: String, raw_query: String, reason: String) {
        if self.seen_blocked_secrets.insert(key) {
            self.resolution.blocked_secrets.push(BlockedRequestItem::new(raw_query, reason));
        }
    }

    fn record_entry_match(
        &mut self,
        project: &Project,
        raw_query: &str,
        entry: &FileEntry,
        match_kind: RequestMatchKind,
    ) {
        let is_allowed_secret =
            project.preset().is_secret_explicitly_allowed(entry.rel_path.as_str());
        if entry.kind == FileKind::Secret && !is_allowed_secret {
            let reason = entry.lock_reason.clone().unwrap_or_else(|| "SecretGuard".to_owned());
            self.record_secret_blocked(entry.rel_path.clone(), raw_query.to_owned(), reason);
            return;
        }

        if !entry.can_select(is_allowed_secret) {
            if self.seen_skipped.insert(entry.rel_path.clone()) {
                self.resolution.skipped_non_packable.push(entry.rel_path.clone());
            }
            return;
        }

        if self.seen_matched_paths.insert(entry.rel_path.clone()) {
            self.resolution.matched.push(ResolvedRequestItem::new(
                raw_query.to_owned(),
                entry.rel_path.clone(),
                match_kind,
            ));
        }
    }

    fn resolve_single_query(&mut self, project: &Project, raw_query: &str, effective_query: &str) {
        let entries = project.entries();
        let trimmed_dir = effective_query.trim_end_matches('/');

        if let Ok(idx) = entries
            .binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), trimmed_dir))
            && let Some(entry) = entries.get(idx)
        {
            self.record_entry_match(project, raw_query, entry, RequestMatchKind::ExactPath);
            return;
        }

        if let Some(entry) = entries.iter().find(|e| e.rel_path.eq_ignore_ascii_case(trimmed_dir)) {
            self.record_entry_match(
                project,
                raw_query,
                entry,
                RequestMatchKind::CaseInsensitivePath,
            );
            return;
        }

        if self.try_resolve_directory_query(project, raw_query, trimmed_dir) {
            return;
        }

        self.resolve_suffix_query(project, raw_query, trimmed_dir);
    }

    fn try_resolve_directory_query(
        &mut self,
        project: &Project,
        raw_query: &str,
        trimmed_dir: &str,
    ) -> bool {
        let dir_matches: Vec<&FileEntry> = project
            .entries()
            .iter()
            .filter(|e| {
                starts_with_ignore_ascii_case(&e.rel_path, trimmed_dir)
                    && e.rel_path.as_bytes().get(trimmed_dir.len()).copied() == Some(b'/')
            })
            .collect();
        if dir_matches.is_empty() {
            return false;
        }

        let mut added_selectable = 0_usize;
        let mut blocked_secret_inside: Option<&FileEntry> = None;
        for entry in dir_matches {
            let is_allowed_secret =
                project.preset().is_secret_explicitly_allowed(entry.rel_path.as_str());
            if entry.can_select(is_allowed_secret) {
                if self.seen_matched_paths.insert(entry.rel_path.clone()) {
                    self.resolution.matched.push(ResolvedRequestItem::new(
                        raw_query.to_owned(),
                        entry.rel_path.clone(),
                        RequestMatchKind::DirectoryExpansion,
                    ));
                }
                added_selectable += 1;
            } else if entry.kind == FileKind::Secret && blocked_secret_inside.is_none() {
                blocked_secret_inside = Some(entry);
            }
        }

        if added_selectable == 0 {
            if let Some(secret_entry) = blocked_secret_inside {
                let reason =
                    secret_entry.lock_reason.clone().unwrap_or_else(|| "SecretGuard".to_owned());
                self.record_secret_blocked(
                    secret_entry.rel_path.clone(),
                    raw_query.to_owned(),
                    reason,
                );
            } else if self.seen_skipped.insert(trimmed_dir.to_owned()) {
                self.resolution.skipped_non_packable.push(raw_query.to_owned());
            }
        }
        true
    }

    fn resolve_suffix_query(&mut self, project: &Project, raw_query: &str, trimmed_dir: &str) {
        let mut selectable_suffix_matches: Vec<&FileEntry> = Vec::new();
        let mut non_selectable_suffix_matches: Vec<&FileEntry> = Vec::new();
        for entry in project.entries() {
            if matches_path_suffix_ignore_case(&entry.rel_path, trimmed_dir) {
                let is_allowed_secret =
                    project.preset().is_secret_explicitly_allowed(entry.rel_path.as_str());
                if entry.can_select(is_allowed_secret) {
                    selectable_suffix_matches.push(entry);
                } else {
                    non_selectable_suffix_matches.push(entry);
                }
            }
        }

        match selectable_suffix_matches.len() {
            1 => {
                if let Some(&entry) = selectable_suffix_matches.first() {
                    self.record_entry_match(
                        project,
                        raw_query,
                        entry,
                        RequestMatchKind::UniqueSuffix,
                    );
                }
            }
            n if n > 1 => {
                if self.seen_ambiguous.insert(trimmed_dir.to_ascii_lowercase()) {
                    let mut candidates: Vec<String> =
                        selectable_suffix_matches.into_iter().map(|e| e.rel_path.clone()).collect();
                    candidates.sort_unstable_by(|a, b| compare_paths_folders_first(a, b));
                    self.resolution
                        .ambiguous
                        .push(AmbiguousRequestItem::new(raw_query.to_owned(), candidates));
                }
            }
            _ => {
                if let Some(secret_entry) =
                    non_selectable_suffix_matches.iter().find(|e| e.kind == FileKind::Secret)
                {
                    let reason = secret_entry
                        .lock_reason
                        .clone()
                        .unwrap_or_else(|| "SecretGuard".to_owned());
                    self.record_secret_blocked(
                        secret_entry.rel_path.clone(),
                        raw_query.to_owned(),
                        reason,
                    );
                } else if !non_selectable_suffix_matches.is_empty() {
                    if self.seen_skipped.insert(trimmed_dir.to_owned()) {
                        self.resolution.skipped_non_packable.push(raw_query.to_owned());
                    }
                } else if self.seen_not_found.insert(trimmed_dir.to_ascii_lowercase()) {
                    self.resolution.not_found.push(raw_query.to_owned());
                }
            }
        }
    }
}

#[inline]
fn matches_path_suffix_ignore_case(rel_path: &str, suffix: &str) -> bool {
    let r_len = rel_path.len();
    let s_len = suffix.len();
    if s_len == 0 || r_len < s_len {
        return false;
    }
    if r_len == s_len {
        return rel_path.eq_ignore_ascii_case(suffix);
    }
    rel_path.as_bytes().get(r_len - s_len - 1).copied() == Some(b'/')
        && rel_path.get(r_len - s_len..).is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

#[inline]
fn contains_canonical_request_header(raw: &str) -> bool {
    raw.lines().any(|line| {
        let trimmed = line.trim();
        CANONICAL_OPEN_MARKERS.iter().any(|&m| trimmed.eq_ignore_ascii_case(m))
    })
}

pub fn extract_canonical_request_blocks(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if !in_block {
            if CANONICAL_OPEN_MARKERS.iter().any(|&m| trimmed.eq_ignore_ascii_case(m)) {
                in_block = true;
            }
            continue;
        }

        if CANONICAL_CLOSE_MARKERS.iter().any(|&m| trimmed.eq_ignore_ascii_case(m)) {
            in_block = false;
            continue;
        }
        if CANONICAL_OPEN_MARKERS.iter().any(|&m| trimmed.eq_ignore_ascii_case(m)) {
            continue;
        }
        if trimmed.is_empty()
            || trimmed.starts_with(CODE_FENCE)
            || trimmed.starts_with("//")
            || trimmed.starts_with("# ")
        {
            continue;
        }

        if let Some(candidate) = extract_line_path_candidate(trimmed, true) {
            out.push(candidate);
        }
    }

    out
}

pub fn extract_fenced_and_markdown_list_paths(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with(CODE_FENCE) {
            in_fence = !in_fence;
            continue;
        }
        if trimmed.is_empty() || is_markdown_table_separator(trimmed) {
            continue;
        }

        if in_fence {
            if let Some(candidate) = extract_line_path_candidate(trimmed, false) {
                out.push(candidate);
            }
            continue;
        }

        let backtick_count_before = out.len();
        extract_inline_backtick_paths(trimmed, &mut out);
        if out.len() > backtick_count_before {
            continue;
        }

        if is_markdown_list_or_heading_line(trimmed)
            && let Some(candidate) = extract_line_path_candidate(trimmed, false)
        {
            out.push(candidate);
        }
    }

    out
}

pub fn extract_raw_path_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with(CODE_FENCE) {
            continue;
        }
        for raw_token in trimmed.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            let cleaned = clean_token_wrappers(raw_token);
            if looks_like_request_path(cleaned, false) {
                out.push(cleaned.to_owned());
            }
        }
    }
    out
}

fn extract_inline_backtick_paths(line: &str, out: &mut Vec<String>) {
    let mut cursor = 0_usize;
    while let Some(open_rel) = line.get(cursor..).and_then(|s| s.find('`')) {
        let open_pos = cursor + open_rel;
        let after_open = open_pos + 1;
        let Some(close_rel) = line.get(after_open..).and_then(|s| s.find('`')) else {
            break;
        };
        let inside = line.get(after_open..after_open + close_rel).unwrap_or("").trim();
        if looks_like_request_path(inside, false) {
            out.push(inside.to_owned());
        }
        cursor = after_open + close_rel + 1;
    }
}

fn extract_line_path_candidate(trimmed: &str, lenient_in_canonical: bool) -> Option<String> {
    if let Some(start) = trimmed.find('`')
        && let Some(rest) = trimmed.get(start + 1..)
        && let Some(end) = rest.find('`')
        && let Some(inside) = trimmed.get(start + 1..start + 1 + end)
    {
        let clean = inside.trim();
        if looks_like_request_path(clean, lenient_in_canonical) {
            return Some(clean.to_owned());
        }
    }

    let mut s = strip_list_and_checkbox_prefix(trimmed);
    if let Some((before_comment, _)) = s.split_once(" — ") {
        s = before_comment.trim();
    }
    if let Some((before_comment, _)) = s.split_once(" - ") {
        s = before_comment.trim();
    }
    if let Some((before_comment, _)) = s.split_once(" //") {
        s = before_comment.trim();
    }
    if let Some((before_comment, _)) = s.split_once(" # ") {
        s = before_comment.trim();
    }
    if let Some((before_paren, _)) = s.split_once(" (") {
        s = before_paren.trim();
    }

    let first_tok = if lenient_in_canonical {
        clean_token_wrappers(s)
    } else {
        let candidate = s.split_whitespace().next().unwrap_or(s);
        clean_token_wrappers(candidate)
    };

    if looks_like_request_path(first_tok, lenient_in_canonical) {
        Some(first_tok.to_owned())
    } else {
        None
    }
}

fn strip_list_and_checkbox_prefix(line: &str) -> &str {
    let mut s = line.trim();
    s = s.trim_start_matches(['#', '>', ' ']);
    if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        s = rest.trim_start();
    } else if let Some(rest) = s.strip_prefix("• ") {
        s = rest.trim_start();
    } else {
        let digit_count = s.bytes().take_while(u8::is_ascii_digit).count();
        if digit_count > 0
            && let Some(after_digits) = s.get(digit_count..)
            && (after_digits.starts_with(". ") || after_digits.starts_with(") "))
            && let Some(rest) = after_digits.get(2..)
        {
            s = rest.trim_start();
        }
    }

    for checkbox in ["[ ] ", "[x] ", "[X] ", "[✓] "] {
        if let Some(rest) = s.strip_prefix(checkbox) {
            s = rest.trim_start();
            break;
        }
    }

    s.trim_matches('*').trim()
}

#[inline]
fn is_markdown_list_or_heading_line(trimmed: &str) -> bool {
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("• ")
        || trimmed.starts_with("# ")
        || trimmed.starts_with("## ")
        || trimmed.starts_with("### ")
        || trimmed.starts_with("| ")
    {
        return true;
    }
    let digit_count = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    digit_count > 0
        && trimmed
            .get(digit_count..)
            .is_some_and(|rest| rest.starts_with(". ") || rest.starts_with(") "))
}

#[inline]
fn is_markdown_table_separator(trimmed: &str) -> bool {
    trimmed.starts_with('|')
        && trimmed.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

#[inline]
fn clean_token_wrappers(token: &str) -> &str {
    let mut s = token
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '*' | '"' | '\'' | '(' | ')' | '[' | ']' | '|'))
        .trim();
    while let Some(stripped) = s.strip_suffix([',', ';']) {
        s = stripped.trim();
    }
    if s.ends_with('.') && !s.ends_with("..") && !s.ends_with("/.") && !s.ends_with("\\.") {
        s = s.trim_end_matches('.');
    }
    if s.ends_with(':') && !is_windows_drive_prefix(s) {
        s = s.trim_end_matches(':');
    }
    s
}

#[inline]
fn is_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1).copied() == Some(b':')
}

fn looks_like_request_path(s: &str, lenient_in_canonical: bool) -> bool {
    if s.is_empty() {
        return false;
    }
    if is_url_or_email(s) {
        return false;
    }
    if s.contains('\0') {
        return true;
    }
    if s.starts_with('/')
        || s.starts_with('\\')
        || s.starts_with("..")
        || is_windows_drive_prefix(s)
    {
        return true;
    }
    if s.contains(' ') && !lenient_in_canonical {
        return false;
    }
    if !lenient_in_canonical
        && s.starts_with('-')
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains('.')
    {
        return false;
    }
    if s.contains(['{', '}', '(', ')', ';', '=', '<', '>', '|', '?', '!']) {
        return false;
    }
    if s.chars().all(|c| c == '.' || c == '-' || c == '_') {
        return false;
    }
    if s.contains('/') || s.contains('\\') {
        return true;
    }
    if let Some(dot_pos) = s.rfind('.') {
        if dot_pos == 0 {
            return s.len() > 1 && s.as_bytes().get(1).is_some_and(u8::is_ascii_alphanumeric);
        }
        let after_dot = s.get(dot_pos + 1..).unwrap_or("");
        let ext_part = strip_line_number_suffix(after_dot);
        let ext_no_ads = ext_part.split(':').next().unwrap_or(ext_part);
        if !ext_no_ads.is_empty()
            && ext_no_ads.len() <= 12
            && ext_no_ads.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && ext_no_ads.bytes().any(|b| b.is_ascii_alphabetic())
        {
            return true;
        }
    }
    is_known_extensionless_filename(s)
}

#[inline]
fn is_url_or_email(s: &str) -> bool {
    starts_with_ignore_ascii_case(s, "http://")
        || starts_with_ignore_ascii_case(s, "https://")
        || starts_with_ignore_ascii_case(s, "ftp://")
        || starts_with_ignore_ascii_case(s, "mailto:")
        || (s.contains('@') && !s.contains('/') && !s.contains('\\'))
}

#[inline]
fn is_known_extensionless_filename(name: &str) -> bool {
    let base = strip_line_number_suffix(name);
    EXTENSIONLESS_FILENAMES.iter().any(|c| base.eq_ignore_ascii_case(c))
        || starts_with_ignore_ascii_case(base, "license-")
        || starts_with_ignore_ascii_case(base, "licence-")
        || starts_with_ignore_ascii_case(base, "dockerfile-")
        || starts_with_ignore_ascii_case(base, "makefile-")
}

fn sanitize_and_validate_sandbox(raw_query: &str) -> Result<String, &'static str> {
    if raw_query.contains('\0') {
        return Err("Путь содержит запрещённый NUL-байт");
    }
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return Err("Пустой путь");
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err("Абсолютные и сетевые UNC-пути запрещены в песочнице");
    }

    let without_line_ref = strip_line_number_suffix(trimmed);
    if without_line_ref.contains(':') {
        return Err("Префиксы дисков Windows и альтернативные потоки NTFS (ADS) запрещены");
    }

    let mut normalized_segments: Vec<&str> = Vec::new();
    for seg in without_line_ref.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("Обнаружена попытка выхода за корень проекта (Path Traversal `..`)");
        }
        if seg.trim().is_empty() {
            return Err("Некорректный пустой сегмент пути");
        }
        normalized_segments.push(seg);
    }

    if normalized_segments.is_empty() {
        return Err("Пустой путь после нормализации");
    }

    Ok(normalized_segments.join("/"))
}

fn strip_line_number_suffix(raw: &str) -> &str {
    let mut s = raw;
    if let Some((before_hash, after_hash)) = s.rsplit_once('#')
        && !before_hash.is_empty()
        && is_github_line_anchor(after_hash)
    {
        s = before_hash;
    }

    if is_windows_drive_prefix(s) {
        return s;
    }

    if let Some((before_colon, after_colon)) = s.split_once(':')
        && !before_colon.is_empty()
        && is_numeric_line_range(after_colon)
    {
        s = before_colon;
    }
    s
}

#[inline]
fn is_github_line_anchor(anchor: &str) -> bool {
    let Some(rest) = anchor.strip_prefix('L').or_else(|| anchor.strip_prefix('l')) else {
        return false;
    };
    !rest.is_empty()
        && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'-' | b'L' | b'l' | b'C' | b'c'))
}

#[inline]
fn is_numeric_line_range(tail: &str) -> bool {
    !tail.is_empty()
        && tail.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && tail.bytes().all(|b| b.is_ascii_digit() || b == b'-' || b == b':')
}

fn strip_project_root_prefix_if_helpful(
    clean_path: &str,
    root_folder_name: Option<&str>,
    project: &Project,
) -> String {
    let Some(root_name) = root_folder_name.filter(|s| !s.is_empty()) else {
        return clean_path.to_owned();
    };
    if project
        .entries()
        .binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), clean_path))
        .is_ok()
    {
        return clean_path.to_owned();
    }
    if starts_with_ignore_ascii_case(clean_path, root_name)
        && clean_path.as_bytes().get(root_name.len()).copied() == Some(b'/')
        && let Some(stripped) = clean_path.get(root_name.len() + 1..)
        && !stripped.is_empty()
    {
        return stripped.to_owned();
    }
    clean_path.to_owned()
}
