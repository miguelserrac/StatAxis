//! Report notebook and its exporters.

mod docx;
mod html;
mod markdown;
mod outline;
mod picture;
pub mod svg;
mod xlsx;

pub use docx::to_docx;
pub use html::to_html;
pub use markdown::to_markdown;
pub use outline::{outline, words, Outline};
pub use picture::{data_url, picture};
pub use xlsx::to_xlsx;

use stataxis_core::{t, tf};
use serde::{Deserialize, Serialize};
use stataxis_core::project::{ImageEntry, Part, ReportBlock, ReportLayout};
use stataxis_core::{events::now_ms, i18n, Lang, ProjectManifest, Result, ResultRecord, StatError};
use std::collections::BTreeMap;
use std::path::Path;

/// Rows printed per table in HTML and Markdown; XLSX and JSON keep them all.
pub(crate) const TABLE_ROWS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading { text: String, #[serde(default = "stataxis_core::project::first_level")] level: u8 },
    Note { text: String },
    Result { record: Box<ResultRecord>, comment: String, #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] parts: BTreeMap<String, Part> },
    Image { image_id: String, title: String, #[serde(default, skip_serializing_if = "Option::is_none")] number: Option<String>, #[serde(default = "stataxis_core::project::full_width")] width: u8 },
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
    #[serde(default)]
    pub layout: ReportLayout,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageEntry>,
    pub datasets: Vec<stataxis_core::project::DatasetEntry>,
    pub blocks: Vec<Block>,
    /// Identifiers of the blocks in the notebook.
    #[serde(skip)]
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Html,
    Markdown,
    Json,
    Xlsx,
    Docx,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Markdown => "md",
            Self::Json => "json",
            Self::Xlsx => "xlsx",
            Self::Docx => "docx",
        }
    }
}

impl Document {
    /// Report defined by the notebook of a project, in its order.
    pub fn from_project(p: &ProjectManifest) -> Self {
        let (ids, blocks) = p
            .report
            .iter()
            .filter_map(|b| {
                let block = match b {
                    ReportBlock::Heading { text, level, .. } => Block::Heading { text: text.clone(), level: (*level).clamp(1, 2) },
                    ReportBlock::Note { text, .. } => Block::Note { text: text.clone() },
                    ReportBlock::Result { result_id, comment, parts, .. } => {
                        let record = p.results.iter().find(|r| r.id == *result_id)?;
                        Block::Result { record: Box::new(record.clone()), comment: comment.clone(), parts: parts.clone() }
                    }
                    ReportBlock::Image { image_id, title, number, width, .. } => {
                        p.images.iter().find(|i| i.id == *image_id)?;
                        Block::Image { image_id: image_id.clone(), title: title.clone(), number: number.clone(), width: (*width).clamp(10, 100) }
                    }
                };
                Some((b.id().to_string(), block))
            })
            .unzip();
        Self {
            notes: p.notes.clone(),
            layout: p.layout.clone(),
            images: p.images.clone(),
            datasets: p.datasets.clone(),
            ids,
            ..Self::new(if p.name.trim().is_empty() { t!("Proyecto sin título") } else { &p.name }, blocks)
        }
    }

    pub fn image(&self, id: &str) -> Option<&ImageEntry> {
        self.images.iter().find(|i| i.id == id)
    }

    pub fn new(title: &str, blocks: Vec<Block>) -> Self {
        Self {
            format: "stataxis-report".into(),
            title: title.into(),
            generated_at: now_ms(),
            lang: Lang::default(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            notes: String::new(),
            layout: ReportLayout::default(),
            images: vec![],
            datasets: vec![],
            blocks,
            ids: vec![],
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
        Format::Markdown => Ok(to_markdown(d, None).0.into_bytes()),
        Format::Json => Ok(serde_json::to_vec_pretty(&i18n::render_all(d, d.lang)?)?),
        Format::Xlsx => to_xlsx(d),
        Format::Docx => to_docx(d),
    }
}

/// Writes through a temporary file so a failure never leaves half a report.
pub fn export(d: &Document, format: Format, path: &Path) -> Result<()> {
    let mut bytes = render(d, format)?;
    if format == Format::Markdown {
        // The figures go in a folder next to the text.
        let folder = format!("{}_{}", path.file_stem().unwrap_or_default().to_string_lossy(), i18n::with(d.lang, || i18n::local(t!("figuras")).into_owned()));
        let (text, figures) = to_markdown(d, Some(&folder));
        bytes = text.into_bytes();
        let folder = path.with_file_name(&folder);
        if !figures.is_empty() {
            std::fs::create_dir_all(&folder).map_err(|e| StatError::io(folder.display().to_string(), e))?;
        }
        for (name, figure) in figures {
            write(&folder.join(name), &figure)?;
        }
    }
    write(path, &bytes)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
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
    let day = stataxis_core::table::iso_date(ms.div_euclid(86_400_000) * 86_400_000);
    format!("{day} {:02}:{:02} UTC", s / 3_600, s / 60 % 60)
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

/// Text for a file name: lower case letters and digits.
pub(crate) fn slug(s: &str) -> String {
    let plain = stataxis_core::i18n::local(s).to_lowercase();
    let mut out = String::new();
    for c in plain.chars() {
        match c {
            'á' | 'à' => out.push('a'),
            'é' | 'è' => out.push('e'),
            'í' | 'ï' => out.push('i'),
            'ó' | 'ò' => out.push('o'),
            'ú' | 'ü' => out.push('u'),
            'ñ' => out.push('n'),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ if out.ends_with('-') || out.is_empty() => {}
            _ => out.push('-'),
        }
    }
    out.trim_end_matches('-').into()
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
