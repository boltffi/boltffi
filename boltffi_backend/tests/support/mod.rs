#![allow(
    dead_code,
    reason = "every integration test crate compiles this module and uses a different subset of it"
)]

mod cases;

use std::{fs, ops::Range, path::PathBuf};

use boltffi_ast::PackageInfo;
use boltffi_binding::{Bindings, Native, lower};
use similar::TextDiff;

use cases::{BASELINE, CASES};

pub use cases::{Case, Target};

pub fn bindings(source: &str) -> Bindings<Native> {
    let file = syn::parse_str(source).expect("valid source fixture");
    let source = boltffi_test_source::scan_file(file, PackageInfo::new("demo", None))
        .expect("fixture should scan");
    lower::<Native>(&boltffi_testing::compiled(source)).expect("fixture should lower")
}

pub fn cases(target: Target) -> impl Iterator<Item = &'static Case> {
    CASES.iter().filter(move |case| case.is_rendered_by(target))
}

pub fn baseline() -> &'static Case {
    case(BASELINE)
}

pub fn case(name: &str) -> &'static Case {
    CASES
        .iter()
        .find(|case| case.name() == name)
        .unwrap_or_else(|| panic!("unknown case `{name}`"))
}

pub fn snapshots(
    target: Target,
    render: impl Fn(&Case) -> String,
) -> impl Iterator<Item = (&'static str, String)> {
    cases(target).map(move |case| {
        let snapshot = match case.base {
            Some(base) => diff(&render(self::case(base)), &render(case)),
            None => render(case),
        };
        (case.name(), snapshot)
    })
}

pub fn diff(base: &str, rendered: &str) -> String {
    let (base, rendered) = (
        format!("{}\n", base.trim_end()),
        format!("{}\n", rendered.trim_end()),
    );
    TextDiff::from_lines(&base, &rendered)
        .unified_diff()
        .context_radius(1)
        .to_string()
}

#[derive(Clone, Debug)]
pub struct Trimmed {
    pub view: String,
    removed: Vec<(String, String)>,
}

impl Trimmed {
    pub fn new(source: &str) -> Self {
        Self {
            view: source.to_owned(),
            removed: Vec::new(),
        }
    }

    pub fn cut(
        self,
        region: impl FnOnce(&str) -> Option<Range<usize>>,
        marker: Option<&str>,
    ) -> Self {
        let Some(region) = region(&self.view) else {
            return self;
        };
        let rejoined = [
            Some(self.view[..region.start].trim_end_matches('\n')).filter(|rest| !rest.is_empty()),
            marker,
            Some(self.view[region.end..].trim_start_matches('\n')).filter(|rest| !rest.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        let removed = (
            marker.unwrap_or_default().to_owned(),
            self.view[region].to_owned(),
        );
        Self {
            view: rejoined,
            removed: self.removed.into_iter().chain([removed]).collect(),
        }
    }

    pub fn runtime(&self) -> String {
        self.removed
            .iter()
            .map(|(marker, text)| {
                [marker.as_str(), text.trim_matches('\n')]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|piece| !piece.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

pub fn item(source: &str, marker: &str) -> Option<Range<usize>> {
    let start = source.find(marker)?;
    let open = start + source[start..].find('{')?;
    source[open..]
        .char_indices()
        .scan(0usize, |depth, (index, character)| match character {
            '{' => {
                *depth += 1;
                Some(None)
            }
            '}' => {
                *depth -= 1;
                Some((*depth == 0).then_some(open + index + character.len_utf8()))
            }
            _ => Some(None),
        })
        .flatten()
        .next()
        .map(|end| start..end)
}

pub fn through_line(source: &str, needle: &str) -> Option<usize> {
    let line = source.find(needle)?;
    source[line..]
        .find('\n')
        .map(|index| line + index + '\n'.len_utf8())
}

pub fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("source")
        .join(format!("{name}.rs"));
    fs::read_to_string(path).expect("source fixture")
}

pub fn fixtures(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| fixture(name))
        .collect::<Vec<_>>()
        .join("\n\n")
}
