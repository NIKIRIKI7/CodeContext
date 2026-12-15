use std::collections::HashMap;

use core::packing::ports::analyzer::DependencyGraphPort;
use core::packing::values::dependency_graph::{
    DependencyEdge, DependencyEdgeKind, DependencyGraph, FileId,
};

use crate::analysis::lexer_fsm::LanguageKind;
use crate::dependencies::extractor::{ExtractedFileSymbols, extract_file_symbols};

const JS_TS_EXTENSIONS: &[&str] =
    &[".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".d.ts"];
const JS_TS_INDEX_SUFFIXES: &[&str] =
    &["/index.ts", "/index.tsx", "/index.js", "/index.jsx", "/index.mts", "/index.mjs"];

#[derive(Debug, Default)]
struct TsPathConfig {
    base_url: Option<String>,
    path_mappings: Vec<(String, String)>,
}

struct WorkspaceSymbolIndex<'a> {
    path_to_id: HashMap<&'a str, FileId>,
    lower_path_to_id: HashMap<String, FileId>,
    rust_crate_roots: HashMap<String, String>,
    ts_config: TsPathConfig,
    namespace_types: HashMap<String, Vec<(String, FileId)>>,
    fqn_to_file: HashMap<String, FileId>,
    dir_to_go_files: HashMap<String, Vec<FileId>>,
}

impl<'a> WorkspaceSymbolIndex<'a> {
    fn build(indexed_paths: &[&'a str], hydrated_files: &[(String, String)]) -> Self {
        let mut path_to_id = HashMap::with_capacity(indexed_paths.len());
        let mut lower_path_to_id = HashMap::with_capacity(indexed_paths.len());
        let mut dir_to_go_files: HashMap<String, Vec<FileId>> = HashMap::new();

        for (idx, &rel_path) in indexed_paths.iter().enumerate() {
            let Some(id) = FileId::from_usize(idx) else {
                continue;
            };
            path_to_id.insert(rel_path, id);
            lower_path_to_id.insert(rel_path.to_ascii_lowercase(), id);
            if std::path::Path::new(rel_path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("go"))
            {
                let dir = parent_dir(rel_path).to_owned();
                dir_to_go_files.entry(dir).or_default().push(id);
            }
        }

        let mut rust_crate_roots = HashMap::new();
        let mut ts_config = TsPathConfig::default();

        for (rel_path, content) in hydrated_files {
            let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path.as_str());
            if file_name.eq_ignore_ascii_case("Cargo.toml") {
                parse_cargo_toml_crate_root(rel_path, content, &mut rust_crate_roots);
            } else if file_name.eq_ignore_ascii_case("tsconfig.json")
                || file_name.eq_ignore_ascii_case("jsconfig.json")
            {
                parse_tsconfig_paths(content, &mut ts_config);
            }
        }

        Self {
            path_to_id,
            lower_path_to_id,
            rust_crate_roots,
            ts_config,
            namespace_types: HashMap::new(),
            fqn_to_file: HashMap::new(),
            dir_to_go_files,
        }
    }

    #[inline]
    fn lookup(&self, candidate: &str) -> Option<FileId> {
        let clean = candidate.trim_matches('/');
        if clean.is_empty() {
            return None;
        }
        self.path_to_id
            .get(clean)
            .copied()
            .or_else(|| self.lower_path_to_id.get(&clean.to_ascii_lowercase()).copied())
    }
}

/// Инфраструктурный адаптер построения графа зависимостей проекта для популярных языков.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodeDependencyAnalyzer;

impl CodeDependencyAnalyzer {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl DependencyGraphPort for CodeDependencyAnalyzer {
    fn build_dependency_graph(
        &self,
        indexed_paths: &[&str],
        hydrated_files: &[(String, String)],
    ) -> DependencyGraph {
        if indexed_paths.is_empty() || hydrated_files.is_empty() {
            return DependencyGraph::from_edges(indexed_paths.len(), &[]);
        }

        let mut index = WorkspaceSymbolIndex::build(indexed_paths, hydrated_files);
        let mut extracted_files: Vec<(FileId, &str, ExtractedFileSymbols)> =
            Vec::with_capacity(hydrated_files.len());

        for (rel_path, content) in hydrated_files {
            let Some(file_id) = index.lookup(rel_path) else {
                continue;
            };
            let symbols = extract_file_symbols(rel_path, content);
            register_declared_types(file_id, &symbols, &mut index);
            extracted_files.push((file_id, rel_path.as_str(), symbols));
        }

        let mut edges: Vec<DependencyEdge> = Vec::with_capacity(extracted_files.len() * 2);

        for (from_id, rel_path, symbols) in &extracted_files {
            match symbols.lang {
                LanguageKind::Rust => {
                    resolve_rust_edges(*from_id, rel_path, symbols, &index, &mut edges);
                }
                LanguageKind::JsTs => {
                    resolve_js_ts_edges(*from_id, rel_path, symbols, &index, &mut edges);
                }
                LanguageKind::CSharp | LanguageKind::JavaKotlin => {
                    resolve_namespace_type_edges(*from_id, symbols, &index, &mut edges);
                }
                LanguageKind::Python => {
                    resolve_python_edges(*from_id, rel_path, symbols, &index, &mut edges);
                }
                LanguageKind::Go => {
                    resolve_go_edges(*from_id, symbols, &index, &mut edges);
                }
                LanguageKind::CppLike | LanguageKind::Passthrough => {}
            }
        }

        DependencyGraph::from_edges(indexed_paths.len(), &edges)
    }
}

fn register_declared_types(
    file_id: FileId,
    symbols: &ExtractedFileSymbols,
    index: &mut WorkspaceSymbolIndex<'_>,
) {
    if !matches!(symbols.lang, LanguageKind::CSharp | LanguageKind::JavaKotlin) {
        return;
    }
    if symbols.declared_namespaces.is_empty() {
        for type_name in &symbols.declared_types {
            index
                .namespace_types
                .entry(String::new())
                .or_default()
                .push((type_name.clone(), file_id));
            index.fqn_to_file.insert(type_name.clone(), file_id);
        }
        return;
    }

    for ns in &symbols.declared_namespaces {
        let bucket = index.namespace_types.entry(ns.clone()).or_default();
        for type_name in &symbols.declared_types {
            bucket.push((type_name.clone(), file_id));
            index.fqn_to_file.insert(format!("{ns}.{type_name}"), file_id);
        }
    }
}

fn resolve_rust_edges(
    from_id: FileId,
    rel_path: &str,
    symbols: &ExtractedFileSymbols,
    index: &WorkspaceSymbolIndex<'_>,
    edges: &mut Vec<DependencyEdge>,
) {
    let dir = parent_dir(rel_path);
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let mod_base_dir = if matches!(file_name, "lib.rs" | "main.rs" | "mod.rs") {
        dir.to_owned()
    } else {
        let stem = file_name.strip_suffix(".rs").unwrap_or(file_name);
        join_rel(dir, stem)
    };

    for mod_name in &symbols.rust_mod_decls {
        if let Some(target_id) = lookup_rust_module(index, &mod_base_dir, mod_name) {
            edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::ModuleDecl));
        }
    }

    let crate_src_root = find_rust_src_root(rel_path);
    for use_path in &symbols.import_paths {
        let segments: Vec<&str> = use_path.split("::").filter(|s| !s.is_empty()).collect();
        let Some(&first) = segments.first() else {
            continue;
        };

        let (base_dir, rest) = match first {
            "crate" => (crate_src_root.clone(), segments.get(1..).unwrap_or(&[])),
            "self" => (mod_base_dir.clone(), segments.get(1..).unwrap_or(&[])),
            "super" => {
                let mut up_count = 0_usize;
                while segments.get(up_count).copied() == Some("super") {
                    up_count += 1;
                }
                let mut cur = mod_base_dir.as_str();
                for _ in 0..up_count {
                    cur = parent_dir(cur);
                }
                (cur.to_owned(), segments.get(up_count..).unwrap_or(&[]))
            }
            other => {
                let Some(ext_root) = index.rust_crate_roots.get(other) else {
                    continue;
                };
                (ext_root.clone(), segments.get(1..).unwrap_or(&[]))
            }
        };

        if let Some(target_id) = resolve_rust_segments(index, &base_dir, rest) {
            edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
        }
    }
}

fn lookup_rust_module(
    index: &WorkspaceSymbolIndex<'_>,
    base_dir: &str,
    mod_name: &str,
) -> Option<FileId> {
    let direct_file = join_rel(base_dir, &format!("{mod_name}.rs"));
    if let Some(id) = index.lookup(&direct_file) {
        return Some(id);
    }
    let nested_mod = join_rel(&join_rel(base_dir, mod_name), "mod.rs");
    index.lookup(&nested_mod)
}

fn resolve_rust_segments(
    index: &WorkspaceSymbolIndex<'_>,
    base_dir: &str,
    segments: &[&str],
) -> Option<FileId> {
    for len in (1..=segments.len()).rev() {
        let Some(slice) = segments.get(..len) else {
            continue;
        };
        let rel = slice.join("/");
        let as_file = join_rel(base_dir, &format!("{rel}.rs"));
        if let Some(id) = index.lookup(&as_file) {
            return Some(id);
        }
        let as_mod = join_rel(&join_rel(base_dir, &rel), "mod.rs");
        if let Some(id) = index.lookup(&as_mod) {
            return Some(id);
        }
    }
    index
        .lookup(&join_rel(base_dir, "lib.rs"))
        .or_else(|| index.lookup(&join_rel(base_dir, "mod.rs")))
}

fn resolve_js_ts_edges(
    from_id: FileId,
    rel_path: &str,
    symbols: &ExtractedFileSymbols,
    index: &WorkspaceSymbolIndex<'_>,
    edges: &mut Vec<DependencyEdge>,
) {
    let dir = parent_dir(rel_path);
    for spec in &symbols.import_paths {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            continue;
        }
        let candidate_opt = if trimmed.starts_with("./") || trimmed.starts_with("../") {
            normalize_relative_join(dir, trimmed)
        } else {
            resolve_ts_alias_or_baseurl(trimmed, &index.ts_config)
        };

        if let Some(candidate) = candidate_opt
            && let Some(target_id) = lookup_js_ts_target(index, &candidate)
        {
            edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
        }
    }
}

fn lookup_js_ts_target(index: &WorkspaceSymbolIndex<'_>, candidate: &str) -> Option<FileId> {
    if let Some(id) = index.lookup(candidate) {
        return Some(id);
    }
    let stripped = candidate
        .strip_suffix(".js")
        .or_else(|| candidate.strip_suffix(".mjs"))
        .or_else(|| candidate.strip_suffix(".cjs"))
        .or_else(|| candidate.strip_suffix(".jsx"))
        .unwrap_or(candidate);

    for &ext in JS_TS_EXTENSIONS {
        if let Some(id) = index.lookup(&format!("{stripped}{ext}")) {
            return Some(id);
        }
    }
    for &idx_suffix in JS_TS_INDEX_SUFFIXES {
        if let Some(id) = index.lookup(&format!("{stripped}{idx_suffix}")) {
            return Some(id);
        }
    }
    None
}

fn resolve_ts_alias_or_baseurl(spec: &str, cfg: &TsPathConfig) -> Option<String> {
    for (pattern, replacement) in &cfg.path_mappings {
        if let Some(pat_prefix) = pattern.strip_suffix('*')
            && let Some(rest) = spec.strip_prefix(pat_prefix)
        {
            let rep_prefix = replacement.strip_suffix('*').unwrap_or(replacement.as_str());
            let raw_joined = format!("{rep_prefix}{rest}");
            return normalize_relative_join(cfg.base_url.as_deref().unwrap_or(""), &raw_joined);
        } else if spec == pattern {
            return normalize_relative_join(cfg.base_url.as_deref().unwrap_or(""), replacement);
        }
    }
    if let Some(ref base) = cfg.base_url {
        return normalize_relative_join(base, spec);
    }
    None
}

fn resolve_namespace_type_edges(
    from_id: FileId,
    symbols: &ExtractedFileSymbols,
    index: &WorkspaceSymbolIndex<'_>,
    edges: &mut Vec<DependencyEdge>,
) {
    for fqn in &symbols.exact_type_imports {
        if let Some(&target_id) = index.fqn_to_file.get(fqn) {
            edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
            continue;
        }
        let path_stem = fqn.replace('.', "/");
        for ext in [".java", ".kt", ".cs"] {
            if let Some(target_id) = index.lookup(&format!("{path_stem}{ext}")) {
                edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
                break;
            }
        }
    }

    for ns in symbols.declared_namespaces.iter().chain(&symbols.imported_namespaces) {
        let Some(types_in_ns) = index.namespace_types.get(ns) else {
            continue;
        };
        for (type_name, target_id) in types_in_ns {
            if symbols.referenced_type_idents.contains(type_name) {
                edges.push(DependencyEdge::new(
                    from_id,
                    *target_id,
                    DependencyEdgeKind::SymbolReference,
                ));
            }
        }
    }
}

fn resolve_python_edges(
    from_id: FileId,
    rel_path: &str,
    symbols: &ExtractedFileSymbols,
    index: &WorkspaceSymbolIndex<'_>,
    edges: &mut Vec<DependencyEdge>,
) {
    let dir = parent_dir(rel_path);
    for module in &symbols.import_paths {
        let leading_dots = module.bytes().take_while(|&b| b == b'.').count();
        let remainder = module.get(leading_dots..).unwrap_or("");
        let target_base = if leading_dots > 0 {
            let mut cur = dir;
            for _ in 1..leading_dots {
                cur = parent_dir(cur);
            }
            if remainder.is_empty() {
                cur.to_owned()
            } else {
                join_rel(cur, &remainder.replace('.', "/"))
            }
        } else {
            remainder.replace('.', "/")
        };

        if let Some(target_id) = lookup_python_module(index, &target_base) {
            edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
        }
    }
}

fn lookup_python_module(index: &WorkspaceSymbolIndex<'_>, mod_path: &str) -> Option<FileId> {
    let clean = mod_path.trim_matches('/');
    if clean.is_empty() {
        return None;
    }
    index
        .lookup(&format!("{clean}.py"))
        .or_else(|| index.lookup(&format!("{clean}/__init__.py")))
        .or_else(|| index.lookup(&format!("{clean}.pyi")))
}

fn resolve_go_edges(
    from_id: FileId,
    symbols: &ExtractedFileSymbols,
    index: &WorkspaceSymbolIndex<'_>,
    edges: &mut Vec<DependencyEdge>,
) {
    for import_path in &symbols.import_paths {
        let clean = import_path.trim_matches('/');
        if clean.is_empty() {
            continue;
        }
        for (dir, go_files) in &index.dir_to_go_files {
            if !dir.is_empty()
                && (clean == dir
                    || clean.strip_suffix(dir.as_str()).is_some_and(|prefix| prefix.ends_with('/')))
            {
                for &target_id in go_files {
                    edges.push(DependencyEdge::new(from_id, target_id, DependencyEdgeKind::Import));
                }
            }
        }
    }
}

fn parse_cargo_toml_crate_root(rel_path: &str, content: &str, out: &mut HashMap<String, String>) {
    let mut in_package = false;
    let crate_dir = parent_dir(rel_path);
    let src_dir = join_rel(crate_dir, "src");

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = trimmed.strip_prefix("name")
            && let Some((_, val)) = rest.split_once('=')
        {
            let clean_name = val.split('#').next().unwrap_or(val).trim().trim_matches(['"', '\'']);
            if !clean_name.is_empty() {
                out.insert(clean_name.to_owned(), src_dir.clone());
                let underscored = clean_name.replace('-', "_");
                if underscored != clean_name {
                    out.insert(underscored, src_dir.clone());
                }
            }
            break;
        }
    }
}

fn parse_tsconfig_paths(content: &str, out: &mut TsPathConfig) {
    let clean = strip_json_comments(content);
    if let Some(pos) = clean.find("\"baseUrl\"")
        && let Some(val) = extract_next_json_string(&clean, pos + "\"baseUrl\"".len())
    {
        let norm = val.trim().trim_start_matches("./").trim_matches('/').to_owned();
        if !norm.is_empty() && norm != "." {
            out.base_url = Some(norm);
        }
    }

    let Some(paths_key) = clean.find("\"paths\"") else {
        return;
    };
    let Some(open_rel) = clean.get(paths_key..).and_then(|s| s.find('{')) else {
        return;
    };
    let body_start = paths_key + open_rel + 1;
    let Some(close_rel) = clean.get(body_start..).and_then(|s| s.find('}')) else {
        return;
    };
    let paths_body = clean.get(body_start..body_start + close_rel).unwrap_or("");

    let mut cursor = 0_usize;
    while let Some((alias, after_alias)) = extract_next_json_string_with_end(paths_body, cursor) {
        let Some(open_arr_rel) = paths_body.get(after_alias..).and_then(|s| s.find('[')) else {
            break;
        };
        let arr_start = after_alias + open_arr_rel + 1;
        let Some(close_arr_rel) = paths_body.get(arr_start..).and_then(|s| s.find(']')) else {
            break;
        };
        let arr_body = paths_body.get(arr_start..arr_start + close_arr_rel).unwrap_or("");
        if let Some((target, _)) = extract_next_json_string_with_end(arr_body, 0) {
            out.path_mappings.push((alias, target));
        }
        cursor = arr_start + close_arr_rel + 1;
    }
}

fn strip_json_comments(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0_usize;
    let mut in_str = false;

    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if in_str {
            if b == b'\\' && i + 1 < bytes.len() {
                if let Some(pair) = raw.get(i..i + 2) {
                    out.push_str(pair);
                }
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            if let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }

        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1).copied() == Some(b'/') {
            while i < bytes.len() && bytes.get(i).copied() != Some(b'\n') {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1).copied() == Some(b'*') {
            i += 2;
            while i + 1 < bytes.len() {
                if bytes.get(i).copied() == Some(b'*') && bytes.get(i + 1).copied() == Some(b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn extract_next_json_string(s: &str, from: usize) -> Option<String> {
    extract_next_json_string_with_end(s, from).map(|(val, _)| val)
}

fn extract_next_json_string_with_end(s: &str, from: usize) -> Option<(String, usize)> {
    let tail = s.get(from..)?;
    let open_rel = tail.find('"')?;
    let start = from + open_rel + 1;
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == b'"' {
            return Some((s.get(start..i)?.to_owned(), i + 1));
        }
        i += 1;
    }
    None
}

#[inline]
fn parent_dir(rel_path: &str) -> &str {
    match rel_path.rfind('/') {
        Some(pos) => rel_path.get(..pos).unwrap_or(""),
        None => "",
    }
}

#[inline]
fn join_rel(dir: &str, name: &str) -> String {
    let d = dir.trim_matches('/');
    let n = name.trim_matches('/');
    if d.is_empty() {
        n.to_owned()
    } else if n.is_empty() {
        d.to_owned()
    } else {
        format!("{d}/{n}")
    }
}

fn find_rust_src_root(rel_path: &str) -> String {
    if let Some(pos) = rel_path.find("/src/") {
        return rel_path.get(..pos + 4).unwrap_or("src").to_owned();
    }
    if rel_path.starts_with("src/") {
        return "src".to_owned();
    }
    parent_dir(rel_path).to_owned()
}

fn normalize_relative_join(base_dir: &str, rel_spec: &str) -> Option<String> {
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rel_spec.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() { None } else { Some(parts.join("/")) }
}
