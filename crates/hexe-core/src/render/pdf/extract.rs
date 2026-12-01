//! PDF text extraction (R8): pulls the page text out of a document inside
//! the **same sandboxed worker** as the rasteriser ([`super::worker`]), so
//! an untrusted PDF is only ever parsed behind the process, rlimit,
//! kill-timeout and (where available) network-namespace layers of R7.
//!
//! # What hayro exposes
//!
//! The pinned `hayro` 0.4 is a *rasteriser*: it has no text-extraction API,
//! and its `Device` trait hands back glyph **outlines** and glyph ids, not
//! the Unicode text behind them, so there is no accurate text layer to read
//! from the renderer. What `hayro-syntax` (already in the tree, pulled by
//! `hayro`, Apache-2.0) does expose is a typed iterator over a page's
//! decoded content stream. This module walks that stream and collects the
//! operands of the text-showing operators (`Tj`, `TJ`, `'`, `"`).
//!
//! # Honest limitations
//!
//! This is a **minimal, best-effort** extractor, not a font-aware one. The
//! bytes in a show-text operator are font *character codes*; this module
//! decodes them as Latin-1 (correct for ASCII and the common
//! WinAnsi/Standard Latin text), dropping NUL bytes so that two-byte CID
//! strings with Latin high bytes still read. Text in CID/Type0 fonts with a
//! custom encoding, or that relies on a `ToUnicode` CMap, can come out
//! garbled — we never claim otherwise, and the view says so. No glyph is
//! ever *drawn*: this touches only the content stream, never a font program
//! or the filesystem.
//!
//! Every page walk is wrapped in [`std::panic::catch_unwind`] so one
//! malformed stream cannot abort the worker, and the total output is capped
//! at [`super::proto::MAX_TEXT_BYTES`].

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use hayro::Pdf;
use hayro_syntax::content::ops::{NextLine, NextLineAndSetLeading, ShowTexts, TypedInstruction};
use hayro_syntax::object::{MaybeRef, Object};

use super::proto::{TextResponse, MAX_TEXT_BYTES};
use super::render::RenderFault;

/// A `TJ` number this far negative (thousandths of a text-space em) or more
/// is treated as a word gap and becomes one space.
const WORD_GAP: f64 = -100.0;

/// Extracts the text of `req.pdf`, over at most `req.max_pages` pages. Pure:
/// no I/O, no network, no panics escape.
pub fn extract_text(req: &super::proto::WorkerRequest) -> Result<TextResponse, RenderFault> {
    let max_pages = req.max_pages.max(1);

    let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(req.pdf.clone());
    let pdf = match std::panic::catch_unwind(AssertUnwindSafe(|| Pdf::new(data))) {
        Ok(Ok(pdf)) => pdf,
        _ => return Err(RenderFault::Parse),
    };
    let pages_total = pdf.pages().len() as u32;

    let mut text = String::new();
    let mut pages_rendered = 0u32;
    let mut truncated = false;
    for idx in 0..pages_total.min(max_pages) as usize {
        if text.len() >= MAX_TEXT_BYTES {
            truncated = true;
            break;
        }
        // Each page is walked behind a panic guard: a corrupt content
        // stream faults this page, not the worker.
        let page_text =
            std::panic::catch_unwind(AssertUnwindSafe(|| pdf.pages().get(idx).map(extract_page)));
        let Ok(Some(page_text)) = page_text else {
            pages_rendered += 1;
            continue;
        };
        if !text.is_empty() {
            // A blank line between pages.
            text.push_str("\n\n");
        }
        let room = MAX_TEXT_BYTES.saturating_sub(text.len());
        if page_text.len() > room {
            push_truncated(&mut text, &page_text, room);
            truncated = true;
            pages_rendered += 1;
            break;
        }
        text.push_str(&page_text);
        pages_rendered += 1;
    }

    Ok(TextResponse {
        text,
        pages_rendered,
        pages_total,
        truncated,
    })
}

/// Appends at most `room` bytes of `src` to `out`, cut on a char boundary.
fn push_truncated(out: &mut String, src: &str, room: usize) {
    let mut end = room.min(src.len());
    while end > 0 && !src.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&src[..end]);
}

/// The text of one page: the show-text operands in content-stream order,
/// with line breaks inserted at the text-positioning operators.
fn extract_page(page: &hayro_syntax::page::Page) -> String {
    let mut out = String::new();
    let mut line_has_text = false;
    let newline = |out: &mut String, line_has_text: &mut bool| {
        if *line_has_text {
            out.push('\n');
            *line_has_text = false;
        }
    };
    for op in page.typed_operations() {
        match op {
            // Text-positioning: a vertical move starts a new visual line; a
            // purely horizontal `Td`/`TD` is a space between runs.
            TypedInstruction::NextLine(NextLine(_, dy))
            | TypedInstruction::NextLineAndSetLeading(NextLineAndSetLeading(_, dy)) => {
                if dy.as_f64() != 0.0 {
                    newline(&mut out, &mut line_has_text);
                } else if line_has_text {
                    out.push(' ');
                }
            }
            TypedInstruction::NextLineUsingLeading(_) => newline(&mut out, &mut line_has_text),
            // `Tj`: show a string.
            TypedInstruction::ShowText(s) => {
                push_string(&mut out, &s.0.get(), &mut line_has_text);
            }
            // `'`: move to the next line, then show.
            TypedInstruction::NextLineAndShowText(s) => {
                newline(&mut out, &mut line_has_text);
                push_string(&mut out, &s.0.get(), &mut line_has_text);
            }
            // `"`: set word/char spacing, move to the next line, then show.
            TypedInstruction::ShowTextWithParameters(s) => {
                newline(&mut out, &mut line_has_text);
                push_string(&mut out, &s.2.get(), &mut line_has_text);
            }
            // `TJ`: an array of strings and position adjustments.
            TypedInstruction::ShowTexts(ShowTexts(array)) => {
                for item in array.raw_iter() {
                    // Strings and position numbers in a `TJ` array are direct
                    // objects, never indirect references.
                    match item {
                        MaybeRef::NotRef(Object::String(s)) => {
                            push_string(&mut out, &s.get(), &mut line_has_text);
                        }
                        MaybeRef::NotRef(Object::Number(n))
                            if n.as_f64() <= WORD_GAP && line_has_text =>
                        {
                            out.push(' ');
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // Trim trailing spaces each line leaves, and any trailing blank lines.
    let trimmed: String = out
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    trimmed.trim_end().to_owned()
}

/// Decodes a PDF show-text string (font character codes) best-effort as
/// Latin-1, dropping NUL bytes, and appends it.
fn push_string(out: &mut String, bytes: &[u8], line_has_text: &mut bool) {
    for &b in bytes {
        if b == 0 {
            continue;
        }
        out.push(char::from(b));
        *line_has_text = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::proto::{WorkerMode, WorkerRequest};
    use super::super::render::tests::sample_pdf;
    use super::*;

    fn req(pdf: Vec<u8>) -> WorkerRequest {
        WorkerRequest {
            mode: WorkerMode::Text,
            max_pages: 5,
            dpi: 110,
            max_total_pixels: 16 * 1024 * 1024,
            max_side: 2048,
            pdf,
        }
    }

    #[test]
    fn extracts_the_sample_text() {
        let res = extract_text(&req(sample_pdf())).expect("extract");
        assert_eq!(res.pages_total, 1);
        assert_eq!(res.pages_rendered, 1);
        assert!(!res.truncated);
        assert!(res.text.contains("Hello hexe PDF"), "{:?}", res.text);
    }

    #[test]
    fn hostile_inputs_fault_or_empty_without_panicking() {
        for bytes in [
            Vec::new(),
            b"%PDF-1.4\n not really a pdf".to_vec(),
            vec![0u8; 4096],
            b"%PDF-".to_vec(),
        ] {
            // Either a clean parse fault or an empty text result, never a
            // panic or a crash.
            let _ = extract_text(&req(bytes));
        }
    }

    #[test]
    fn multi_line_content_keeps_line_breaks() {
        // Two text objects on different lines (TD moves down).
        let stream = b"BT /F1 12 Tf 40 120 Td (first line) Tj 0 -20 TD (second line) Tj ET";
        let pdf = pdf_with_stream(stream);
        let res = extract_text(&req(pdf)).expect("extract");
        let lines: Vec<&str> = res.text.lines().collect();
        assert_eq!(lines, ["first line", "second line"], "{:?}", res.text);
    }

    #[test]
    fn tj_array_word_gaps_become_spaces() {
        // A TJ array with a large negative adjustment between two words.
        let stream = b"BT /F1 12 Tf 40 120 Td [(hello) -400 (world)] TJ ET";
        let pdf = pdf_with_stream(stream);
        let res = extract_text(&req(pdf)).expect("extract");
        assert_eq!(res.text.trim(), "hello world", "{:?}", res.text);
    }

    #[test]
    fn output_is_capped() {
        // A content stream that shows far more than the cap.
        let mut stream = b"BT /F1 12 Tf 40 120 Td ".to_vec();
        for _ in 0..200_000 {
            stream.extend_from_slice(b"(xxxxxx) Tj ");
        }
        stream.extend_from_slice(b"ET");
        let pdf = pdf_with_stream(&stream);
        let res = extract_text(&req(pdf)).expect("extract");
        assert!(res.text.len() <= MAX_TEXT_BYTES, "{}", res.text.len());
    }

    /// A one-page PDF whose content stream is `stream`.
    fn pdf_with_stream(stream: &[u8]) -> Vec<u8> {
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            [
                format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes(),
                stream.to_vec(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offs = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF",
                objs.len() + 1,
                xref
            )
            .as_bytes(),
        );
        out
    }
}
