use core::shared_kernel::fs::file_kind::split_file_name_and_ext;

const MAX_TEMPLATE_STACK: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LanguageKind {
    Rust,
    CSharp,
    JavaKotlin,
    JsTs,
    Go,
    CppLike,
    Python,
    #[default]
    Passthrough,
}

impl LanguageKind {
    #[inline]
    pub(crate) fn from_path(rel_path: &str) -> Self {
        let (_, Some(ext)) = split_file_name_and_ext(rel_path) else {
            return Self::Passthrough;
        };
        if ext.eq_ignore_ascii_case("rs") {
            Self::Rust
        } else if ext.eq_ignore_ascii_case("cs") {
            Self::CSharp
        } else if ext.eq_ignore_ascii_case("java")
            || ext.eq_ignore_ascii_case("kt")
            || ext.eq_ignore_ascii_case("kts")
        {
            Self::JavaKotlin
        } else if ext.eq_ignore_ascii_case("ts")
            || ext.eq_ignore_ascii_case("tsx")
            || ext.eq_ignore_ascii_case("js")
            || ext.eq_ignore_ascii_case("jsx")
            || ext.eq_ignore_ascii_case("mts")
            || ext.eq_ignore_ascii_case("cts")
            || ext.eq_ignore_ascii_case("mjs")
            || ext.eq_ignore_ascii_case("cjs")
        {
            Self::JsTs
        } else if ext.eq_ignore_ascii_case("go") {
            Self::Go
        } else if ext.eq_ignore_ascii_case("py")
            || ext.eq_ignore_ascii_case("pyi")
            || ext.eq_ignore_ascii_case("pyw")
        {
            Self::Python
        } else if ext.eq_ignore_ascii_case("c")
            || ext.eq_ignore_ascii_case("h")
            || ext.eq_ignore_ascii_case("cpp")
            || ext.eq_ignore_ascii_case("cc")
            || ext.eq_ignore_ascii_case("cxx")
            || ext.eq_ignore_ascii_case("hpp")
            || ext.eq_ignore_ascii_case("hh")
            || ext.eq_ignore_ascii_case("swift")
            || ext.eq_ignore_ascii_case("dart")
            || ext.eq_ignore_ascii_case("scala")
            || ext.eq_ignore_ascii_case("php")
            || ext.eq_ignore_ascii_case("zig")
        {
            Self::CppLike
        } else {
            Self::Passthrough
        }
    }

    #[inline]
    pub(crate) const fn supports_nested_block_comments(self) -> bool {
        matches!(self, Self::Rust | Self::JavaKotlin)
    }
}

#[inline]
pub(crate) const fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

#[inline]
pub(crate) const fn is_ident_continue_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Если в позиции `pos` начинается комментарий, строка, raw/verbatim-строка,
/// template literal, char-литерал или JS-регулярка — возвращает байтовое смещение
/// сразу после конца конструкции. Всегда гарантирует строгий прогресс (`next > pos`).
pub(crate) fn skip_non_code_at(
    raw: &str,
    pos: usize,
    lang: LanguageKind,
    prev_sig_byte: Option<u8>,
) -> Option<usize> {
    let bytes = raw.as_bytes();
    let b = bytes.get(pos).copied()?;
    let next = bytes.get(pos + 1).copied();

    if b == b'/' {
        if next == Some(b'/') {
            return Some(skip_line_comment(bytes, pos + 2));
        }
        if next == Some(b'*') {
            return Some(skip_block_comment(bytes, pos + 2, lang.supports_nested_block_comments()));
        }
        if lang == LanguageKind::JsTs
            && can_precede_js_regex(prev_sig_byte)
            && let Some(end) = skip_js_regex_literal(bytes, pos)
        {
            return Some(end);
        }
        return None;
    }

    if b == b'"' {
        if matches!(lang, LanguageKind::CSharp | LanguageKind::JavaKotlin | LanguageKind::CppLike)
            && next == Some(b'"')
            && bytes.get(pos + 2).copied() == Some(b'"')
        {
            return Some(skip_triple_or_more_double_quotes(bytes, pos));
        }
        return Some(skip_quoted_string(bytes, pos, b'"'));
    }

    if b == b'\'' {
        if lang == LanguageKind::Rust {
            return skip_rust_char_literal(raw, pos);
        }
        return Some(skip_quoted_string(bytes, pos, b'\''));
    }

    if b == b'`' {
        if lang == LanguageKind::JsTs {
            return Some(skip_js_template_literal(raw, pos));
        }
        if lang == LanguageKind::Go {
            return Some(skip_raw_backtick_string(bytes, pos));
        }
    }

    if lang == LanguageKind::Rust
        && matches!(b, b'r' | b'b' | b'c')
        && let Some(end) = skip_rust_raw_string(bytes, pos)
    {
        return Some(end);
    }

    if lang == LanguageKind::CSharp
        && matches!(b, b'@' | b'$')
        && let Some(end) = skip_csharp_verbatim_string(bytes, pos)
    {
        return Some(end);
    }

    None
}

/// Ищет парную закрывающую `}` для `{` в позиции `open_brace`,
/// пропуская все комментарии и строковые литералы.
/// Возвращает `(end_exclusive, was_closed)`.
pub(crate) fn find_matching_brace(
    raw: &str,
    open_brace: usize,
    lang: LanguageKind,
) -> (usize, bool) {
    let bytes = raw.as_bytes();
    let mut i = open_brace.saturating_add(1);
    let mut depth = 1_usize;
    let mut prev_sig: Option<u8> = Some(b'{');

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        match b {
            b'{' => {
                depth = depth.saturating_add(1);
                prev_sig = Some(b'{');
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                prev_sig = Some(b'}');
                if depth == 0 {
                    return (i + 1, true);
                }
            }
            _ => {
                if !b.is_ascii_whitespace() {
                    prev_sig = Some(b);
                }
            }
        }
        i += 1;
    }

    (bytes.len(), false)
}

/// Ищет конец expression-bodied тела после `=>` (до `;`, `,` или закрывающей `}` контейнера
/// на нулевой глубине скобок).
pub(crate) fn find_expr_body_end(raw: &str, start: usize, lang: LanguageKind) -> usize {
    let bytes = raw.as_bytes();
    let mut i = start;
    let mut paren_depth = 0_usize;
    let mut bracket_depth = 0_usize;
    let mut brace_depth = 0_usize;
    let mut prev_sig: Option<u8> = Some(b'>');

    while i < bytes.len() {
        if let Some(after) = skip_non_code_at(raw, i, lang, prev_sig) {
            i = after;
            prev_sig = Some(b'0');
            continue;
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        match b {
            b'(' => paren_depth = paren_depth.saturating_add(1),
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth = bracket_depth.saturating_add(1),
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => {
                if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
                    return i;
                }
                brace_depth = brace_depth.saturating_sub(1);
            }
            b';' | b',' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                return i;
            }
            b'\n'
                if lang == LanguageKind::JsTs
                    && paren_depth == 0
                    && bracket_depth == 0
                    && brace_depth == 0
                    && next_line_starts_top_js_stmt(raw, i + 1) =>
            {
                return i;
            }
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            prev_sig = Some(b);
        }
        i += 1;
    }

    bytes.len()
}

#[inline]
fn next_line_starts_top_js_stmt(raw: &str, after_nl: usize) -> bool {
    let rest = raw.get(after_nl..).unwrap_or("").trim_start_matches([' ', '\t']);
    rest.starts_with("export ")
        || rest.starts_with("import ")
        || rest.starts_with("const ")
        || rest.starts_with("let ")
        || rest.starts_with("var ")
        || rest.starts_with("function ")
        || rest.starts_with("async function ")
        || rest.starts_with("class ")
        || rest.starts_with("interface ")
        || rest.starts_with("type ")
}

#[inline]
fn skip_line_comment(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some(&b) = bytes.get(i) {
        if b == b'\n' {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_block_comment(bytes: &[u8], from: usize, nested: bool) -> usize {
    let mut i = from;
    let mut depth = 1_usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        let next = bytes.get(i + 1).copied();
        if nested && b == b'/' && next == Some(b'*') {
            depth = depth.saturating_add(1);
            i += 2;
            continue;
        }
        if b == b'*' && next == Some(b'/') {
            depth = depth.saturating_sub(1);
            i += 2;
            if depth == 0 {
                return i;
            }
            continue;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_quoted_string(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == quote {
            return i + 1;
        }
        if b == b'\n' && quote == b'\'' {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_raw_backtick_string(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'`' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_triple_or_more_double_quotes(bytes: &[u8], start: usize) -> usize {
    let mut quote_count = 0_usize;
    while bytes.get(start + quote_count).copied() == Some(b'"') {
        quote_count += 1;
    }
    let mut i = start + quote_count;
    while i < bytes.len() {
        if bytes.get(i).copied() == Some(b'\\') {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes.get(i).copied() == Some(b'"') {
            let mut run = 0_usize;
            while bytes.get(i + run).copied() == Some(b'"') {
                run += 1;
            }
            if run >= quote_count {
                return i + quote_count;
            }
            i += run;
            continue;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_rust_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    if start > 0 && bytes.get(start - 1).copied().is_some_and(is_ident_continue_byte) {
        return None;
    }
    let mut i = start;
    if matches!(bytes.get(i).copied(), Some(b'b' | b'c')) {
        i += 1;
    }
    if bytes.get(i).copied() != Some(b'r') {
        return None;
    }
    i += 1;

    let mut hashes = 0_usize;
    while bytes.get(i).copied() == Some(b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i).copied() != Some(b'"') {
        return None;
    }
    i += 1;

    while i < bytes.len() {
        if bytes.get(i).copied() == Some(b'"') {
            let mut matched_hashes = 0_usize;
            while matched_hashes < hashes
                && bytes.get(i + 1 + matched_hashes).copied() == Some(b'#')
            {
                matched_hashes += 1;
            }
            if matched_hashes == hashes {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

fn skip_csharp_verbatim_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    let first = bytes.get(i).copied()?;
    let second = bytes.get(i + 1).copied();
    let third = bytes.get(i + 2).copied();

    if (first == b'@' && second == Some(b'"'))
        || ((first == b'$' && second == Some(b'@') || first == b'@' && second == Some(b'$'))
            && third == Some(b'"'))
    {
        i += if first == b'@' && second == Some(b'"') { 2 } else { 3 };
        while i < bytes.len() {
            if bytes.get(i).copied() == Some(b'"') {
                if bytes.get(i + 1).copied() == Some(b'"') {
                    i += 2;
                    continue;
                }
                return Some(i + 1);
            }
            i += 1;
        }
        return Some(bytes.len());
    }
    None
}

fn skip_rust_char_literal(raw: &str, start: usize) -> Option<usize> {
    let bytes = raw.as_bytes();
    let after_open = start + 1;
    let next = bytes.get(after_open).copied()?;

    if next == b'\\' {
        let mut i = after_open + 2;
        while let Some(&b) = bytes.get(i) {
            if b == b'\'' {
                return Some(i + 1);
            }
            if b == b'\n' || i - start > 16 {
                return None;
            }
            i += 1;
        }
        return None;
    }

    if next == b'\'' || next == b'\n' {
        return None;
    }

    let tail = raw.get(after_open..)?;
    let ch = tail.chars().next()?;
    let close_pos = after_open + ch.len_utf8();
    if bytes.get(close_pos).copied() == Some(b'\'') { Some(close_pos + 1) } else { None }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TemplateFrame {
    Text,
    Interpolation(u16),
}

fn skip_js_template_literal(raw: &str, start_tick: usize) -> usize {
    let bytes = raw.as_bytes();
    let mut stack = [TemplateFrame::Text; MAX_TEMPLATE_STACK];
    let mut stack_len = 1_usize;
    let mut i = start_tick + 1;
    let mut prev_sig: Option<u8> = Some(b'{');

    while i < bytes.len() && stack_len > 0 {
        let top = stack.get(stack_len - 1).copied().unwrap_or(TemplateFrame::Text);
        match top {
            TemplateFrame::Text => {
                let b = bytes.get(i).copied().unwrap_or(0);
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if b == b'`' {
                    stack_len -= 1;
                    i += 1;
                } else if b == b'$' && bytes.get(i + 1).copied() == Some(b'{') {
                    if let Some(slot) = stack.get_mut(stack_len) {
                        *slot = TemplateFrame::Interpolation(1);
                        stack_len += 1;
                    }
                    i += 2;
                    prev_sig = Some(b'{');
                } else {
                    i += 1;
                }
            }
            TemplateFrame::Interpolation(depth) => {
                let b = bytes.get(i).copied().unwrap_or(0);
                if b == b'`' {
                    if let Some(slot) = stack.get_mut(stack_len) {
                        *slot = TemplateFrame::Text;
                        stack_len += 1;
                    }
                    i += 1;
                    continue;
                }
                if b != b'`'
                    && let Some(after) = skip_non_code_at(raw, i, LanguageKind::JsTs, prev_sig)
                {
                    i = after;
                    prev_sig = Some(b'0');
                    continue;
                }
                match b {
                    b'{' => {
                        if let Some(slot) = stack.get_mut(stack_len - 1) {
                            *slot = TemplateFrame::Interpolation(depth.saturating_add(1));
                        }
                        prev_sig = Some(b'{');
                    }
                    b'}' => {
                        if depth <= 1 {
                            stack_len -= 1;
                        } else if let Some(slot) = stack.get_mut(stack_len - 1) {
                            *slot = TemplateFrame::Interpolation(depth - 1);
                        }
                        prev_sig = Some(b'}');
                    }
                    _ => {
                        if !b.is_ascii_whitespace() {
                            prev_sig = Some(b);
                        }
                    }
                }
                i += 1;
            }
        }
    }

    i.min(bytes.len())
}

#[inline]
const fn can_precede_js_regex(prev_sig: Option<u8>) -> bool {
    matches!(
        prev_sig,
        None | Some(
            b'=' | b'(' | b'[' | b',' | b':' | b';' | b'!' | b'&' | b'|' | b'?' | b'{' | b'}'
        )
    )
}

fn skip_js_regex_literal(bytes: &[u8], start_slash: usize) -> Option<usize> {
    let mut i = start_slash + 1;
    let mut in_class = false;
    while let Some(&b) = bytes.get(i) {
        if b == b'\n' || b == b'\r' {
            return None;
        }
        if b == b'\\' {
            i += 2;
            continue;
        }
        if in_class {
            if b == b']' {
                in_class = false;
            }
            i += 1;
            continue;
        }
        if b == b'[' {
            in_class = true;
            i += 1;
            continue;
        }
        if b == b'/' {
            i += 1;
            while bytes.get(i).copied().is_some_and(|f| f.is_ascii_alphabetic()) {
                i += 1;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}
