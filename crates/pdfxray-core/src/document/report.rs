//! A veraPDF report attached to the document, with each failed check resolved to the node it
//! concerns.

use std::sync::{Arc, PoisonError};

use super::Document;
use crate::capture::StreamRef;
use crate::validation::{Locator, Report, ValidationRun, locate_static};
use crate::{NodeId, PageIx, ResKind};

impl Document {
    /// Attaches a veraPDF report, replacing any previous one. Each failed check is resolved to
    /// the node it concerns where possible.
    ///
    /// Takes `&self` so a document shared between threads can be validated; readers holding the
    /// previous run keep it until they drop their handle.
    pub fn set_validation(&self, report: &Report) {
        let run = Arc::new(ValidationRun::from_report(report, |l| self.locate(l)));
        *self.validation.write().unwrap_or_else(PoisonError::into_inner) = Some(run);
    }

    /// The attached validation run, if any: a handle to the run as it was when asked, unaffected
    /// by a later [`Document::set_validation`].
    pub fn validation(&self) -> Option<Arc<ValidationRun>> {
        self.validation
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Resolves a veraPDF locator to a node: operators via the captured page content (veraPDF
    /// counts operators of the page's own content, like `OpRecord::local_ix`), fonts via the
    /// page's resources, annotations to their page.
    fn locate(&self, locator: &Locator) -> Option<NodeId> {
        let id = match locator {
            Locator::ContentOperator { page, operator_index } => self
                .captured(*page)
                .and_then(|c| {
                    c.ops.iter().find(|op| {
                        matches!(op.stream, StreamRef::PageContent { .. }) && op.local_ix == *operator_index
                    })
                })
                .map_or(NodeId::Page(*page), |op| NodeId::Op {
                    page: *page,
                    ix: op.ix,
                }),
            Locator::Annotation { page, .. } => NodeId::Page(*page),
            Locator::Font {
                page: Some(page),
                name,
            } => {
                match (
                    self.page(*page).and_then(|p| p.obj),
                    self.font_resource_named(*page, name),
                ) {
                    (Some(owner), Some(res)) => NodeId::Resource {
                        owner,
                        kind: ResKind::Font,
                        name: res,
                    },
                    _ => NodeId::Page(*page),
                }
            }
            Locator::Font { page: None, .. } => NodeId::Document,
            other => locate_static(other)?,
        };
        match &id {
            NodeId::Page(p) | NodeId::MarkedContent { page: p, .. } | NodeId::Op { page: p, .. }
                if self.page(*p).is_none() =>
            {
                None
            }
            _ => Some(id),
        }
    }

    /// The resource name (e.g. `F1`) under which `page`'s resources hold the font whose
    /// `/BaseFont` is `base_font`.
    fn font_resource_named(&self, page: PageIx, base_font: &str) -> Option<String> {
        let owner = self.page(page)?.resources_from?;
        let owner_obj = self.objects.get(owner)?;
        let resources = self
            .raw
            .resolve(&owner_obj.value.value.as_dict()?.get(b"Resources")?.value)
            .into_owned();
        let fonts = self
            .raw
            .resolve(&resources.as_dict()?.get(b"Font")?.value)
            .into_owned();
        fonts.as_dict()?.entries.iter().find_map(|(key, value)| {
            let font = self.raw.resolve(&value.value).into_owned();
            let base = font.as_dict()?.get_name(b"BaseFont")?.to_string();
            (base.trim_start_matches('/') == base_font)
                .then(|| key.value.to_string().trim_start_matches('/').to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use pdfxray_fixtures::writer::{PdfVersion, PdfWriter, Trailer};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::validation::{Finding, Locator, RuleId, Status};

    /// A failed check of an arbitrary rule, located by `locator`.
    fn failed(locator: Locator) -> Finding {
        Finding {
            rule: RuleId {
                specification: "ISO 14289-1:2014".to_owned(),
                clause: "7.1".to_owned(),
                test_number: 3,
            },
            description: "content is tagged".to_owned(),
            status: Status::Failed,
            context: String::new(),
            locator,
            error_message: None,
            error_arguments: Vec::new(),
            object: "SEContentItem".to_owned(),
            tags: Vec::new(),
        }
    }

    #[test]
    fn a_content_operator_is_found_by_its_index_in_the_page_stream_not_among_form_operators() {
        // Page content `q /Fm0 Do Q 0 0 10 10 re f`; the form paints `0 0 5 5 re f`. In
        // execution order the form's two operators run after the `Do`, so the page's own
        // operator 3 (`re`) is the sixth operator executed, index 5.
        let mut w = PdfWriter::new(PdfVersion::V1_7);
        w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
        w.object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        w.object(
            3,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /Fm0 5 0 R >> >> /Contents 4 0 R >>",
        );
        w.stream(4, "", b"q /Fm0 Do Q 0 0 10 10 re f");
        w.stream(
            5,
            "/Type /XObject /Subtype /Form /BBox [0 0 100 100]",
            b"0 0 5 5 re f",
        );
        w.finish_table(&Trailer::new(1)).unwrap();
        let doc = Document::from_bytes("form.pdf", w.into_output().unwrap().bytes).unwrap();
        let report = Report {
            profile: "PDF/UA-1 validation profile".to_owned(),
            compliant: false,
            checks_passed: 0,
            checks_failed: 2,
            findings: vec![
                failed(Locator::ContentOperator {
                    page: 0,
                    operator_index: 3,
                }),
                failed(Locator::ContentOperator {
                    page: 0,
                    operator_index: 9,
                }),
            ],
            verapdf_version: None,
            raw_xml: String::new(),
        };

        doc.set_validation(&report);

        let targets: Vec<Option<NodeId>> = doc
            .validation()
            .unwrap()
            .findings
            .iter()
            .map(|f| f.target.clone())
            .collect();
        // An index past the page's operators falls back to the page.
        assert_eq!(
            targets,
            [Some(NodeId::Op { page: 0, ix: 5 }), Some(NodeId::Page(0))]
        );
        // Smoke: operator 5 is the page's `re`, the fourth operator of its own stream.
        let op = &doc.captured(0).unwrap().ops[5];
        assert_eq!(
            (op.operator.as_str(), &op.stream, op.local_ix),
            ("re", &StreamRef::PageContent { index: 0 }, 3)
        );
    }
}
