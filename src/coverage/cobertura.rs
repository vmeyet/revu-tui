//! Reads Cobertura XML as a stream, keeping only the lines of the files asked for.
use super::paths::place;
use crate::forge::{JobReport, LineCoverage, NoCoverage, ProjectPath};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::BTreeSet;
use std::io::BufRead;

/// GitLab's own limit on `<source>` folders; each file is looked up under all of them.
const MAX_SOURCES: usize = 100;
/// Far past the eight levels of the format: deeper is no report, and open elements take memory.
const MAX_DEPTH: usize = 32;

/// The elements whose place in the document matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Element {
    Coverage,
    Source,
    Class,
    Lines,
    Line,
    Other,
}

impl Element {
    fn named(name: &str) -> Self {
        match name {
            "coverage" => Element::Coverage,
            "source" => Element::Source,
            "class" => Element::Class,
            "lines" => Element::Lines,
            "line" => Element::Line,
            _ => Element::Other,
        }
    }
}

/// Reads the reports in `xml`, one after the other: a job whose report path matches several files uploads them as one.
/// Anything out of place fails the whole of it, since a report read in part shows lines as not covered that a test ran.
pub(super) fn read(xml: impl BufRead, checkout: &ProjectPath, wanted: &BTreeSet<String>) -> Result<JobReport, NoCoverage> {
    let mut xml = Reader::from_reader(xml);
    xml.config_mut().expand_empty_elements = true;
    let mut walk = Walk {
        checkout,
        wanted,
        report: JobReport::default(),
        open: vec![],
        sources: vec![],
        class: None,
        has_report: false,
        place: Placed::NoFile,
    };
    let mut buffer = Vec::new();
    loop {
        match xml.read_event_into(&mut buffer).map_err(|_error| NoCoverage::Unreadable)? {
            Event::Start(element) => walk.enter(&element)?,
            Event::End(_) => walk.leave()?,
            Event::Text(text) => walk.text(&text)?,
            Event::CData(text) => walk.text(&text)?,
            // `&name;` in a text: no folder needs one, and revu expands none.
            Event::GeneralRef(_) if matches!(walk.open.last(), None | Some(Element::Source)) => return Err(NoCoverage::Unreadable),
            Event::Eof => return walk.finish(),
            _ => {}
        }
        buffer.clear();
    }
}

struct Walk<'a> {
    checkout: &'a ProjectPath,
    wanted: &'a BTreeSet<String>,
    report: JobReport,
    /// The elements around the next one, outermost first.
    open: Vec<Element>,
    /// The `<source>` folders of the report being read.
    sources: Vec<String>,
    /// The wanted file the open `<class>` is, if it is one.
    class: Option<String>,
    has_report: bool,
    place: Placed,
}

/// Whether the report being read named a file yet, and one of the checkout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placed {
    NoFile,
    Outside,
    InCheckout,
}

impl Walk<'_> {
    fn enter(&mut self, start: &BytesStart<'_>) -> Result<(), NoCoverage> {
        let element = Element::named(start.name().0);
        match (self.open.as_slice(), element) {
            ([], Element::Coverage) => self.start_report(),
            ([], _) => return Err(NoCoverage::Unreadable),
            (open, _) if open.len() == MAX_DEPTH => return Err(NoCoverage::TooBig),
            (_, Element::Source) if self.sources.len() == MAX_SOURCES => return Err(NoCoverage::TooBig),
            (_, Element::Source) => self.sources.push(String::new()),
            (_, Element::Class) => self.class = self.wanted_file(&attribute(start, "filename")?)?,
            // The `<lines>` of a `<method>` count calls of the function, not runs of its lines.
            ([.., Element::Class, Element::Lines], Element::Line) => self.line(start)?,
            _ => {}
        }
        self.open.push(element);
        Ok(())
    }

    fn start_report(&mut self) {
        self.sources.clear();
        self.has_report = true;
        self.place = Placed::NoFile;
    }

    /// A report whose files are all outside the checkout ran somewhere revu cannot follow, as a container.
    fn leave(&mut self) -> Result<(), NoCoverage> {
        match self.open.pop() {
            Some(Element::Class) => self.class = None,
            Some(Element::Coverage) if self.place == Placed::Outside => return Err(NoCoverage::UnknownPaths),
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), NoCoverage> {
        match (self.open.last(), self.sources.last_mut()) {
            (Some(Element::Source), Some(source)) => source.push_str(text.trim()),
            (None, _) if !text.trim().is_empty() => return Err(NoCoverage::Unreadable),
            _ => {}
        }
        Ok(())
    }

    fn wanted_file(&mut self, filename: &str) -> Result<Option<String>, NoCoverage> {
        let path = place(self.checkout, &self.sources, filename)?;
        match path {
            Some(_) => self.place = Placed::InCheckout,
            None if self.place == Placed::NoFile => self.place = Placed::Outside,
            None => {}
        }
        Ok(path.filter(|path| self.wanted.contains(path)))
    }

    fn line(&mut self, start: &BytesStart<'_>) -> Result<(), NoCoverage> {
        let Some(path) = &self.class else { return Ok(()) };
        let number = attribute(start, "number")?.parse().map_err(|_error| NoCoverage::Unreadable)?;
        let hits: u64 = attribute(start, "hits")?.parse().map_err(|_error| NoCoverage::Unreadable)?;
        let says = if hits > 0 { LineCoverage::Covered } else { LineCoverage::NotCovered };
        self.report.entry(path.clone()).or_default().record(number, says);
        Ok(())
    }

    /// The end of the text: a report cut short leaves an element open, and an empty file holds none.
    fn finish(self) -> Result<JobReport, NoCoverage> {
        if self.open.is_empty() && self.has_report { Ok(self.report) } else { Err(NoCoverage::Unreadable) }
    }
}

/// The value of an attribute the format requires; the only entities it takes are XML's own five and characters by number.
fn attribute(start: &BytesStart<'_>, name: &str) -> Result<String, NoCoverage> {
    let found = start.try_get_attribute(name).map_err(|_error| NoCoverage::Unreadable)?.ok_or(NoCoverage::Unreadable)?;
    Ok(found.normalized_value(XmlVersion::Implicit1_0).map_err(|_error| NoCoverage::Unreadable)?.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const CHARGE: &str = "packages/pay/src/charge.ts";

    fn read_text(xml: &str) -> Result<JobReport, NoCoverage> {
        read(xml.as_bytes(), &"acme/widgets".into(), &[CHARGE.to_owned()].into())
    }

    /// A report on `charge.ts` whose class holds `lines`.
    fn report(lines: &str) -> String {
        format!(
            "<coverage><sources><source>/builds/acme/widgets/packages/pay</source></sources><packages><package><classes>\
             <class filename=\"src/charge.ts\"><lines>{lines}</lines></class></classes></package></packages></coverage>"
        )
    }

    fn says(report: &JobReport, numbers: impl IntoIterator<Item = u32>) -> Vec<Option<LineCoverage>> {
        numbers.into_iter().map(|number| report.get(CHARGE).and_then(|file| file.line(number))).collect()
    }

    #[test]
    fn the_lines_of_a_wanted_file_are_kept_and_no_other_file() {
        let read = read_text(include_str!("fixtures/pay.xml")).unwrap();
        assert_eq!(read.keys().collect::<Vec<_>>(), [CHARGE]);
        assert_eq!(says(&read, 10..=13), [None, Some(LineCoverage::Covered), Some(LineCoverage::NotCovered), None]);
        assert_eq!(says(&read, [20]), [None], "20 is the call of a method, and 11 has no call as one");
    }

    #[test]
    fn several_reports_in_one_file_are_all_read_each_with_its_own_sources() {
        let other = report("<line number=\"12\" hits=\"1\"/>").replace("packages/pay</source>", "packages/other</source>");
        let both = format!(
            "{}<?xml version=\"1.0\"?>{}{other}",
            report("<line number=\"12\" hits=\"0\"/>"),
            report("<line number=\"13\" hits=\"2\"/>")
        );
        let read = read_text(&both).unwrap();
        assert_eq!(says(&read, [12, 13]), [Some(LineCoverage::NotCovered), Some(LineCoverage::Covered)]);
    }

    #[test]
    fn a_report_cut_short_or_with_a_value_that_is_no_number_is_unreadable() {
        let whole = report("<line number=\"12\" hits=\"1\"/>");
        assert!(read_text(&whole).is_ok());
        for broken in [
            &whole[..whole.len() - "</coverage>".len()],
            &whole.replace("hits=\"1\"", "hits=\"many\""),
            &whole.replace(" hits=\"1\"", ""),
            &whole.replace("filename", "file"),
            "<html><body>Sign in</body></html>",
            "",
            "Error: disk full",
            &format!("{whole} and more"),
        ] {
            assert_eq!(read_text(broken), Err(NoCoverage::Unreadable), "{broken}");
        }
    }

    #[test]
    fn a_report_that_ran_elsewhere_fails_the_one_uploaded_with_it() {
        let here = report("<line number=\"12\" hits=\"0\"/>");
        let in_container = here.replace("/builds/acme/widgets/packages/pay", "/app").replace("src/charge.ts", "/app/src/charge.ts");
        assert_eq!(read_text(&format!("{here}{in_container}")), Err(NoCoverage::UnknownPaths));
    }

    #[test]
    fn too_many_sources_or_levels_are_too_big() {
        let sources = format!("<coverage>{}</coverage>", "<source/>".repeat(MAX_SOURCES + 1));
        let levels = format!("<coverage>{}", "<a>".repeat(MAX_DEPTH));
        assert_eq!((read_text(&sources), read_text(&levels)), (Err(NoCoverage::TooBig), Err(NoCoverage::TooBig)));
    }

    #[test]
    fn no_entity_a_report_declares_is_expanded() {
        let bomb = "<!DOCTYPE coverage [<!ENTITY a \"src/charge.ts\"><!ENTITY b \"&a;&a;&a;\"><!ENTITY f SYSTEM \"file:///etc/passwd\">]>";
        let whole = report("<line number=\"12\" hits=\"1\"/>");
        assert!(read_text(&format!("{bomb}{whole}")).is_ok(), "declared and not used");
        for entity in ["&a;", "&b;", "&f;"] {
            let in_attribute = whole.replace("src/charge.ts", entity);
            let in_text = whole.replace("/builds/acme", entity);
            assert_eq!(read_text(&format!("{bomb}{in_attribute}")), Err(NoCoverage::Unreadable), "{entity}");
            assert_eq!(read_text(&format!("{bomb}{in_text}")), Err(NoCoverage::Unreadable), "{entity}");
        }
    }

    proptest! {
        #[test]
        fn any_text_is_refused_or_gives_wanted_files_only(text in "(<coverage>|<class filename=\"(src/a|packages/pay/src/charge.ts)\">|</?lines>|<line number=\"[0-9]{0,12}\" hits=\"-?[0-9]{0,3}\"/>|</class>|</coverage>|&[a-z]{0,3};|[<>\"!\\[]){0,30}") {
            if let Ok(report) = read_text(&text) {
                prop_assert!(report.keys().all(|path| path == CHARGE));
            }
        }
    }
}
