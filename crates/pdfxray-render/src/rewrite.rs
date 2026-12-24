//! Builds a copy of a PDF in which the operators a [`ContentFilter`] rejects no longer paint.
//!
//! hayro's renderer device is private, so draw calls cannot be dropped on the way. Instead the
//! page's `/Contents` (and every Form `XObject` whose operators are affected) is rewritten and
//! appended to the file as an incremental update; the copy is then rendered like any document.
//!
//! # Rewriting rules
//!
//! Only painting operators are touched, by splicing the bytes at the operator's span in the
//! decoded stream; everything else is copied verbatim, so state, nesting and text positioning
//! stay exactly as they were.
//!
//! | rejected operator                 | replaced by                                                     |
//! |-----------------------------------|-----------------------------------------------------------------|
//! | `f F f* B B* b b* S s`            | `n` (ends the path; a pending `W` clip still applies)           |
//! | `Tj TJ ' "`                       | `<neutral> Tr <the operator> <previous> Tr`                     |
//! | `sh`, inline image `BI ... EI`    | a blank                                                         |
//! | `Do` of an image                  | a blank                                                         |
//! | `Do` of a Form `XObject`          | `/PdfxrayForm<n> Do` when anything inside changed, else kept    |
//!
//! `<neutral>` is `3` (invisible) for fill/stroke modes `0..=3` and `7` (clip only) for the
//! clipping modes `4..=7`, so a hidden clipping text run still clips. `'` and `"` keep their line
//! advance and spacing side effects because the operator itself stays.
//!
//! A rewritten Form `XObject` is a new stream object (uncompressed) with the original
//! dictionary, a `/Resources` that also names the filtered copies of the forms it invokes, and
//! no `/Filter`. The page gets a new `/Contents` stream holding all its filtered content streams
//! and, when it invokes rewritten forms, a `/Resources` that names them.

use std::fmt::Write as _;
use std::sync::Arc;

use pdfxray_core::capture::{CapturedPage, OpRecord, StreamRef, XObjectScope};
use pdfxray_core::numeric::usize_from_u32;
use pdfxray_core::{Document, ObjRef, PageIx};
use pdfxray_raw::{Dict, Object, RawDocument};

use crate::RewriteError;
use crate::filter::ContentFilter;
use crate::update::{Update, stream_body};

/// The bytes of `doc` followed by an incremental update that applies `filter` to page `page`.
///
/// The original bytes are an exact prefix of the result.
pub fn filtered_pdf(doc: &Document, page: PageIx, filter: &ContentFilter) -> Result<Vec<u8>, RewriteError> {
    page_copy(doc, page, filter, false)
}

/// [`filtered_pdf`], and with `widgets_last` the page's `/Annots` reordered so its widget
/// annotations (form fields) come after every other annotation, keeping their order otherwise:
/// the order Acrobat paints them in.
pub(crate) fn page_copy(
    doc: &Document,
    page: PageIx,
    filter: &ContentFilter,
    widgets_last: bool,
) -> Result<Vec<u8>, RewriteError> {
    let raw = RawDocument::parse(Arc::new(doc.bytes().to_vec()))
        .map_err(|_| RewriteError::Unreadable("the file has no PDF header"))?;
    if raw.encryption().is_some() {
        return Err(RewriteError::Unreadable("the file is encrypted"));
    }
    let cap = doc.captured(page).ok_or(RewriteError::NotCaptured)?;
    let info = doc.page(page).ok_or(RewriteError::NotCaptured)?;
    let page_ref = info.obj.ok_or(RewriteError::NoPageObject)?;
    let page_obj = raw
        .object(page_ref)
        .ok_or(RewriteError::Unreadable("the page object cannot be read"))?;
    let Object::Dict(page_dict) = &page_obj.value.value else {
        return Err(RewriteError::Unreadable("the page object is not a dictionary"));
    };

    let mut rewriter = Rewriter {
        raw: &raw,
        cap,
        filter,
        update: Update::new(&raw),
    };
    let resources = page_resources(&raw, info.resources_from, page_dict);

    let mut content = Vec::new();
    let mut extras = Vec::new();
    for (index, data) in rewriter.page_streams(page_dict).into_iter().enumerate() {
        let ops = cap
            .ops
            .iter()
            .filter(
                |o| matches!(&o.stream, StreamRef::PageContent { index: i } if usize_from_u32(*i) == index),
            )
            .collect();
        let done = rewriter.rewrite_stream(&data, ops, &resources);
        if !content.is_empty() {
            content.push(b'\n');
        }
        content.extend_from_slice(&done.bytes);
        extras.extend(done.extras);
    }

    let contents = rewriter.update.alloc();
    rewriter.update.put(contents, stream_body("", &content));
    let annots = widgets_last
        .then(|| annots_widgets_last(&raw, page_dict))
        .flatten();
    let mut dict = String::from("<<");
    for (key, value) in &page_dict.entries {
        let name = key.value.as_bytes();
        if name == b"Contents"
            || (name == b"Resources" && !extras.is_empty())
            || (name == b"Annots" && annots.is_some())
        {
            continue;
        }
        let _ = write!(dict, " {} {}", key.value, value.value);
    }
    if let Some(annots) = &annots {
        let _ = write!(dict, " /Annots {annots}");
    }
    if !extras.is_empty() {
        let _ = write!(
            dict,
            " /Resources {}",
            merged_resources(&raw, &resources, &extras)
        );
    }
    let _ = write!(dict, " /Contents {} {} R >>", contents.num, contents.generation);
    rewriter.update.put(page_ref, dict.into_bytes());

    rewriter.update.finish(&raw, doc.bytes())
}

/// The page's `/Annots`, its widget annotations moved after the others (each group keeping its
/// order), written as a direct array; `None` when there is no such array or the order would not
/// change.
fn annots_widgets_last(raw: &RawDocument, page: &Dict) -> Option<String> {
    let annots = page.get(b"Annots")?;
    let resolved;
    let items: &[pdfxray_raw::Spanned<Object>] = match &annots.value {
        Object::Array(items) => items,
        other => {
            resolved = raw.object(other.as_ref_obj()?)?;
            resolved.value.value.as_array()?
        }
    };
    let is_widget = |item: &Object| {
        let dict = match item.as_ref_obj() {
            Some(r) => raw.object(r)?.value.value.as_dict().cloned(),
            None => item.as_dict().cloned(),
        }?;
        Some(dict.get_name(b"Subtype")?.as_bytes() == b"Widget")
    };
    let widgets: Vec<bool> = items
        .iter()
        .map(|item| is_widget(&item.value).unwrap_or(false))
        .collect();
    // Already in order: no widget before a non-widget.
    if !widgets.windows(2).any(|pair| pair[0] && !pair[1]) {
        return None;
    }
    let ordered = items
        .iter()
        .zip(&widgets)
        .filter(|(_, widget)| !**widget)
        .chain(items.iter().zip(&widgets).filter(|(_, widget)| **widget))
        .map(|(item, _)| item.value.to_string())
        .collect::<Vec<_>>();
    Some(format!("[{}]", ordered.join(" ")))
}

/// One stream after rewriting.
struct Rewritten {
    bytes: Vec<u8>,
    /// Names of filtered forms the stream now invokes, to be added to its resources.
    extras: Vec<(String, ObjRef)>,
}

struct Rewriter<'a> {
    raw: &'a RawDocument,
    cap: &'a CapturedPage,
    filter: &'a ContentFilter,
    update: Update,
}

impl Rewriter<'_> {
    fn dict_of(&self, obj: &Object) -> Option<Dict> {
        self.raw.resolve(obj).as_dict().cloned()
    }

    /// The decoded `/Contents` streams, skipping those that cannot be decoded exactly like the
    /// capture does, so indices agree with `StreamRef::PageContent`.
    fn page_streams(&self, page: &Dict) -> Vec<Vec<u8>> {
        let Some(contents) = page.get(b"Contents") else {
            return Vec::new();
        };
        let refs: Vec<ObjRef> = match &contents.value {
            Object::Ref(r) => match self.raw.object(*r).map(|o| o.value.value) {
                Some(Object::Array(items)) => items.iter().filter_map(|i| i.value.as_ref_obj()).collect(),
                Some(Object::Stream(_)) => vec![*r],
                _ => Vec::new(),
            },
            Object::Array(items) => items.iter().filter_map(|i| i.value.as_ref_obj()).collect(),
            _ => Vec::new(),
        };
        refs.into_iter().filter_map(|r| self.decoded(r)).collect()
    }

    /// The decoded bytes of the stream object `r`, when it is a stream that decodes completely.
    fn decoded(&self, r: ObjRef) -> Option<Vec<u8>> {
        let object = self.raw.object(r)?;
        let Object::Stream(stream) = &object.value.value else {
            return None;
        };
        let decoded = self.raw.decode_stream(stream).ok()?;
        decoded.complete.then_some(decoded.bytes)
    }

    /// `data` with the operators of `ops` rewritten.
    fn rewrite_stream(&mut self, data: &[u8], mut ops: Vec<&OpRecord>, resources: &Dict) -> Rewritten {
        ops.sort_by_key(|o| o.span.map(|s| s.0));
        let mut bytes = Vec::with_capacity(data.len());
        let mut extras = Vec::new();
        let mut at = 0;
        for op in ops {
            let Some((start, end)) = op.span else {
                continue;
            };
            if start < at || end < start || end > data.len() {
                continue;
            }
            let Some(replacement) = self.replacement(op, &data[start..end], resources, &mut extras) else {
                continue;
            };
            bytes.extend_from_slice(&data[at..start]);
            bytes.extend_from_slice(&replacement);
            at = end;
        }
        bytes.extend_from_slice(&data[at..]);
        Rewritten { bytes, extras }
    }

    /// What replaces the instruction `source` of `op`, or `None` to keep it.
    fn replacement(
        &mut self,
        op: &OpRecord,
        source: &[u8],
        resources: &Dict,
        extras: &mut Vec<(String, ObjRef)>,
    ) -> Option<Vec<u8>> {
        let allowed = self.filter.allows(op.ix);
        match op.operator.as_str() {
            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" if !allowed => Some(b"n".to_vec()),
            "Tj" | "TJ" | "'" | "\"" if !allowed => {
                let previous = op.gstate.text.render_mode;
                let mut out = format!("{} Tr ", neutral_mode(previous)).into_bytes();
                out.extend_from_slice(source);
                out.extend_from_slice(format!(" {previous} Tr").as_bytes());
                Some(out)
            }
            "sh" | "BI" if !allowed => Some(b" ".to_vec()),
            "Do" => match self.cap.xobjects.iter().find(|x| x.op == op.ix) {
                Some(scope) => {
                    let copy = self.rewrite_form(scope, resources)?;
                    let name = format!("PdfxrayForm{}", scope.ix);
                    extras.push((name.clone(), copy));
                    Some(format!("/{name} Do").into_bytes())
                }
                None => (!allowed).then(|| b" ".to_vec()),
            },
            _ => None,
        }
    }

    /// A filtered copy of the Form `XObject` drawn by `scope`; `None` when nothing inside it
    /// changes or it cannot be rewritten (then the original is invoked).
    fn rewrite_form(&mut self, scope: &XObjectScope, parent: &Dict) -> Option<ObjRef> {
        let object = self.raw.object(scope.obj?)?;
        let Object::Stream(stream) = &object.value.value else {
            return None;
        };
        let decoded = self.raw.decode_stream(stream).ok().filter(|d| d.complete)?;
        let own = stream.dict.get(b"Resources").and_then(|r| self.dict_of(&r.value));
        let resources = own.unwrap_or_else(|| parent.clone());
        let ops = self
            .cap
            .ops
            .iter()
            .filter(|o| o.xobject == Some(scope.ix))
            .collect();
        let done = self.rewrite_stream(&decoded.bytes, ops, &resources);
        if done.bytes == decoded.bytes {
            return None;
        }

        let mut entries = String::new();
        for (key, value) in &stream.dict.entries {
            let skip = matches!(
                key.value.as_bytes(),
                b"Length" | b"Filter" | b"DecodeParms" | b"DL" | b"F" | b"FFilter" | b"FDecodeParms"
            ) || (key.value.as_bytes() == b"Resources" && !done.extras.is_empty());
            if !skip {
                let _ = write!(entries, " {} {}", key.value, value.value);
            }
        }
        if !done.extras.is_empty() {
            let _ = write!(
                entries,
                " /Resources {}",
                merged_resources(self.raw, &resources, &done.extras)
            );
        }
        let copy = self.update.alloc();
        self.update.put(copy, stream_body(&entries, &done.bytes));
        Some(copy)
    }
}

/// The `/Resources` that apply to the page `page`: from the object they were found on (`from`,
/// see `PageInfo::resources_from`), else the page's own.
pub(crate) fn page_resources(raw: &RawDocument, from: Option<ObjRef>, page: &Dict) -> Dict {
    let owner = from.and_then(|r| raw.object(r));
    let holder = owner
        .as_ref()
        .and_then(|o| o.value.value.as_dict())
        .unwrap_or(page);
    holder
        .get(b"Resources")
        .and_then(|r| raw.resolve(&r.value).as_dict().cloned())
        .unwrap_or_default()
}

/// The syntax of `base` with `extras` added to its `/XObject` dictionary.
pub(crate) fn merged_resources(raw: &RawDocument, base: &Dict, extras: &[(String, ObjRef)]) -> String {
    let mut out = String::from("<<");
    for (key, value) in &base.entries {
        if key.value.as_bytes() != b"XObject" {
            let _ = write!(out, " {} {}", key.value, value.value);
        }
    }
    out.push_str(" /XObject <<");
    if let Some(existing) = base
        .get(b"XObject")
        .and_then(|x| raw.resolve(&x.value).as_dict().cloned())
    {
        for (key, value) in &existing.entries {
            let _ = write!(out, " {} {}", key.value, value.value);
        }
    }
    for (name, copy) in extras {
        let _ = write!(out, " /{name} {} {} R", copy.num, copy.generation);
    }
    out.push_str(" >> >>");
    out
}

/// The text rendering mode that paints nothing but keeps `mode`'s clipping behaviour.
const fn neutral_mode(mode: u8) -> u8 {
    if mode >= 4 { 7 } else { 3 }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn clipping_text_modes_stay_clipping_when_hidden() {
        let neutral: Vec<u8> = (0..8).map(neutral_mode).collect();

        assert_eq!(neutral, [3, 3, 3, 3, 7, 7, 7, 7]);
        // Smoke: mode 3 (already invisible) maps to itself, as does clip-only 7.
        assert_eq!((neutral_mode(3), neutral_mode(7)), (3, 7));
    }

    /// A one-page file: the page (object 3) has `page` among its entries and `/Contents 4 0 R`
    /// holding `content`; `objects` and `streams` (number, dictionary, data) are added as given.
    fn file(page: &str, content: &str, objects: &[(u32, &str)], streams: &[(u32, &str, &str)]) -> Document {
        use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};

        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] {page} /Contents 4 0 R >>"),
        );
        w.stream(4, "", content.as_bytes());
        for (num, body) in objects {
            w.object(*num, body);
        }
        for (num, dict, data) in streams {
            w.stream(*num, dict, data.as_bytes());
        }
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("rewrite", w.into_output().unwrap().bytes).unwrap()
    }

    /// The last definition of object `num` in `bytes`.
    fn object(bytes: &[u8], num: u32) -> Object {
        let raw = RawDocument::parse(Arc::new(bytes.to_vec())).unwrap();
        raw.object(ObjRef::new(num, 0)).unwrap().value.value
    }

    /// The entries of object `num` of `bytes` (a dictionary, or a stream's dictionary), as
    /// written.
    fn entries(bytes: &[u8], num: u32) -> Vec<(String, String)> {
        let dict = match object(bytes, num) {
            Object::Dict(dict) => dict,
            Object::Stream(stream) => stream.dict,
            other => panic!("object {num} is {other:?}"),
        };
        dict.entries
            .iter()
            .map(|(key, value)| (key.value.to_string(), value.value.to_string()))
            .collect()
    }

    /// The decoded data of stream object `num` of `bytes`.
    fn data(bytes: &[u8], num: u32) -> String {
        let raw = RawDocument::parse(Arc::new(bytes.to_vec())).unwrap();
        let Object::Stream(stream) = object(bytes, num) else {
            panic!("object {num} is not a stream");
        };
        String::from_utf8(raw.decode_stream(&stream).unwrap().bytes).unwrap()
    }

    /// `(key, value)` entries, as [`entries`] gives them.
    fn pairs(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// Objects 5 and 8 are widgets, 6 and 7 squares; 9 is the array `[5 0 R 6 0 R]`.
    const ANNOTATIONS: [(u32, &str); 5] = [
        (5, "<< /Type /Annot /Subtype /Widget /Rect [20 20 80 80] >>"),
        (6, "<< /Type /Annot /Subtype /Square /Rect [20 20 80 80] >>"),
        (7, "<< /Type /Annot /Subtype /Square /Rect [20 20 80 80] >>"),
        (8, "<< /Type /Annot /Subtype /Widget /Rect [20 20 80 80] >>"),
        (9, "[5 0 R 6 0 R]"),
    ];

    #[test]
    fn form_fields_move_after_the_other_annotations_only_when_one_comes_before_them() {
        // Dictionaries 20 to 27 hold an `/Annots` each: a widget then a square; a square then
        // a widget; two squares; two widgets; widget, square, widget, square; the array of 9 by
        // reference; a missing object then a square; none.
        let annots = [
            "<< /Annots [5 0 R 6 0 R] >>",
            "<< /Annots [6 0 R 5 0 R] >>",
            "<< /Annots [6 0 R 7 0 R] >>",
            "<< /Annots [5 0 R 8 0 R] >>",
            "<< /Annots [5 0 R 6 0 R 8 0 R 7 0 R] >>",
            "<< /Annots 9 0 R >>",
            "<< /Annots [99 0 R 6 0 R] >>",
            "<< >>",
        ];
        let objects: Vec<(u32, &str)> = ANNOTATIONS.into_iter().chain((20..).zip(annots)).collect();
        let doc = file("", "", &objects, &[]);
        let raw = RawDocument::parse(Arc::new(doc.bytes().to_vec())).unwrap();

        let ordered: Vec<Option<String>> = (20..28)
            .map(|num| {
                let holder = raw.object(ObjRef::new(num, 0)).unwrap().value.value;
                annots_widgets_last(&raw, holder.as_dict().unwrap())
            })
            .collect();

        let some = |order: &str| Some(order.to_owned());
        assert_eq!(
            ordered,
            [
                some("[6 0 R 5 0 R]"),
                None,
                None,
                None,
                // Each group keeps its order.
                some("[6 0 R 7 0 R 5 0 R 8 0 R]"),
                some("[6 0 R 5 0 R]"),
                // An annotation that cannot be read is not a form field.
                None,
                None,
            ]
        );
        // Smoke: the original file is untouched by the reading.
        assert_eq!(entries(doc.bytes(), 20), pairs(&[("/Annots", "[5 0 R 6 0 R]")]));
    }

    #[test]
    fn the_page_copy_lists_annots_once_in_acrobat_s_order_and_the_content_filter_keeps_the_file_s() {
        // A page whose `/Annots` lists a widget (5) before a square (6). Objects 1 to 9 are
        // taken, so the copy's new content stream is object 10.
        let doc = file("/Annots [5 0 R 6 0 R]", "", &ANNOTATIONS, &[]);

        let acrobat = page_copy(&doc, 0, &ContentFilter::All, true).unwrap();
        let filtered = filtered_pdf(&doc, 0, &ContentFilter::All).unwrap();

        let page = |annots: &'static str| {
            pairs(&[
                ("/Type", "/Page"),
                ("/Parent", "2 0 R"),
                ("/MediaBox", "[0 0 100 100]"),
                ("/Annots", annots),
                ("/Contents", "10 0 R"),
            ])
        };
        assert_eq!(entries(&acrobat, 3), page("[6 0 R 5 0 R]"));
        assert_eq!(entries(&filtered, 3), page("[5 0 R 6 0 R]"));
        // Smoke: in order already, Acrobat's copy keeps `/Annots` as it is written.
        let in_order = file(
            "/Annots 9 0 R",
            "",
            &[(5, ANNOTATIONS[1].1), (6, ANNOTATIONS[0].1), (9, "[5 0 R 6 0 R]")],
            &[],
        );
        let kept = page_copy(&in_order, 0, &ContentFilter::All, true).unwrap();
        assert_eq!(
            entries(&kept, 3),
            pairs(&[
                ("/Type", "/Page"),
                ("/Parent", "2 0 R"),
                ("/MediaBox", "[0 0 100 100]"),
                ("/Annots", "9 0 R"),
                ("/Contents", "10 0 R"),
            ])
        );
    }

    /// A black 2 × 2 image as `/Im1` (object 5), and the stream that draws it.
    const IMAGE: (u32, &str, &str) = (
        5,
        "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        "\0\0\0\0",
    );

    #[test]
    fn an_operator_at_the_very_start_of_a_stream_is_rewritten() {
        // The page's content is `/Im1 Do` from byte 0: operator 0. The copy's content is
        // object 6.
        let doc = file(
            "/Resources << /XObject << /Im1 5 0 R >> >>",
            "/Im1 Do",
            &[],
            &[IMAGE],
        );

        let hidden = filtered_pdf(&doc, 0, &ContentFilter::Hide(BTreeSet::from([0]))).unwrap();

        assert_eq!(data(&hidden, 6), " ");
        // Smoke: isolated, it stays.
        let kept = filtered_pdf(&doc, 0, &ContentFilter::Only(BTreeSet::from([0]))).unwrap();
        assert_eq!(data(&kept, 6), "/Im1 Do");
    }

    #[test]
    fn an_operator_whose_span_overlaps_the_last_rewrite_or_runs_past_the_stream_is_left_alone() {
        // `/Im1 Do` (7 bytes) with its `Do` hidden; copies of that operator claim bytes 3 .. 7,
        // inside the one just rewritten, and 0 .. 100, past the end.
        let doc = file(
            "/Resources << /XObject << /Im1 5 0 R >> >>",
            "/Im1 Do",
            &[],
            &[IMAGE],
        );
        let raw = RawDocument::parse(Arc::new(doc.bytes().to_vec())).unwrap();
        let cap = doc.captured(0).unwrap();
        let shown = &cap.ops[0];
        let filter = ContentFilter::Hide(BTreeSet::from([shown.ix]));
        let mut rewriter = Rewriter {
            raw: &raw,
            cap,
            filter: &filter,
            update: Update::new(&raw),
        };
        let overlapping = OpRecord {
            span: Some((3, 7)),
            ..shown.clone()
        };
        let past_end = OpRecord {
            span: Some((0, 100)),
            ..shown.clone()
        };

        let after_overlap = rewriter.rewrite_stream(b"/Im1 Do", vec![shown, &overlapping], &Dict::default());
        let past = rewriter.rewrite_stream(b"/Im1 Do", vec![&past_end], &Dict::default());

        assert_eq!(after_overlap.bytes, b" ");
        assert_eq!(past.bytes, b"/Im1 Do");
        // Smoke: the operator alone, where it is, is rewritten.
        let alone = rewriter.rewrite_stream(b"/Im1 Do", vec![shown], &Dict::default());
        assert_eq!(alone.bytes, b" ");
    }

    #[test]
    fn a_rewritten_form_names_its_filtered_copies_in_one_resources_that_keeps_the_rest() {
        // The page draws form 5, which draws form 6, which fills a square. Objects 1 to 7 are
        // taken: hiding the fill copies form 6 (object 8), then form 5 (object 9) to draw that
        // copy, then the page's content (object 10) to draw the copy of 5. Each copy that draws
        // another has its `/Resources` once: its own entries, its forms and the new copy.
        let page = "/Resources << /Font << /F1 7 0 R >> /XObject << /Fm1 5 0 R >> >>";
        let outer = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] \
                     /Resources << /ProcSet [/PDF] /XObject << /Fm2 6 0 R >> >>";
        let inner = "/Type /XObject /Subtype /Form /BBox [0 0 100 100]";
        let font = (7, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
        let streams = [(5, outer, "/Fm2 Do"), (6, inner, "0 g 10 10 80 80 re f")];
        let doc = file(page, "/Fm1 Do", &[font], &streams);

        let fill = doc
            .captured(0)
            .unwrap()
            .ops
            .iter()
            .find(|o| o.operator == "f")
            .unwrap()
            .ix;

        let out = filtered_pdf(&doc, 0, &ContentFilter::Hide(BTreeSet::from([fill]))).unwrap();

        assert_eq!(
            entries(&out, 3),
            pairs(&[
                ("/Type", "/Page"),
                ("/Parent", "2 0 R"),
                ("/MediaBox", "[0 0 100 100]"),
                (
                    "/Resources",
                    "<< /Font << /F1 7 0 R >> /XObject << /Fm1 5 0 R /PdfxrayForm0 9 0 R >> >>"
                ),
                ("/Contents", "10 0 R"),
            ])
        );
        assert_eq!(
            entries(&out, 9),
            pairs(&[
                ("/Type", "/XObject"),
                ("/Subtype", "/Form"),
                ("/BBox", "[0 0 100 100]"),
                (
                    "/Resources",
                    "<< /ProcSet [/PDF] /XObject << /Fm2 6 0 R /PdfxrayForm1 8 0 R >> >>"
                ),
                ("/Length", "16"),
            ])
        );
        assert_eq!(
            [data(&out, 10), data(&out, 9), data(&out, 8)],
            ["/PdfxrayForm0 Do", "/PdfxrayForm1 Do", "0 g 10 10 80 80 re n"]
        );
        // Smoke: the innermost copy draws no form, so it gets no `/Resources`.
        assert_eq!(
            entries(&out, 8),
            pairs(&[
                ("/Type", "/XObject"),
                ("/Subtype", "/Form"),
                ("/BBox", "[0 0 100 100]"),
                ("/Length", "20"),
            ])
        );
    }
    /// A page that draws a black 2 × 2 image over 10 .. 90 × 10 .. 90, its `/Contents` split
    /// into `first` and `second` (objects 4 and 5).
    fn split_page(first: &str, second: &str) -> Document {
        use pdfxray_fixtures::{PdfVersion, PdfWriter, Trailer};

        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents [4 0 R 5 0 R] \
             /Resources << /XObject << /Im1 6 0 R >> >> >>",
        );
        w.stream(4, "", first.as_bytes());
        w.stream(5, "", second.as_bytes());
        w.stream(6, IMAGE.1, IMAGE.2.as_bytes());
        w.finish_table(&Trailer::new(1)).unwrap();
        Document::from_bytes("split", w.into_output().unwrap().bytes).unwrap()
    }

    #[test]
    #[ignore = "bug: an operator whose operands end one `/Contents` stream and whose operator \
                starts the next gets an empty span in the first, so hiding it changes nothing"]
    fn hiding_an_operator_split_across_two_content_streams_hides_it() {
        // `/Im1` ends the first stream and `Do` starts the second: ISO 32000-2 (7.8.2) splits a
        // page's content only between tokens, so this is one instruction, operator 2.
        let doc = split_page("q 80 0 0 80 10 10 cm /Im1", "Do Q");
        let blank = split_page("q 80 0 0 80 10 10 cm", "Q");
        let draw = |doc: &Document, content| {
            let spec = crate::RenderSpec {
                content,
                ..crate::RenderSpec::new(1.0)
            };
            crate::render_page(doc, 0, &spec).unwrap()
        };

        let hidden = draw(&doc, ContentFilter::Hide(BTreeSet::from([2])));

        assert_eq!(hidden.rgba, draw(&blank, ContentFilter::All).rgba);
        // Smoke: shown, the image covers the middle of the page.
        let shown = draw(&doc, ContentFilter::All);
        let middle = usize::try_from((50 * shown.width + 50) * 4).unwrap();
        assert_eq!(shown.rgba[middle..middle + 4], [0, 0, 0, 255]);
    }
}
