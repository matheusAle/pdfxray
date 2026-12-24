//! Appends an incremental update (ISO 32000-2 7.5.6) to the bytes of a PDF.
//!
//! The original bytes are never touched: new and replaced objects, a cross-reference section
//! (a table, or a cross-reference stream when the newest section of the file is one) and a
//! trailer with `/Prev` are appended after them.

use std::fmt::Write as _;

use pdfxray_core::ObjRef;
use pdfxray_raw::{RawDocument, XrefKind};

use crate::RewriteError;

/// Objects to append, and the object numbers still free.
pub(crate) struct Update {
    next_num: u32,
    objects: Vec<(ObjRef, Vec<u8>)>,
    /// The catalog the new trailer names, in place of the file's `/Root`.
    root: Option<ObjRef>,
}

impl Update {
    /// An empty update that allocates numbers past everything `raw` knows.
    pub(crate) fn new(raw: &RawDocument) -> Self {
        let in_xref = raw
            .revisions()
            .iter()
            .flat_map(|r| r.xref.entries.iter().map(|e| e.num))
            .max();
        let in_trailer = raw
            .trailer()
            .and_then(|t| t.get_int(b"Size"))
            .and_then(|s| u32::try_from(s).ok());
        let next_num = in_xref
            .map(|n| n.saturating_add(1))
            .into_iter()
            .chain(in_trailer)
            .chain(raw.object_refs().iter().map(|r| r.num.saturating_add(1)))
            .max()
            .unwrap_or(1);
        Self {
            next_num,
            objects: Vec::new(),
            root: None,
        }
    }

    /// A fresh object number (generation 0).
    pub(crate) fn alloc(&mut self) -> ObjRef {
        let r = ObjRef::new(self.next_num, 0);
        self.next_num += 1;
        r
    }

    /// Defines (or redefines) `r` as `body`, the PDF syntax of the value including a stream.
    pub(crate) fn put(&mut self, r: ObjRef, body: Vec<u8>) {
        self.objects.push((r, body));
    }

    /// Makes the trailer of the update name `catalog` as `/Root`.
    pub(crate) fn set_root(&mut self, catalog: ObjRef) {
        self.root = Some(catalog);
    }

    /// `original` followed by the update.
    pub(crate) fn finish(mut self, raw: &RawDocument, original: &[u8]) -> Result<Vec<u8>, RewriteError> {
        let last = raw.revisions().last().ok_or(RewriteError::Unreadable(
            "the file has no cross-reference section",
        ))?;
        let prev = last.xref.span.start;
        let as_stream = matches!(last.xref.kind, XrefKind::Stream(_));
        let xref_stream = as_stream.then(|| self.alloc());

        let mut out = original.to_vec();
        if out.last().is_some_and(|b| *b != b'\n') {
            out.push(b'\n');
        }
        let mut offsets: Vec<(ObjRef, usize)> = Vec::with_capacity(self.objects.len() + 1);
        self.objects.sort_by_key(|(r, _)| r.num);
        for (r, body) in &self.objects {
            offsets.push((*r, out.len()));
            out.extend_from_slice(format!("{} {} obj\n", r.num, r.generation).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_at = out.len();
        let size = self.next_num;
        let trailer = trailer_entries(raw, prev, self.root);
        match xref_stream {
            None => write_table(&mut out, &offsets, size, &trailer, xref_at),
            Some(me) => {
                offsets.push((me, xref_at));
                write_stream(&mut out, me, &offsets, size, &trailer, xref_at)?;
            }
        }
        Ok(out)
    }
}

/// `/Root` (or `root`), `/Info`, `/ID` of the newest trailer, and `/Prev`.
fn trailer_entries(raw: &RawDocument, prev: usize, root: Option<ObjRef>) -> String {
    let mut s = String::new();
    if let Some(root) = root {
        let _ = write!(s, " /Root {} {} R", root.num, root.generation);
    }
    if let Some(trailer) = raw.trailer() {
        for key in [&b"Root"[..], b"Info", b"ID"] {
            if key == b"Root" && root.is_some() {
                continue;
            }
            if let Some(v) = trailer.get(key) {
                let _ = write!(s, " /{} {}", String::from_utf8_lossy(key), v.value);
            }
        }
    }
    let _ = write!(s, " /Prev {prev}");
    s
}

/// Runs of consecutive object numbers: `(first, count)`.
fn runs(offsets: &[(ObjRef, usize)]) -> Vec<(u32, usize)> {
    let mut runs: Vec<(u32, usize)> = Vec::new();
    for (r, _) in offsets {
        match runs.last_mut() {
            Some((first, count))
                if first.saturating_add(u32::try_from(*count).unwrap_or(u32::MAX)) == r.num =>
            {
                *count += 1;
            }
            _ => runs.push((r.num, 1)),
        }
    }
    runs
}

fn write_table(out: &mut Vec<u8>, offsets: &[(ObjRef, usize)], size: u32, trailer: &str, xref_at: usize) {
    out.extend_from_slice(b"xref\n");
    let mut entries = offsets.iter();
    for (first, count) in runs(offsets) {
        out.extend_from_slice(format!("{first} {count}\n").as_bytes());
        for (r, offset) in entries.by_ref().take(count) {
            out.extend_from_slice(format!("{offset:010} {:05} n \n", r.generation).as_bytes());
        }
    }
    out.extend_from_slice(format!("trailer\n<< /Size {size}{trailer} >>\n").as_bytes());
    out.extend_from_slice(format!("startxref\n{xref_at}\n%%EOF\n").as_bytes());
}

fn write_stream(
    out: &mut Vec<u8>,
    me: ObjRef,
    offsets: &[(ObjRef, usize)],
    size: u32,
    trailer: &str,
    xref_at: usize,
) -> Result<(), RewriteError> {
    let mut data = Vec::with_capacity(offsets.len() * 7);
    for (r, offset) in offsets {
        let offset = u32::try_from(*offset).map_err(|_| RewriteError::TooLarge)?;
        data.push(1);
        data.extend_from_slice(&offset.to_be_bytes());
        data.extend_from_slice(&r.generation.to_be_bytes());
    }
    let mut index = String::new();
    for (first, count) in runs(offsets) {
        let _ = write!(index, "{first} {count} ");
    }
    let dict = format!(
        "<< /Type /XRef /Size {size} /W [1 4 2] /Index [{}]{trailer} /Length {} >>",
        index.trim_end(),
        data.len()
    );
    out.extend_from_slice(format!("{} {} obj\n{dict}\nstream\n", me.num, me.generation).as_bytes());
    out.extend_from_slice(&data);
    out.extend_from_slice(b"\nendstream\nendobj\n");
    out.extend_from_slice(format!("startxref\n{xref_at}\n%%EOF\n").as_bytes());
    Ok(())
}

/// The syntax of a stream object with the dictionary entries `entries` (without `/Length`).
pub(crate) fn stream_body(entries: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!("<<{entries} /Length {} >>\nstream\n", data.len()).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn consecutive_numbers_share_a_subsection() {
        let offsets: Vec<(ObjRef, usize)> = [4, 5, 9, 10, 11, 20]
            .iter()
            .map(|n| (ObjRef::new(*n, 0), 0))
            .collect();

        assert_eq!(runs(&offsets), vec![(4, 2), (9, 3), (20, 1)]);
        assert_eq!(runs(&[]), vec![]);
    }

    #[test]
    fn stream_body_declares_the_data_length() {
        let body = stream_body(" /Type /Foo", b"0 0 m");

        assert_eq!(
            String::from_utf8_lossy(&body),
            "<< /Type /Foo /Length 5 >>\nstream\n0 0 m\nendstream"
        );
    }

    fn parse(bytes: &[u8]) -> RawDocument {
        RawDocument::parse(std::sync::Arc::new(bytes.to_vec())).unwrap()
    }

    /// A file of a catalog (1) and a page tree (2) whose table lists objects 0 to 4, 3 and 4
    /// free, under a trailer of `/Size size`; and the offset of its `xref` keyword.
    fn table_file(size: u32) -> (Vec<u8>, usize) {
        let mut out = b"%PDF-1.7\n".to_vec();
        let one = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        let two = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n");
        let xref = out.len();
        out.extend_from_slice(
            format!(
                "xref\n0 5\n0000000000 65535 f \n{one:010} 00000 n \n{two:010} 00000 n \n\
                 0000000000 00001 f \n0000000000 00001 f \ntrailer\n<< /Size {size} /Root 1 0 R >>\n\
                 startxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        (out, xref)
    }

    #[test]
    fn numbers_are_allocated_past_the_highest_xref_entry_even_a_free_one() {
        // The table lists 0 to 4 (3 and 4 free) but the trailer says /Size 3.
        let (bytes, _) = table_file(3);
        let mut update = Update::new(&parse(&bytes));

        let fresh = [update.alloc(), update.alloc()];

        assert_eq!(fresh, [ObjRef::new(5, 0), ObjRef::new(6, 0)]);
        // Smoke: a trailer /Size past the table wins.
        let (bytes, _) = table_file(9);
        assert_eq!(Update::new(&parse(&bytes)).alloc(), ObjRef::new(9, 0));
    }

    #[test]
    fn a_file_without_objects_allocates_from_object_one() {
        // A header and nothing else: no xref, no trailer, no object. Object 0 heads the free
        // list and is never allocated.
        let mut update = Update::new(&parse(b"%PDF-1.7\n"));

        let fresh = [update.alloc(), update.alloc()];

        assert_eq!(fresh, [ObjRef::new(1, 0), ObjRef::new(2, 0)]);
        // Smoke: one object found without a cross-reference table is allocated past.
        let found = parse(b"%PDF-1.7\n1 0 obj\nnull\nendobj\n");
        assert_eq!(Update::new(&found).alloc(), ObjRef::new(2, 0));
    }

    #[test]
    fn the_update_starts_on_a_line_of_its_own() {
        // The table file without its last end of line: it ends `%%EOF`.
        let (mut bytes, prev) = table_file(3);
        bytes.pop();
        let raw = parse(&bytes);
        let mut update = Update::new(&raw);
        let probe = update.alloc();
        update.put(probe, b"<< /Probe true >>".to_vec());

        let out = update.finish(&raw, &bytes).unwrap();

        let object = "5 0 obj\n<< /Probe true >>\nendobj\n";
        let at = bytes.len() + 1;
        let xref_at = at + object.len();
        let tail = format!(
            "\n{object}xref\n5 1\n{at:010} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R /Prev {prev} >>\n\
             startxref\n{xref_at}\n%%EOF\n"
        );
        assert_eq!(
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&[bytes.as_slice(), tail.as_bytes()].concat())
        );
        // Smoke: a file that ends a line gets no blank one.
        let (bytes, _) = table_file(3);
        let raw = parse(&bytes);
        let mut update = Update::new(&raw);
        let probe = update.alloc();
        update.put(probe, b"<< /Probe true >>".to_vec());
        let out = update.finish(&raw, &bytes).unwrap();
        assert_eq!(&out[bytes.len()..bytes.len() + 8], b"5 0 obj\n");
    }

    #[test]
    fn an_update_with_nothing_to_add_to_a_stream_file_is_its_cross_reference_stream_alone() {
        // A catalog (1), a page tree (2) and a cross-reference stream (3): the update adds
        // object 4, a stream listing only itself.
        let mut w = pdfxray_fixtures::PdfWriter::new(pdfxray_fixtures::PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [] /Count 0 >>");
        w.finish_xref_stream(3, &pdfxray_fixtures::Trailer::new(1))
            .unwrap();
        let file = w.into_output().unwrap();
        let (bytes, prev) = (file.bytes, file.revisions[0].xref_offset);
        let raw = parse(&bytes);
        let id = raw.trailer().unwrap().get(b"ID").unwrap().value.to_string();

        let out = Update::new(&raw).finish(&raw, &bytes).unwrap();

        let at = bytes.len();
        let offset = u32::try_from(at).unwrap().to_be_bytes();
        let row = [1, offset[0], offset[1], offset[2], offset[3], 0, 0];
        let expected = [
            bytes.as_slice(),
            format!(
                "4 0 obj\n<< /Type /XRef /Size 5 /W [1 4 2] /Index [4 1] /Root 1 0 R /ID {id} /Prev \
                 {prev} /Length 7 >>\nstream\n"
            )
            .as_bytes(),
            &row,
            format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").as_bytes(),
        ]
        .concat();
        assert_eq!(out, expected);
        // Smoke: the original bytes are untouched.
        assert_eq!(&out[..bytes.len()], bytes.as_slice());
    }
}
