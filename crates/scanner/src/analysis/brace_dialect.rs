use core::packing::ports::analyzer::SkeletonSink;

use super::lexer_fsm::{
    LanguageKind, find_expr_body_end, find_matching_brace, is_ident_continue_byte,
    is_ident_start_byte, skip_non_code_at,
};

const MAX_CONTAINER_STACK: usize = 64;
const COLLAPSED_BRACE_FULL: &str = "{ /* ... */ }";
const COLLAPSED_BRACE_SHORT: &str = "{ ... }";
const COLLAPSED_EXPR: &str = "/* ... */";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BraceAction {
    EnterContainer,
    CollapseBody,
}

#[derive(Debug, Clone, Copy, Default)]
struct HeaderSummary<'a> {
    first_decl_keyword: Option<&'a str>,
    second_decl_keyword: Option<&'a str>,
    has_top_paren: bool,
    ends_with_arrow: bool,
    has_equals_before_arrow: bool,
    is_csharp_accessor: bool,
    is_static_init_block: bool,
}

pub(crate) fn write_brace_skeleton<S: SkeletonSink>(raw: &str, lang: LanguageKind, sink: &mut S) {
    let bytes = raw.as_bytes();
    let mut i = 0_usize;
    let mut last_emit = 0_usize;
    let mut stmt_start = 0_usize;
    let mut container_depth = 0_usize;
    let mut paren_depth = 0_usize;
    let mut bracket_depth = 0_usize;
    let mut prev_sig: Option<u8> = None;

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);

        match b {
            b'(' => {
                paren_depth = paren_depth.saturating_add(1);
                prev_sig = Some(b'(');
                i += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                prev_sig = Some(b')');
                i += 1;
            }
            b'[' => {
                bracket_depth = bracket_depth.saturating_add(1);
                prev_sig = Some(b'[');
                i += 1;
            }
            b']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                prev_sig = Some(b']');
                i += 1;
            }
            b';' if paren_depth == 0 && bracket_depth == 0 => {
                prev_sig = Some(b';');
                i += 1;
                stmt_start = i;
            }
            b'=' if paren_depth == 0
                && bracket_depth == 0
                && bytes.get(i + 1).copied() == Some(b'>') =>
            {
                if let Some(next_pos) =
                    try_collapse_expression_arrow(raw, stmt_start, i, lang, &mut last_emit, sink)
                {
                    i = next_pos;
                    prev_sig = Some(b'0');
                    if bytes.get(i).copied() == Some(b';') {
                        stmt_start = i + 1;
                    }
                    continue;
                }
                prev_sig = Some(b'>');
                i += 2;
            }
            b'{' if paren_depth == 0 && bracket_depth == 0 => {
                let header = raw.get(stmt_start..i).unwrap_or("");
                let action = classify_brace_header(header, lang);
                match action {
                    BraceAction::EnterContainer if container_depth < MAX_CONTAINER_STACK => {
                        container_depth += 1;
                        prev_sig = Some(b'{');
                        i += 1;
                        stmt_start = i;
                    }
                    BraceAction::EnterContainer | BraceAction::CollapseBody => {
                        if let Some(prefix) = raw.get(last_emit..i) {
                            sink.push_str(prefix);
                        }
                        let (close_end, was_closed) = find_matching_brace(raw, i, lang);
                        emit_collapsed_brace(raw, i, close_end, was_closed, sink);
                        last_emit = close_end;
                        i = close_end;
                        stmt_start = close_end;
                        prev_sig = Some(b'}');
                    }
                }
            }
            b'}' if paren_depth == 0 && bracket_depth == 0 => {
                container_depth = container_depth.saturating_sub(1);
                prev_sig = Some(b'}');
                i += 1;
                stmt_start = i;
            }
            _ => {
                if !b.is_ascii_whitespace() {
                    prev_sig = Some(b);
                }
                i += 1;
            }
        }
    }

    if let Some(tail) = raw.get(last_emit..) {
        sink.push_str(tail);
    }
}

fn try_collapse_expression_arrow<S: SkeletonSink>(
    raw: &str,
    stmt_start: usize,
    arrow_pos: usize,
    lang: LanguageKind,
    last_emit: &mut usize,
    sink: &mut S,
) -> Option<usize> {
    if !matches!(lang, LanguageKind::CSharp | LanguageKind::JsTs | LanguageKind::CppLike) {
        return None;
    }

    let bytes = raw.as_bytes();
    let mut after_arrow = arrow_pos + 2;
    while bytes.get(after_arrow).copied().is_some_and(|b| b.is_ascii_whitespace()) {
        after_arrow += 1;
    }
    if bytes.get(after_arrow).copied() == Some(b'{') {
        return None;
    }

    let header = raw.get(stmt_start..arrow_pos).unwrap_or("");
    let summary = inspect_header(header, lang);

    if matches!(
        summary.first_decl_keyword,
        Some("type" | "interface" | "struct" | "enum" | "trait")
    ) {
        return None;
    }

    let is_expr_fn = match lang {
        LanguageKind::CSharp => {
            summary.has_top_paren
                || matches!(
                    summary.first_decl_keyword,
                    Some("get" | "set" | "init" | "add" | "remove")
                )
                || summary.first_decl_keyword.is_some()
        }
        LanguageKind::JsTs => summary.has_top_paren || summary.has_equals_before_arrow,
        _ => summary.has_top_paren,
    };

    if !is_expr_fn {
        return None;
    }

    let expr_end = find_expr_body_end(raw, after_arrow, lang);
    let expr_len = expr_end.saturating_sub(after_arrow);
    if expr_len < COLLAPSED_EXPR.len() {
        return None;
    }

    if let Some(prefix) = raw.get(*last_emit..after_arrow) {
        sink.push_str(prefix);
    }
    sink.push_str(COLLAPSED_EXPR);
    *last_emit = expr_end;
    Some(expr_end)
}

fn emit_collapsed_brace<S: SkeletonSink>(
    raw: &str,
    open_brace: usize,
    close_end: usize,
    was_closed: bool,
    sink: &mut S,
) {
    let span_len = close_end.saturating_sub(open_brace);
    if !was_closed {
        if span_len >= COLLAPSED_BRACE_FULL.len() {
            sink.push_str(COLLAPSED_BRACE_FULL);
        } else if span_len >= COLLAPSED_BRACE_SHORT.len() {
            sink.push_str(COLLAPSED_BRACE_SHORT);
        } else if span_len >= 2 {
            sink.push_str("{}");
        } else if span_len == 1 {
            sink.push_char('{');
        }
        return;
    }

    let inner = raw.get(open_brace + 1..close_end.saturating_sub(1)).unwrap_or("");
    if inner.trim().is_empty() {
        sink.push_str("{}");
    } else if span_len >= COLLAPSED_BRACE_FULL.len() {
        sink.push_str(COLLAPSED_BRACE_FULL);
    } else if span_len >= COLLAPSED_BRACE_SHORT.len() {
        sink.push_str(COLLAPSED_BRACE_SHORT);
    } else {
        sink.push_str("{}");
    }
}

fn classify_brace_header(header: &str, lang: LanguageKind) -> BraceAction {
    let summary = inspect_header(header, lang);

    if summary.ends_with_arrow {
        return BraceAction::CollapseBody;
    }

    if let Some(kw) = summary.first_decl_keyword {
        if is_function_keyword(kw, lang) {
            return BraceAction::CollapseBody;
        }
        if is_container_keyword(kw, lang) {
            return BraceAction::EnterContainer;
        }
        if lang == LanguageKind::Go
            && kw == "type"
            && matches!(summary.second_decl_keyword, Some("struct" | "interface"))
        {
            return BraceAction::EnterContainer;
        }
        if lang == LanguageKind::Rust && kw == "macro_rules" {
            return BraceAction::CollapseBody;
        }
    }

    if summary.is_csharp_accessor || summary.is_static_init_block || summary.has_top_paren {
        return BraceAction::CollapseBody;
    }

    BraceAction::EnterContainer
}

fn try_skip_header_annotation(
    header: &str,
    pos: usize,
    b: u8,
    lang: LanguageKind,
) -> Option<(usize, u8)> {
    if lang == LanguageKind::Rust && b == b'#' {
        return Some((skip_rust_attribute(header, pos), b']'));
    }
    if lang == LanguageKind::CSharp && b == b'[' {
        return Some((skip_bracket_group(header, pos, lang), b']'));
    }
    if matches!(lang, LanguageKind::JavaKotlin | LanguageKind::JsTs) && b == b'@' {
        return Some((skip_decorator(header, pos, lang), b')'));
    }
    None
}

fn try_step_header_delimiter(
    b: u8,
    paren_depth: &mut usize,
    bracket_depth: &mut usize,
    angle_depth: &mut usize,
    summary: &mut HeaderSummary<'_>,
) -> bool {
    match b {
        b'(' => {
            if *paren_depth == 0 && *bracket_depth == 0 && *angle_depth == 0 {
                summary.has_top_paren = true;
            }
            *paren_depth = paren_depth.saturating_add(1);
            true
        }
        b')' => {
            *paren_depth = paren_depth.saturating_sub(1);
            true
        }
        b'[' => {
            *bracket_depth = bracket_depth.saturating_add(1);
            true
        }
        b']' => {
            *bracket_depth = bracket_depth.saturating_sub(1);
            true
        }
        b'<' if *paren_depth == 0 && *bracket_depth == 0 => {
            *angle_depth = angle_depth.saturating_add(1);
            true
        }
        b'>' if *paren_depth == 0 && *bracket_depth == 0 && *angle_depth > 0 => {
            *angle_depth = angle_depth.saturating_sub(1);
            true
        }
        _ => false,
    }
}

fn inspect_header(header: &str, lang: LanguageKind) -> HeaderSummary<'_> {
    let bytes = header.as_bytes();
    let mut i = 0_usize;
    let mut paren_depth = 0_usize;
    let mut bracket_depth = 0_usize;
    let mut angle_depth = 0_usize;
    let mut prev_sig: Option<u8> = None;

    let mut summary = HeaderSummary::default();
    let mut saw_static = false;
    let mut non_modifier_words = 0_usize;
    let mut last_two = (0_u8, 0_u8);

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(header, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }

        let b = bytes.get(i).copied().unwrap_or(0);
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if paren_depth == 0
            && bracket_depth == 0
            && angle_depth == 0
            && let Some((after, sig)) = try_skip_header_annotation(header, i, b, lang)
        {
            i = after;
            prev_sig = Some(sig);
            continue;
        }

        if try_step_header_delimiter(
            b,
            &mut paren_depth,
            &mut bracket_depth,
            &mut angle_depth,
            &mut summary,
        ) {
            i += 1;
            prev_sig = Some(b);
            last_two = (last_two.1, b);
            continue;
        }

        match b {
            _ if is_ident_start_byte(b)
                && paren_depth == 0
                && bracket_depth == 0
                && angle_depth == 0 =>
            {
                let start = i;
                i += 1;
                while bytes.get(i).copied().is_some_and(is_ident_continue_byte) {
                    i += 1;
                }
                let word = header.get(start..i).unwrap_or("");
                if word == "static" {
                    saw_static = true;
                }
                if lang == LanguageKind::Rust && word == "pub" {
                    let mut after_pub = i;
                    while bytes.get(after_pub).copied().is_some_and(|c| c.is_ascii_whitespace()) {
                        after_pub += 1;
                    }
                    if bytes.get(after_pub).copied() == Some(b'(') {
                        i = skip_paren_group(header, after_pub, lang);
                        prev_sig = Some(b')');
                        last_two = (last_two.1, b')');
                        continue;
                    }
                }
                if !is_modifier_keyword(word, lang) {
                    non_modifier_words += 1;
                    if summary.first_decl_keyword.is_none() {
                        summary.first_decl_keyword = Some(word);
                    } else if summary.second_decl_keyword.is_none() && word != "where" {
                        summary.second_decl_keyword = Some(word);
                    }
                }
                prev_sig = Some(b);
                last_two = (last_two.1, b);
                continue;
            }
            _ => {
                if b == b'='
                    && paren_depth == 0
                    && bracket_depth == 0
                    && bytes.get(i + 1).copied() != Some(b'>')
                    && bytes.get(i + 1).copied() != Some(b'=')
                {
                    summary.has_equals_before_arrow = true;
                }
                i += 1;
            }
        }

        prev_sig = Some(b);
        last_two = (last_two.1, b);
    }

    summary.ends_with_arrow = last_two == (b'=', b'>');
    summary.is_static_init_block = saw_static && non_modifier_words == 0 && !summary.has_top_paren;
    summary.is_csharp_accessor = lang == LanguageKind::CSharp
        && non_modifier_words == 1
        && matches!(summary.first_decl_keyword, Some("get" | "set" | "init" | "add" | "remove"));

    summary
}

#[inline]
fn is_modifier_keyword(word: &str, lang: LanguageKind) -> bool {
    match word {
        "pub" | "public" | "private" | "protected" | "internal" | "export" | "default"
        | "declare" | "abstract" | "sealed" | "static" | "final" | "readonly" | "partial"
        | "virtual" | "override" | "async" | "unsafe" | "inline" | "open" | "data" | "inner"
        | "new" | "suspend" | "operator" | "synchronized" | "native" | "strictfp" | "ref"
        | "constexpr" | "friend" | "explicit" | "mutable" => true,
        "const" => lang == LanguageKind::Rust || lang == LanguageKind::CppLike,
        "extern" => lang != LanguageKind::Rust,
        _ => false,
    }
}

#[inline]
fn is_function_keyword(word: &str, lang: LanguageKind) -> bool {
    match lang {
        LanguageKind::Rust => word == "fn",
        LanguageKind::Go => word == "func",
        LanguageKind::JsTs => word == "function",
        LanguageKind::JavaKotlin => word == "fun",
        LanguageKind::CppLike => word == "func" || word == "function" || word == "fn",
        _ => false,
    }
}

#[inline]
fn is_container_keyword(word: &str, lang: LanguageKind) -> bool {
    match lang {
        LanguageKind::Rust => {
            matches!(word, "mod" | "impl" | "trait" | "struct" | "enum" | "union" | "extern")
        }
        LanguageKind::CSharp => {
            matches!(word, "namespace" | "class" | "struct" | "record" | "interface" | "enum")
        }
        LanguageKind::JavaKotlin => {
            matches!(word, "class" | "interface" | "enum" | "record" | "object" | "companion")
        }
        LanguageKind::JsTs => {
            matches!(word, "class" | "interface" | "enum" | "namespace" | "module")
        }
        LanguageKind::CppLike => {
            matches!(
                word,
                "namespace"
                    | "class"
                    | "struct"
                    | "enum"
                    | "union"
                    | "protocol"
                    | "extension"
                    | "trait"
                    | "object"
            )
        }
        _ => false,
    }
}

fn skip_rust_attribute(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if bytes.get(i).copied() == Some(b'!') {
        i += 1;
    }
    while bytes.get(i).copied().is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    if bytes.get(i).copied() == Some(b'[') {
        skip_bracket_group(text, i, LanguageKind::Rust)
    } else {
        start + 1
    }
}

fn skip_bracket_group(text: &str, start: usize, lang: LanguageKind) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    let mut depth = 1_usize;
    let mut prev_sig = Some(b'[');
    while i < bytes.len() && depth > 0 {
        if let Some(after) = skip_non_code_at(text, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth -= 1;
        }
        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
    i
}

fn skip_paren_group(text: &str, start: usize, lang: LanguageKind) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    let mut depth = 1_usize;
    let mut prev_sig = Some(b'(');
    while i < bytes.len() && depth > 0 {
        if let Some(after) = skip_non_code_at(text, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
        }
        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }
    i
}

fn skip_decorator(text: &str, start: usize, lang: LanguageKind) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while bytes.get(i).copied().is_some_and(|b| is_ident_continue_byte(b) || b == b'.') {
        i += 1;
    }
    let mut probe = i;
    while bytes.get(probe).copied().is_some_and(|b| b.is_ascii_whitespace()) {
        probe += 1;
    }
    if bytes.get(probe).copied() == Some(b'(') { skip_paren_group(text, probe, lang) } else { i }
}
