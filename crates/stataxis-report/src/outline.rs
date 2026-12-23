//! Numbers of the tables and figures, and words of each section.

use crate::{Block, Document, TABLE_ROWS};
use serde::Serialize;
use stataxis_core::i18n::{self, local};
use stataxis_core::{project::Part, t, AnalysisResult, ResultTable};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Table,
    Figure,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Caption {
    pub kind: Kind,
    pub number: String,
    /// Whether the number follows the order of the document.
    pub auto: bool,
    pub title: String,
    /// Place in the document among all the tables and figures.
    #[serde(skip)]
    pub place: u32,
}

impl Caption {
    /// `Tabla` or `Figura`.
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Table => t!("Tabla"),
            Kind::Figure => t!("Figura"),
        }
    }

    /// `Tabla 9b.`
    pub fn label(&self) -> String {
        format!("{} {}.", self.name(), self.number)
    }
}

/// Counters of each kind of element.
#[derive(Default)]
struct Counter {
    table: u32,
    figure: u32,
    all: u32,
}

impl Counter {
    /// The next number, or the written one. After a written number the count
    /// goes on from its first digits: 9, 9b, 10.
    fn next(&mut self, kind: Kind, written: Option<&str>, title: String) -> Caption {
        self.all += 1;
        let place = self.all;
        let last = match kind {
            Kind::Table => &mut self.table,
            Kind::Figure => &mut self.figure,
        };
        match written.map(str::trim).filter(|w| !w.is_empty()) {
            Some(w) => {
                let digits: String = w.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
                if let Ok(n) = digits.parse() {
                    *last = n;
                }
                Caption { kind, number: w.into(), auto: false, title, place }
            }
            None => {
                *last += 1;
                Caption { kind, number: last.to_string(), auto: true, title, place }
            }
        }
    }
}

pub(crate) fn chart_key(id: &str) -> String {
    format!("chart:{id}")
}
pub(crate) fn table_key(id: &str) -> String {
    format!("table:{id}")
}
pub(crate) fn hidden(parts: &BTreeMap<String, Part>, key: &str) -> bool {
    parts.get(key).is_some_and(|p| p.hidden)
}
/// Title of the result in the report, which can be another one.
pub(crate) fn heading(r: &AnalysisResult, parts: &BTreeMap<String, Part>) -> Option<String> {
    (!hidden(parts, "title")).then(|| parts.get("title").and_then(|p| p.title.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| r.title.clone()))
}

/// Captions of each block by element; what is hidden has none.
pub fn captions(d: &Document) -> Vec<BTreeMap<String, Caption>> {
    let mut count = Counter::default();
    d.blocks
        .iter()
        .map(|b| match b {
            Block::Result { record, parts, .. } => {
                let r = &record.result;
                let charts = r.charts.iter().map(|c| (chart_key(&c.id), Kind::Figure, c.styled().title));
                let tables = r.tables.iter().map(|t| (table_key(&t.id), Kind::Table, t.title.clone()));
                charts
                    .chain(tables)
                    .filter(|(key, ..)| !hidden(parts, key))
                    .map(|(key, kind, title)| {
                        let part = parts.get(&key);
                        let title = part.and_then(|p| p.title.clone()).filter(|t| !t.trim().is_empty()).unwrap_or(title);
                        let caption = count.next(kind, part.and_then(|p| p.number.as_deref()), title);
                        (key, caption)
                    })
                    .collect()
            }
            Block::Image { title, number, .. } => BTreeMap::from([("image".into(), count.next(Kind::Figure, number.as_deref(), title.clone()))]),
            _ => BTreeMap::new(),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub block: String,
    pub key: String,
    #[serde(flatten)]
    pub caption: Caption,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectionWords {
    pub title: String,
    pub level: u8,
    /// Words of the text, and of its tables and captions.
    pub words: usize,
    pub tables: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outline {
    pub items: Vec<Item>,
    pub sections: Vec<SectionWords>,
    pub words: usize,
    pub tables: usize,
}

/// Words with some letter or digit.
pub fn words(text: &str) -> usize {
    local(text).split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

fn table_words(t: &ResultTable) -> usize {
    let cells = t.rows.iter().take(TABLE_ROWS).flat_map(|r| r.iter().zip(&t.columns).map(|(v, c)| words(&v.display(c.format))));
    t.columns.iter().map(|c| words(&c.label)).chain(cells).sum()
}

/// Numbers and words of the report, section by section.
pub fn outline(d: &Document) -> Outline {
    i18n::with(d.lang, || count(d))
}

fn count(d: &Document) -> Outline {
    let captions = captions(d);
    let mut sections = vec![SectionWords { title: t!("Antes del primer apartado").into(), level: 1, words: words(&d.notes), tables: 0 }];
    let mut items = vec![];
    for (i, (b, own)) in d.blocks.iter().zip(&captions).enumerate() {
        let (mut text, mut tables) = (0, 0);
        match b {
            Block::Heading { text, level } => {
                sections.push(SectionWords { title: text.clone(), level: *level, words: words(text), tables: 0 });
            }
            Block::Note { text: note } => text = words(note),
            Block::Image { .. } => {}
            Block::Result { record, comment, parts } => {
                let r = &record.result;
                text = words(comment);
                if let Some(h) = heading(r, parts) {
                    text += words(&h) + words(&r.subtitle);
                }
                if !hidden(parts, "equation") {
                    text += words(&r.equation);
                }
                if !hidden(parts, "interpretation") {
                    text += r.interpretation.iter().map(|t| words(t)).sum::<usize>();
                }
                if !hidden(parts, "assumptions") {
                    text += r.assumptions.iter().map(|a| words(&a.name) + 1 + words(&a.explanation)).sum::<usize>();
                }
                if !hidden(parts, "metrics") {
                    tables += r.metrics.iter().map(|m| words(&m.label) + words(&m.value.display(m.format))).sum::<usize>();
                }
                tables += r.tables.iter().filter(|t| !hidden(parts, &table_key(&t.id))).map(table_words).sum::<usize>();
            }
        }
        tables += own.values().map(|c| 2 + words(&c.title)).sum::<usize>();
        if let Some(s) = sections.last_mut() {
            s.words += text;
            s.tables += tables;
        }
        let block = d.ids.get(i).cloned().unwrap_or_default();
        items.extend(own.iter().map(|(key, caption)| Item { block: block.clone(), key: key.clone(), caption: caption.clone() }));
    }
    if sections[0].words + sections[0].tables == 0 {
        sections.remove(0);
    }
    items.sort_by_key(|i| i.caption.place);
    let (words, tables) = (sections.iter().map(|s| s.words).sum(), sections.iter().map(|s| s.tables).sum());
    Outline { items, sections, words, tables }
}
