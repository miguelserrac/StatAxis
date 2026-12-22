//! Report notebook and its exporters.

mod html;
mod markdown;
pub mod svg;
mod xlsx;

pub use html::to_html;
pub use markdown::to_markdown;
pub use xlsx::to_xlsx;

use stataxis_core::{t, tf};
use serde::{Deserialize, Serialize};
use stataxis_core::project::ReportBlock;
use stataxis_core::{events::now_ms, i18n, Lang, ProjectManifest, Result, ResultRecord, StatError};
use std::path::Path;

/// Rows printed per table in HTML and Markdown; XLSX and JSON keep them all.
pub(crate) const TABLE_ROWS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading { text: String },
    Note { text: String },
    Result { record: Box<ResultRecord>, comment: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format: String,
    pub title: String,
    pub generated_at: i64,
    /// Language of the texts and numbers.
    #[serde(default)]
    pub lang: Lang,
    pub app_version: String,
    pub notes: String,
    pub datasets: Vec<stataxis_core::project::DatasetEntry>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Html,
    Markdown,
    Json,
    Xlsx,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Markdown => "md",
            Self::Json => "json",
            Self::Xlsx => "xlsx",
        }
    }
}

impl Document {
    /// Report defined by the notebook of a project, in its order.
    pub fn from_project(p: &ProjectManifest) -> Self {
        let blocks = p
            .report
            .iter()
            .filter_map(|b| match b {
                ReportBlock::Heading { text, .. } => Some(Block::Heading { text: text.clone() }),
                ReportBlock::Note { text, .. } => Some(Block::Note { text: text.clone() }),
                ReportBlock::Result { result_id, comment, .. } => p
                    .results
                    .iter()
                    .find(|r| r.id == *result_id)
                    .map(|r| Block::Result { record: Box::new(r.clone()), comment: comment.clone() }),
            })
            .collect();
        Self { notes: p.notes.clone(), datasets: p.datasets.clone(), ..Self::new(if p.name.trim().is_empty() { t!("Proyecto sin título") } else { &p.name }, blocks) }
    }

    pub fn new(title: &str, blocks: Vec<Block>) -> Self {
        Self {
            format: "stataxis-report".into(),
            title: title.into(),
            generated_at: now_ms(),
            lang: Lang::default(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            notes: String::new(),
            datasets: vec![],
            blocks,
        }
    }

    pub fn results(&self) -> impl Iterator<Item = &ResultRecord> {
        self.blocks.iter().filter_map(|b| match b {
            Block::Result { record, .. } => Some(record.as_ref()),
            _ => None,
        })
    }
}

/// Serialises the report in memory.
pub fn render(d: &Document, format: Format) -> Result<Vec<u8>> {
    if d.blocks.is_empty() && d.notes.trim().is_empty() {
        return Err(StatError::invalid(t!("El informe está vacío: ancla algún resultado o añade una nota.")));
    }
    match format {
        Format::Html => Ok(to_html(d).into_bytes()),
        Format::Markdown => Ok(to_markdown(d).into_bytes()),
        Format::Json => Ok(serde_json::to_vec_pretty(&i18n::render_all(d, d.lang)?)?),
        Format::Xlsx => to_xlsx(d),
    }
}

/// Writes through a temporary file so a failure never leaves half a report.
pub fn export(d: &Document, format: Format, path: &Path) -> Result<()> {
    let bytes = render(d, format)?;
    let fail = |e: std::io::Error| StatError::io(path.display().to_string(), e);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, bytes).map_err(fail)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

pub(crate) fn date_time(ms: i64) -> String {
    let s = ms.div_euclid(1_000).rem_euclid(86_400);
    format!("{} {:02}:{:02} UTC", stataxis_core::table::iso_date(ms), s / 3_600, s / 60 % 60)
}

/// `Conjunto · semilla · duración`, enough to trace a result.
pub(crate) fn provenance(r: &ResultRecord) -> String {
    let mut parts = vec![];
    if let Some(n) = &r.dataset_name {
        parts.push(tf!("Datos: {}", n));
    }
    if let (Some(f), Some([n, total])) = (&r.filter, r.selected) {
        parts.push(tf!("Selección: {} ({} de {} filas)", f, n, total));
    }
    parts.push(tf!("Semilla: {}", r.seed));
    parts.push(tf!("Calculado: {}", date_time(r.created_at)));
    parts.push(tf!("Id: {}", r.id));
    parts.join(" · ")
}

pub(crate) fn status_label(s: stataxis_core::Status) -> &'static str {
    match s {
        stataxis_core::Status::Ok => t!("Cumple"),
        stataxis_core::Status::Warn => t!("Atención"),
        stataxis_core::Status::Violated => t!("No cumple"),
    }
}

#[cfg(test)]
mod tests;
