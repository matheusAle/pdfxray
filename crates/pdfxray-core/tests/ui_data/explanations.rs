//! Diagnostic explanations.

use pretty_assertions::assert_eq;

use super::*;

#[test]
fn a_wrong_stream_length_is_explained_with_both_figures() {
    let mut w = PdfWriter::new(PdfVersion::V1_7);
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    w.object(
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>",
    );
    let mut content = String::new();
    while content.len() < 1204 {
        content.push_str("0 0 1 1 re f ");
    }
    content.truncate(1204);
    w.stream_with_length(4, "", content.as_bytes(), 1200);
    w.finish_table(&Trailer::new(1)).unwrap();
    let doc = Document::from_bytes("len.pdf", w.into_output().unwrap().bytes).unwrap();

    let info = doc.info();
    let diag = info
        .diagnostics
        .iter()
        .find(|d| d.code == "stream-length-wrong")
        .unwrap();

    assert_eq!(
        diag.explain().as_deref(),
        Some(
            "The stream says it is 1,200 bytes long but really is 1,204. Acrobat silently fixes this; other readers may drop the last command. pdfxray shows it as-is."
        )
    );
    assert_eq!(diag.object, Some(r(4)));
    let range = diag.byte_range().unwrap();
    assert_eq!([range.start, range.end], diag.span);
    assert!(
        range.end <= doc.bytes().len() && range.len() == 1204,
        "the stream data: {range:?}"
    );
    assert_eq!(
        explain::diagnostic("stream-length-wrong"),
        Some(
            "The stream’s declared length does not match its real length. Acrobat silently fixes this; other readers may drop the last command. pdfxray shows it as-is."
        )
    );
}

#[test]
fn damaged_index_diagnostics_quote_the_offsets_and_point_at_bytes() {
    let doc = open("broken-xref-offsets");
    let info = doc.info();

    let explained: Vec<(&str, String)> = info
        .diagnostics
        .iter()
        .filter(|d| d.code == "xref-offset-wrong")
        .filter_map(|d| Some((d.code, d.explain()?)))
        .collect();

    assert!(
        !explained.is_empty(),
        "{:?}",
        info.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>()
    );
    for (_, text) in &explained {
        assert!(text.starts_with("The index says an object is at byte "), "{text}");
        assert!(
            text.contains(" but it really starts at byte ") || text.contains("not in the file at all"),
            "{text}"
        );
    }
    let first = info
        .diagnostics
        .iter()
        .find(|d| d.code == "xref-offset-wrong")
        .unwrap();
    let message = &first.message;
    let digits: Vec<&str> = message
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    assert!(
        first
            .explain()
            .unwrap()
            .contains(&format!(" {} ", digits[digits.len() - 2])),
        "the explanation quotes the recorded offset of {message}"
    );
    let range = first.byte_range();
    assert!(range.is_some_and(|r| r.end <= doc.bytes().len()));
    assert_eq!(
        doc.info()
            .diagnostics
            .iter()
            .filter(|d| d.byte_range().is_none())
            .count(),
        0
    );
}

#[test]
fn a_diagnostic_without_a_position_has_no_byte_range() {
    let doc = Document::from_bytes(
        "noroot.pdf",
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec(),
    )
    .unwrap();

    let info = doc.info();
    let missing = info.diagnostics.iter().find(|d| d.code == "page-tree-missing");

    let missing = missing.unwrap_or_else(|| {
        panic!(
            "{:?}",
            info.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>()
        )
    });
    assert_eq!(missing.byte_range(), None);
    assert_eq!(
        missing.explain().as_deref(),
        Some("The document has no page tree, so there are no pages to show.")
    );
}

#[test]
fn every_diagnostic_the_test_corpus_produces_has_an_explanation() {
    let mut files = Vec::new();
    pdfs_below(&fixtures_dir(), &mut files);
    pdfs_below(&fixtures_dir().parent().unwrap().join("third_party"), &mut files);
    files.sort();
    let mut codes = BTreeSet::new();
    let mut count = 0;
    let mut missing = Vec::new();

    for file in &files {
        let Ok(doc) = Document::open(file) else {
            continue;
        };
        count += 1;
        for d in &doc.info().diagnostics {
            codes.insert(d.code);
            if d.explain().is_none() {
                missing.push(format!("{} in {}", d.code, file.display()));
            }
            if let Some(range) = d.byte_range() {
                assert!(
                    range.start <= range.end && range.end <= doc.bytes().len() + 1,
                    "{} {range:?}",
                    d.code
                );
            }
        }
    }

    assert_eq!(missing, Vec::<String>::new());
    assert!(count >= 60, "{count} files opened");
    assert!(codes.len() >= 10, "the corpus exercises many codes: {codes:?}");
    assert!(
        codes.contains("stream-length-wrong") || codes.contains("xref-offset-wrong"),
        "{codes:?}"
    );
}

#[test]
fn every_raw_and_core_code_has_a_plain_text_that_ends_like_a_sentence() {
    let mut all: BTreeSet<&str> = explain::diagnostic_codes().collect();

    for code in pdfxray_raw::RawDiagnosticKind::CODES {
        assert!(all.remove(code), "{code} is explained");
        let text = explain::diagnostic(code).unwrap();
        assert!(text.ends_with('.') && text.len() > 30, "{code}: {text}");
    }
    assert!(all.contains("box-outside-mediabox") && all.contains("untagged-content"));
    assert_eq!(
        all.len(),
        5 + 27 + 1 + 11,
        "page tree, structure and resource codes remain"
    );
    let mut figures = String::new();
    write!(figures, "{}", explain::diagnostic("trailing-data").unwrap()).unwrap();
    assert!(figures.starts_with("Bytes follow"));
}

/// The code and explanation of a raw diagnostic of `kind`, through the conversion opening a file
/// uses (`DiagnosticInfo::from`): the figures are read from the raw layer's own wording.
fn explained(kind: pdfxray_raw::RawDiagnosticKind) -> (&'static str, Option<String>) {
    let raw = pdfxray_raw::RawDiagnostic::new(kind, pdfxray_raw::Span::new(10, 20));
    let info = pdfxray_core::DiagnosticInfo::from(&raw);
    (info.code, info.explain())
}

#[test]
fn raw_diagnostic_messages_give_their_figures_to_the_explanations() {
    use pdfxray_raw::RawDiagnosticKind as K;
    // Object 7 0 R is named in the stream and xref messages, so its 7 and 0 come before the
    // figures. Both arms of every optional figure are here.
    let obj = r(7);
    let kinds = [
        K::StreamLengthWrong {
            obj,
            declared: Some(1200),
            actual: 1204,
        },
        K::StreamLengthWrong {
            obj,
            declared: None,
            actual: 43,
        },
        K::XrefOffsetWrong {
            obj,
            recorded: 128,
            actual: Some(121),
        },
        K::XrefOffsetWrong {
            obj,
            recorded: 2048,
            actual: None,
        },
        K::StartxrefWrong {
            recorded: 1500,
            actual: Some(1_234_567),
        },
        K::StartxrefWrong {
            recorded: 1500,
            actual: None,
        },
        K::HeaderNotAtStart { offset: 3 },
        K::TrailingData { len: 1 },
        K::TrailingData { len: 2048 },
        K::TrailerSizeInconsistent { size: 5, required: 9 },
    ];

    let got: Vec<(&str, Option<String>)> = kinds.into_iter().map(explained).collect();

    let text = |code: &'static str, text: &str| (code, Some(text.to_owned()));
    assert_eq!(
        got,
        [
            text(
                "stream-length-wrong",
                "The stream says it is 1,200 bytes long but really is 1,204. Acrobat silently fixes this; other readers may drop the last command. pdfxray shows it as-is."
            ),
            text(
                "stream-length-wrong",
                "The stream has no usable length but really is 43 bytes long. Acrobat silently fixes this; other readers may drop the last command. pdfxray shows it as-is."
            ),
            text(
                "xref-offset-wrong",
                "The index says an object is at byte 128 but it really starts at byte 121. Acrobat and most viewers search for it; a strict reader cannot find the object."
            ),
            text(
                "xref-offset-wrong",
                "The index says an object is at byte 2,048, but it is not in the file at all. Every reader loses that object."
            ),
            text(
                "startxref-wrong",
                "The file’s final pointer (startxref) says the index is at byte 1,500 but it starts at byte 1,234,567. Readers that trust the pointer fail; many silently search for the index instead."
            ),
            // No xref section at all: no second figure, so the generic text.
            text(
                "startxref-wrong",
                "The file’s final pointer (startxref) does not lead to the object index. Readers that trust it fail; many silently search for the index instead."
            ),
            text(
                "header-not-at-start",
                "The %PDF- header starts at byte 3 instead of byte 0. Most readers skip the extra bytes; stricter tools may refuse the file."
            ),
            text(
                "trailing-data",
                "1 byte follows the final %%EOF marker. Readers ignore them; they sometimes hide leftover data or a signature."
            ),
            text(
                "trailing-data",
                "2,048 bytes follow the final %%EOF marker. Readers ignore them; they sometimes hide leftover data or a signature."
            ),
            // At least 9 is required: objects go up to number 8.
            text(
                "trailer-size-inconsistent",
                "The trailer says /Size is 5 but objects go up to number 8. Strict readers may ignore the objects above it."
            ),
        ]
    );
    // Smoke: a kind whose message carries no figures keeps the generic text.
    assert_eq!(
        explained(K::StartxrefMissing),
        text(
            "startxref-missing",
            "The end of the file does not say where the object index starts, so readers must search for it. Most do; some give up."
        )
    );
}

#[test]
fn a_span_that_has_a_position_is_a_byte_range_even_when_empty_or_one_byte_at_zero() {
    let at = |span: [usize; 2]| pdfxray_core::DiagnosticInfo {
        code: "trailing-data",
        severity: pdfxray_core::Severity::Warning,
        message: "1 byte(s) of data after the last %%EOF".to_owned(),
        span,
        object: None,
    };

    // An empty span at byte 5 still says where; the first byte of the file is a byte too.
    assert_eq!(
        [at([5, 5]), at([0, 1]), at([3, 9])].map(|d| d.byte_range()),
        [Some(5..5), Some(0..1), Some(3..9)]
    );
    // Smoke: `[0, 0]` is the span of a diagnostic about the whole document, and a reversed span
    // is no range either.
    assert_eq!([at([0, 0]), at([9, 3])].map(|d| d.byte_range()), [None, None]);
}

#[test]
fn a_page_tree_diagnostic_about_the_whole_document_has_span_0_0() {
    // A catalog without /Pages: the diagnostic concerns no object, so it has no position.
    let doc = Document::from_bytes(
        "noroot.pdf",
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec(),
    )
    .unwrap();

    let info = doc.info();
    let missing = info.diagnostics.iter().find(|d| d.code == "page-tree-missing");

    assert_eq!(
        missing,
        Some(&pdfxray_core::DiagnosticInfo {
            code: "page-tree-missing",
            severity: pdfxray_core::Severity::Error,
            message: "the catalog has no /Pages tree".to_owned(),
            span: [0, 0],
            object: None,
        })
    );
    // Smoke: a diagnostic on an object takes that object's bytes.
    let broken = open("broken-xref-offsets");
    assert!(
        broken
            .info()
            .diagnostics
            .iter()
            .all(|d| d.object.is_some() && d.span[0] < d.span[1]),
        "{:?}",
        broken.info().diagnostics
    );
}
