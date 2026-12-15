use core::packing::ports::analyzer::SkeletonSink;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TripleQuote {
    Double,
    Single,
}

impl TripleQuote {
    #[inline]
    const fn byte(self) -> u8 {
        match self {
            Self::Double => b'"',
            Self::Single => b'\'',
        }
    }
}

pub(crate) fn write_python_skeleton<S: SkeletonSink>(raw: &str, sink: &mut S) {
    let mut triple_quote: Option<TripleQuote> = None;
    let mut in_def_header = false;
    let mut header_paren_depth = 0_i32;
    let mut active_def_indent = 0_usize;

    let mut skip_body_indent: Option<usize> = None;
    let mut skipped_body_bytes = 0_usize;
    let mut skipped_indent_ws: Option<&str> = None;
    let mut skipped_had_crlf = false;

    for line in raw.split_inclusive('\n') {
        let (indent_ws, indent_cols, rest) = split_leading_indent(line);
        let trimmed = rest.trim();

        if let Some(def_indent) = skip_body_indent {
            if triple_quote.is_some() || trimmed.is_empty() || indent_cols > def_indent {
                if !trimmed.is_empty() && skipped_indent_ws.is_none() {
                    skipped_indent_ws = Some(indent_ws);
                }
                if line.ends_with("\r\n") {
                    skipped_had_crlf = true;
                }
                skipped_body_bytes += line.len();
                update_python_triple_quote(rest, &mut triple_quote);
                continue;
            }

            flush_skipped_python_body(
                skipped_indent_ws,
                skipped_body_bytes,
                skipped_had_crlf,
                sink,
            );
            skip_body_indent = None;
            skipped_body_bytes = 0;
            skipped_indent_ws = None;
            skipped_had_crlf = false;
        }

        if triple_quote.is_some() {
            sink.push_str(line);
            update_python_triple_quote(rest, &mut triple_quote);
            continue;
        }

        if in_def_header {
            sink.push_str(line);
            let ends_colon = scan_python_sig_line(rest, &mut header_paren_depth, &mut triple_quote);
            if header_paren_depth <= 0 && ends_colon {
                in_def_header = false;
                skip_body_indent = Some(active_def_indent);
            }
            continue;
        }

        if is_python_def_line(rest) {
            let mut depth = 0_i32;
            let mut local_tq = triple_quote;
            if let Some(colon_pos) = find_inline_def_body_colon(rest, &mut depth, &mut local_tq) {
                triple_quote = local_tq;
                let after_colon = rest.get(colon_pos + 1..).unwrap_or("");
                let line_ending = if line.ends_with("\r\n") {
                    "\r\n"
                } else if line.ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                let body_part = after_colon.trim_end_matches(['\r', '\n']);
                if body_part.trim().is_empty() || body_part.trim_start().starts_with('#') {
                    sink.push_str(line);
                    skip_body_indent = Some(indent_cols);
                } else if body_part.len() >= 4 {
                    sink.push_str(indent_ws);
                    sink.push_str(rest.get(..=colon_pos).unwrap_or(rest));
                    sink.push_str(" ...");
                    sink.push_str(line_ending);
                } else {
                    sink.push_str(line);
                }
            } else {
                sink.push_str(line);
                triple_quote = local_tq;
                if depth > 0 {
                    in_def_header = true;
                    header_paren_depth = depth;
                    active_def_indent = indent_cols;
                }
            }
            continue;
        }

        sink.push_str(line);
        update_python_triple_quote(rest, &mut triple_quote);
    }

    if skip_body_indent.is_some() && skipped_body_bytes > 0 {
        flush_skipped_python_body(skipped_indent_ws, skipped_body_bytes, skipped_had_crlf, sink);
    }
}

fn flush_skipped_python_body<S: SkeletonSink>(
    indent_ws: Option<&str>,
    skipped_bytes: usize,
    use_crlf: bool,
    sink: &mut S,
) {
    let eol = if use_crlf { "\r\n" } else { "\n" };
    let ws = indent_ws.unwrap_or("    ");
    if ws.len() + 3 + eol.len() <= skipped_bytes {
        sink.push_str(ws);
        sink.push_str("...");
        sink.push_str(eol);
    } else if 3 + eol.len() <= skipped_bytes {
        sink.push_str("...");
        sink.push_str(eol);
    }
}

#[inline]
fn split_leading_indent(line: &str) -> (&str, usize, &str) {
    let bytes = line.as_bytes();
    let mut byte_len = 0_usize;
    let mut cols = 0_usize;
    while let Some(&b) = bytes.get(byte_len) {
        match b {
            b' ' => {
                byte_len += 1;
                cols += 1;
            }
            b'\t' => {
                byte_len += 1;
                cols += 4;
            }
            _ => break,
        }
    }
    (line.get(..byte_len).unwrap_or(""), cols, line.get(byte_len..).unwrap_or(line))
}

#[inline]
fn is_python_def_line(rest: &str) -> bool {
    rest.starts_with("def ")
        || rest.starts_with("def\t")
        || rest.starts_with("async def ")
        || rest.starts_with("async def\t")
}

fn find_inline_def_body_colon(
    rest: &str,
    paren_depth: &mut i32,
    triple_quote: &mut Option<TripleQuote>,
) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0_usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if let Some(tq) = *triple_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == tq.byte()
                && bytes.get(i + 1).copied() == Some(tq.byte())
                && bytes.get(i + 2).copied() == Some(tq.byte())
            {
                *triple_quote = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'#' {
            break;
        }
        if (b == b'"' || b == b'\'')
            && bytes.get(i + 1).copied() == Some(b)
            && bytes.get(i + 2).copied() == Some(b)
        {
            *triple_quote = Some(if b == b'"' { TripleQuote::Double } else { TripleQuote::Single });
            i += 3;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => *paren_depth += 1,
            b')' | b']' | b'}' => *paren_depth -= 1,
            b':' if *paren_depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn scan_python_sig_line(
    rest: &str,
    paren_depth: &mut i32,
    triple_quote: &mut Option<TripleQuote>,
) -> bool {
    find_inline_def_body_colon(rest, paren_depth, triple_quote).is_some()
}

fn update_python_triple_quote(rest: &str, triple_quote: &mut Option<TripleQuote>) {
    let bytes = rest.as_bytes();
    let mut i = 0_usize;
    let mut single_quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if let Some(tq) = *triple_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == tq.byte()
                && bytes.get(i + 1).copied() == Some(tq.byte())
                && bytes.get(i + 2).copied() == Some(tq.byte())
            {
                *triple_quote = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = single_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                single_quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'#' {
            break;
        }
        if (b == b'"' || b == b'\'')
            && bytes.get(i + 1).copied() == Some(b)
            && bytes.get(i + 2).copied() == Some(b)
        {
            *triple_quote = Some(if b == b'"' { TripleQuote::Double } else { TripleQuote::Single });
            i += 3;
            continue;
        }
        if b == b'"' || b == b'\'' {
            single_quote = Some(b);
        }
        i += 1;
    }
}
