use std::collections::HashSet;

use crate::analysis::lexer_fsm::{
    LanguageKind, is_ident_continue_byte, is_ident_start_byte, skip_non_code_at,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct ExtractedFileSymbols {
    pub lang: LanguageKind,
    pub import_paths: Vec<String>,
    pub rust_mod_decls: Vec<String>,
    pub declared_namespaces: Vec<String>,
    pub declared_types: Vec<String>,
    pub imported_namespaces: Vec<String>,
    pub exact_type_imports: Vec<String>,
    pub referenced_type_idents: HashSet<String>,
}

pub(crate) fn extract_file_symbols(rel_path: &str, content: &str) -> ExtractedFileSymbols {
    let lang = LanguageKind::from_path(rel_path);
    let mut out = ExtractedFileSymbols { lang, ..ExtractedFileSymbols::default() };
    if content.is_empty() {
        return out;
    }

    match lang {
        LanguageKind::Rust => extract_rust(content, &mut out),
        LanguageKind::JsTs => extract_js_ts(content, &mut out),
        LanguageKind::CSharp => extract_csharp(content, &mut out),
        LanguageKind::JavaKotlin => extract_java_kotlin(content, &mut out),
        LanguageKind::Python => extract_python(content, &mut out),
        LanguageKind::Go => extract_go(content, &mut out),
        LanguageKind::CppLike | LanguageKind::Passthrough => {}
    }

    out
}

fn extract_rust(raw: &str, out: &mut ExtractedFileSymbols) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::Rust, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                i += 1;
            }
            let word = raw.get(start..i).unwrap_or("");
            let is_stmt_boundary =
                matches!(prev_sig, None | Some(b';' | b'{' | b'}' | b']' | b')')) || word == "use";

            if word == "mod" && is_stmt_boundary {
                let after_ws = skip_ws_and_comments(raw, i, LanguageKind::Rust);
                if let Some((mod_name, after_ident)) = read_ident(raw, after_ws) {
                    let after_name = skip_ws_and_comments(raw, after_ident, LanguageKind::Rust);
                    if bytes.get(after_name).copied() == Some(b';') {
                        push_unique(&mut out.rust_mod_decls, mod_name.to_owned());
                        i = after_name + 1;
                        prev_sig = Some(b';');
                        continue;
                    }
                }
            } else if word == "use" && is_stmt_boundary {
                let stmt_start = skip_ws_and_comments(raw, i, LanguageKind::Rust);
                let stmt_end = find_rust_stmt_semi(raw, stmt_start);
                if let Some(stmt_body) = raw.get(stmt_start..stmt_end) {
                    expand_rust_use_tree("", stmt_body, 0, &mut out.import_paths);
                }
                i = (stmt_end + 1).min(bytes.len());
                prev_sig = Some(b';');
                continue;
            }

            prev_sig = Some(b'a');
            continue;
        }

        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
}

fn find_rust_stmt_semi(raw: &str, start: usize) -> usize {
    let bytes = raw.as_bytes();
    let mut i = start;
    let mut brace_depth = 0_usize;
    let mut prev_sig = None;
    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::Rust, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        match b {
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b';' if brace_depth == 0 => return i,
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
    bytes.len()
}

fn expand_rust_use_tree(prefix: &str, tree: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 16 {
        return;
    }
    let clean = strip_rust_comments_inline(tree);
    let trimmed = clean.trim().trim_start_matches("::");
    if trimmed.is_empty() {
        return;
    }

    if let Some(open_brace) = find_top_level_byte(trimmed, b'{') {
        let base_part = trimmed.get(..open_brace).unwrap_or("").trim().trim_end_matches("::");
        let next_prefix = join_rust_path(prefix, base_part);
        let rest = trimmed.get(open_brace + 1..).unwrap_or("");
        let inner = rest.rsplit_once('}').map_or(rest, |(inside, _)| inside);
        for item in split_top_level_commas(inner) {
            expand_rust_use_tree(&next_prefix, item, depth + 1, out);
        }
        return;
    }

    let without_alias = trimmed.split(" as ").next().unwrap_or(trimmed).trim();
    let full = if without_alias == "self" || without_alias == "*" {
        prefix.to_owned()
    } else {
        join_rust_path(prefix, without_alias)
    };
    let clean_full = full.trim_matches(':').replace([' ', '\t', '\r', '\n'], "");
    if !clean_full.is_empty() {
        push_unique(out, clean_full);
    }
}

fn strip_rust_comments_inline(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes.get(i).copied() == Some(b'/')
            && matches!(bytes.get(i + 1).copied(), Some(b'/' | b'*'))
            && let Some(after) = skip_non_code_at(s, i, LanguageKind::Rust, None)
        {
            out.push(' ');
            i = after;
            continue;
        }
        if let Some(tail) = s.get(i..)
            && let Some(ch) = tail.chars().next()
        {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[inline]
fn join_rust_path(prefix: &str, seg: &str) -> String {
    let p = prefix.trim().trim_end_matches(':');
    let s = seg.trim().trim_start_matches(':');
    if p.is_empty() {
        s.to_owned()
    } else if s.is_empty() {
        p.to_owned()
    } else {
        format!("{p}::{s}")
    }
}

fn find_top_level_byte(s: &str, target: u8) -> Option<usize> {
    let mut depth = 0_usize;
    for (idx, b) in s.bytes().enumerate() {
        if b == target && depth == 0 {
            return Some(idx);
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth = depth.saturating_sub(1);
        }
    }
    None
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut depth = 0_usize;
    for (idx, b) in s.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                if let Some(part) = s.get(start..idx) {
                    parts.push(part);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some(tail) = s.get(start..) {
        parts.push(tail);
    }
    parts
}

fn extract_js_ts(raw: &str, out: &mut ExtractedFileSymbols) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::JsTs, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                i += 1;
            }
            let word = raw.get(start..i).unwrap_or("");
            if word == "from" {
                let next = skip_ws_and_comments(raw, i, LanguageKind::JsTs);
                if let Some((spec, end)) = read_js_string_literal(raw, next) {
                    push_unique(&mut out.import_paths, spec.to_owned());
                    i = end;
                    prev_sig = Some(b'0');
                    continue;
                }
            } else if word == "import" {
                let next = skip_ws_and_comments(raw, i, LanguageKind::JsTs);
                if let Some((spec, end)) = read_js_string_literal(raw, next) {
                    push_unique(&mut out.import_paths, spec.to_owned());
                    i = end;
                    prev_sig = Some(b'0');
                    continue;
                }
                if bytes.get(next).copied() == Some(b'(') {
                    let arg = skip_ws_and_comments(raw, next + 1, LanguageKind::JsTs);
                    if let Some((spec, end)) = read_js_string_literal(raw, arg) {
                        push_unique(&mut out.import_paths, spec.to_owned());
                        i = end;
                        prev_sig = Some(b'0');
                        continue;
                    }
                }
            } else if word == "require" && prev_sig != Some(b'.') {
                let next = skip_ws_and_comments(raw, i, LanguageKind::JsTs);
                if bytes.get(next).copied() == Some(b'(') {
                    let arg = skip_ws_and_comments(raw, next + 1, LanguageKind::JsTs);
                    if let Some((spec, end)) = read_js_string_literal(raw, arg) {
                        push_unique(&mut out.import_paths, spec.to_owned());
                        i = end;
                        prev_sig = Some(b'0');
                        continue;
                    }
                }
            }

            prev_sig = Some(b'a');
            continue;
        }

        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
}

fn read_js_string_literal(raw: &str, pos: usize) -> Option<(&str, usize)> {
    let bytes = raw.as_bytes();
    let quote = bytes.get(pos).copied()?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let mut i = pos + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == quote {
            return Some((raw.get(pos + 1..i)?, i + 1));
        }
        if b == b'\n' {
            return None;
        }
        i += 1;
    }
    None
}

fn extract_csharp(raw: &str, out: &mut ExtractedFileSymbols) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::CSharp, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                i += 1;
            }
            let word = raw.get(start..i).unwrap_or("");

            match word {
                "namespace" => {
                    let next = skip_ws_and_comments(raw, i, LanguageKind::CSharp);
                    if let Some((ns, end)) = read_dotted_ident(raw, next) {
                        push_unique(&mut out.declared_namespaces, ns);
                        i = end;
                        prev_sig = Some(b'a');
                        continue;
                    }
                }
                "using" => {
                    if let Some(after_using) = parse_csharp_using(raw, i, out) {
                        i = after_using;
                        prev_sig = Some(b';');
                        continue;
                    }
                }
                "class" | "interface" | "struct" | "record" | "enum" => {
                    let mut next = skip_ws_and_comments(raw, i, LanguageKind::CSharp);
                    if word == "record"
                        && let Some((kw, after_kw)) = read_ident(raw, next)
                        && matches!(kw, "class" | "struct")
                    {
                        next = skip_ws_and_comments(raw, after_kw, LanguageKind::CSharp);
                    }
                    if let Some((type_name, end)) = read_ident(raw, next) {
                        push_unique(&mut out.declared_types, type_name.to_owned());
                        i = end;
                        prev_sig = Some(b'a');
                        continue;
                    }
                }
                _ => {
                    if is_pascal_type_ident(word) {
                        out.referenced_type_idents.insert(word.to_owned());
                    }
                }
            }

            prev_sig = Some(b'a');
            continue;
        }

        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
}

fn parse_csharp_using(
    raw: &str,
    after_using: usize,
    out: &mut ExtractedFileSymbols,
) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut pos = skip_ws_and_comments(raw, after_using, LanguageKind::CSharp);
    if bytes.get(pos).copied() == Some(b'(') {
        return None;
    }

    let mut is_static = false;
    if let Some((first_kw, next_after_kw)) = read_ident(raw, pos) {
        if first_kw == "var" {
            return None;
        }
        if first_kw == "static" {
            is_static = true;
            pos = skip_ws_and_comments(raw, next_after_kw, LanguageKind::CSharp);
        }
    }

    let (first_path, after_first) = read_dotted_ident(raw, pos)?;
    let next = skip_ws_and_comments(raw, after_first, LanguageKind::CSharp);
    match bytes.get(next).copied() {
        Some(b';') => {
            if is_static {
                push_unique(&mut out.exact_type_imports, first_path.clone());
            }
            push_unique(&mut out.imported_namespaces, first_path);
            Some(next + 1)
        }
        Some(b'=') => {
            let rhs_pos = skip_ws_and_comments(raw, next + 1, LanguageKind::CSharp);
            let (rhs_path, after_rhs) = read_dotted_ident(raw, rhs_pos)?;
            let semi = skip_ws_and_comments(raw, after_rhs, LanguageKind::CSharp);
            if bytes.get(semi).copied() == Some(b';') {
                push_unique(&mut out.exact_type_imports, rhs_path);
                return Some(semi + 1);
            }
            None
        }
        _ => None,
    }
}

fn extract_java_kotlin(raw: &str, out: &mut ExtractedFileSymbols) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::JavaKotlin, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                i += 1;
            }
            let word = raw.get(start..i).unwrap_or("");
            match word {
                "package" => {
                    let next = skip_ws_and_comments(raw, i, LanguageKind::JavaKotlin);
                    if let Some((pkg, end)) = read_dotted_ident(raw, next) {
                        push_unique(&mut out.declared_namespaces, pkg);
                        i = end;
                        prev_sig = Some(b'a');
                        continue;
                    }
                }
                "import" => {
                    let mut next = skip_ws_and_comments(raw, i, LanguageKind::JavaKotlin);
                    if let Some((kw, after_kw)) = read_ident(raw, next)
                        && kw == "static"
                    {
                        next = skip_ws_and_comments(raw, after_kw, LanguageKind::JavaKotlin);
                    }
                    if let Some((path, end)) = read_dotted_ident_with_star(raw, next) {
                        if let Some(prefix) = path.strip_suffix(".*") {
                            push_unique(&mut out.imported_namespaces, prefix.to_owned());
                        } else {
                            push_unique(&mut out.exact_type_imports, path);
                        }
                        i = end;
                        prev_sig = Some(b'a');
                        continue;
                    }
                }
                "class" | "interface" | "enum" | "record" | "object" => {
                    let next = skip_ws_and_comments(raw, i, LanguageKind::JavaKotlin);
                    if let Some((type_name, end)) = read_ident(raw, next) {
                        push_unique(&mut out.declared_types, type_name.to_owned());
                        i = end;
                        prev_sig = Some(b'a');
                        continue;
                    }
                }
                _ => {
                    if is_pascal_type_ident(word) {
                        out.referenced_type_idents.insert(word.to_owned());
                    }
                }
            }

            prev_sig = Some(b'a');
            continue;
        }

        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
}

fn extract_python(raw: &str, out: &mut ExtractedFileSymbols) {
    let mut triple_quote: Option<u8> = None;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if let Some(tq) = triple_quote {
            if contains_triple_quote(trimmed, tq) {
                triple_quote = None;
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with("\"\"\"") {
            if !contains_triple_quote(trimmed.get(3..).unwrap_or(""), b'"') {
                triple_quote = Some(b'"');
            }
            continue;
        }
        if trimmed.starts_with("'''") {
            if !contains_triple_quote(trimmed.get(3..).unwrap_or(""), b'\'') {
                triple_quote = Some(b'\'');
            }
            continue;
        }

        let code_part = trimmed.split('#').next().unwrap_or(trimmed).trim();
        if let Some(rest) = code_part.strip_prefix("import ") {
            for item in rest.split(',') {
                let module = item.split(" as ").next().unwrap_or(item).trim();
                if is_valid_py_module(module) {
                    push_unique(&mut out.import_paths, module.to_owned());
                }
            }
        } else if let Some(rest) = code_part.strip_prefix("from ")
            && let Some((mod_part, names_part)) = rest.split_once(" import ")
        {
            let base = mod_part.trim();
            if !base.is_empty() && is_valid_py_module(base) {
                push_unique(&mut out.import_paths, base.to_owned());
                let clean_names = names_part.trim().trim_matches(['(', ')']);
                for name_item in clean_names.split(',') {
                    let sym = name_item.split(" as ").next().unwrap_or(name_item).trim();
                    if !sym.is_empty() && sym != "*" && sym.bytes().all(is_ident_continue_byte) {
                        let joined = if base.ends_with('.') {
                            format!("{base}{sym}")
                        } else {
                            format!("{base}.{sym}")
                        };
                        push_unique(&mut out.import_paths, joined);
                    }
                }
            }
        }
    }
}

fn extract_go(raw: &str, out: &mut ExtractedFileSymbols) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, LanguageKind::Go, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                i += 1;
            }
            if raw.get(start..i) == Some("import") {
                let mut next = skip_ws_and_comments(raw, i, LanguageKind::Go);
                if bytes.get(next).copied() == Some(b'(') {
                    next += 1;
                    while next < bytes.len() && bytes.get(next).copied() != Some(b')') {
                        if let Some(after) = skip_non_code_at(raw, next, LanguageKind::Go, None) {
                            if bytes.get(next).copied() == Some(b'"')
                                && let Some(inner) = raw.get(next + 1..after.saturating_sub(1))
                            {
                                push_unique(&mut out.import_paths, inner.to_owned());
                            }
                            next = after;
                            continue;
                        }
                        next += 1;
                    }
                    i = (next + 1).min(bytes.len());
                    prev_sig = Some(b')');
                    continue;
                }
                if let Some((spec, end)) = read_js_string_literal(raw, next) {
                    push_unique(&mut out.import_paths, spec.to_owned());
                    i = end;
                    prev_sig = Some(b'0');
                    continue;
                }
            }
            prev_sig = Some(b'a');
            continue;
        }
        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
}

#[inline]
fn contains_triple_quote(s: &str, q: u8) -> bool {
    let needle = if q == b'"' { "\"\"\"" } else { "'''" };
    s.contains(needle)
}

#[inline]
fn is_valid_py_module(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| is_ident_continue_byte(b) || b == b'.')
}

#[inline]
fn is_pascal_type_ident(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() >= 2
        && bytes.first().is_some_and(u8::is_ascii_uppercase)
        && bytes.iter().any(u8::is_ascii_lowercase)
}

fn skip_ws_and_comments(raw: &str, mut i: usize, lang: LanguageKind) -> usize {
    let bytes = raw.as_bytes();
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/'
            && matches!(bytes.get(i + 1).copied(), Some(b'/' | b'*'))
            && let Some(after) = skip_non_code_at(raw, i, lang, None)
        {
            i = after;
            continue;
        }
        break;
    }
    i
}

fn read_ident(raw: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = raw.as_bytes();
    if !bytes.get(start).copied().is_some_and(is_ident_start_byte) {
        return None;
    }
    let mut i = start + 1;
    while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
        i += 1;
    }
    Some((raw.get(start..i)?, i))
}

fn read_dotted_ident(raw: &str, start: usize) -> Option<(String, usize)> {
    let (first, mut i) = read_ident(raw, start)?;
    let bytes = raw.as_bytes();
    let mut out = first.to_owned();
    while bytes.get(i).copied() == Some(b'.') {
        let Some((seg, next_i)) = read_ident(raw, i + 1) else {
            break;
        };
        out.push('.');
        out.push_str(seg);
        i = next_i;
    }
    Some((out, i))
}

fn read_dotted_ident_with_star(raw: &str, start: usize) -> Option<(String, usize)> {
    let (mut base, mut i) = read_dotted_ident(raw, start)?;
    let bytes = raw.as_bytes();
    if bytes.get(i).copied() == Some(b'.') && bytes.get(i + 1).copied() == Some(b'*') {
        base.push_str(".*");
        i += 2;
    }
    Some((base, i))
}

#[inline]
fn push_unique(vec: &mut Vec<String>, val: String) {
    if !val.is_empty() && !vec.iter().any(|existing| existing == &val) {
        vec.push(val);
    }
}
