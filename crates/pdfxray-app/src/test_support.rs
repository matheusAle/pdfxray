//! Helpers shared by the unit tests of this crate.

use std::time::{Duration, Instant};

use pdfxray_core::Document;

use crate::state::AppState;

/// Opens the generated fixture `name` (see [`pdfxray_fixtures::pdf_path`]).
pub(crate) fn fixture(name: &str) -> Document {
    Document::open(pdfxray_fixtures::pdf_path(name)).unwrap()
}

/// Opens the generated fixture `name` in `state`, as opening it from disk does.
pub(crate) fn install_fixture(state: &mut AppState, name: &str) {
    state.install(
        fixture(name),
        &pdfxray_fixtures::pdf_path(name),
        Duration::ZERO,
        false,
    );
}

/// Calls `probe` until it answers, for at most 30 s; a worker thread answers on its own time.
pub(crate) fn wait_until<T>(mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(answer) = probe() {
            return answer;
        }
        assert!(Instant::now() < deadline, "no answer within 30 s");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// [`pdfxray_fixtures::paint_pages::two_overlapping_pages`] opened in `state`, as opening it
/// from disk does.
pub(crate) fn install_two_overlapping_pages(state: &mut AppState) {
    let doc = Document::from_bytes(
        "two-pages.pdf",
        pdfxray_fixtures::paint_pages::two_overlapping_pages().unwrap(),
    )
    .unwrap();
    state.install(doc, std::path::Path::new("two-pages.pdf"), Duration::ZERO, false);
}

/// A veraPDF report of `findings` against PDF/UA-1, each a rule (`7.1-3`) and where it is.
pub(crate) fn report_of(
    findings: &[(&str, pdfxray_core::validation::Locator)],
) -> pdfxray_core::validation::Report {
    use pdfxray_core::validation::{Finding, Report, RuleId, Status};
    let findings: Vec<Finding> = findings
        .iter()
        .map(|(rule, locator)| {
            let (clause, test) = rule.split_once('-').unwrap();
            Finding {
                rule: RuleId {
                    specification: "ISO 14289-1:2014".to_owned(),
                    clause: clause.to_owned(),
                    test_number: test.parse().unwrap(),
                },
                description: "A requirement".to_owned(),
                status: Status::Failed,
                context: String::new(),
                locator: locator.clone(),
                error_message: None,
                error_arguments: Vec::new(),
                object: String::new(),
                tags: Vec::new(),
            }
        })
        .collect();
    Report {
        profile: "PDF/UA-1 validation profile".to_owned(),
        compliant: false,
        checks_passed: 0,
        checks_failed: u64::try_from(findings.len()).unwrap(),
        findings,
        verapdf_version: None,
        raw_xml: String::new(),
    }
}
