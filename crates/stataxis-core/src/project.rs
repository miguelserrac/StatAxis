//! Versioned `.stataxis` project file.

use crate::{t, tf};
use crate::{events::now_ms, DataSource, Result, ResultRecord, StatError, TransformStep, DEFAULT_SEED};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "stataxis-project";
pub const FORMAT_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetEntry {
    pub id: String,
    pub name: String,
    pub source: DataSource,
    #[serde(default)]
    pub recipe: Vec<TransformStep>,
    /// Tables created or edited in the project: Parquet in base 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

/// Configured model that can be executed again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedModel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub params: serde_json::Value,
    /// Condition that the rows must meet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReportBlock {
    /// `level` 1 is a section and 2 a subsection.
    Heading { id: String, text: String, #[serde(default = "first_level")] level: u8 },
    Note { id: String, text: String },
    /// `parts` changes how each table, figure or text of the result appears.
    Result { id: String, result_id: String, #[serde(default)] comment: String, #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] parts: BTreeMap<String, Part> },
    /// Picture of the project; `width` is a percentage of the text width.
    Image { id: String, image_id: String, #[serde(default)] title: String, #[serde(default, skip_serializing_if = "Option::is_none")] number: Option<String>, #[serde(default = "full_width")] width: u8 },
}

pub fn first_level() -> u8 {
    1
}

pub fn full_width() -> u8 {
    100
}

/// Presence, number and title of one element of a result in the report. The
/// keys are `chart:<id>`, `table:<id>`, `title`, `metrics`, `equation`,
/// `interpretation` and `assumptions`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Written number such as `9b`; the automatic one is used otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Cover, header and optional contents of the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportLayout {
    pub cover: bool,
    pub subtitle: String,
    /// One per line.
    pub authors: String,
    pub date: String,
    /// Pictures of the project shown at the top of the cover.
    pub logos: Vec<String>,
    /// Text at the top of every page.
    pub header: String,
    pub page_numbers: bool,
    /// Data, seed and date under every result.
    pub provenance: bool,
    /// Closing section with the data and their steps.
    pub datasets: bool,
}

impl Default for ReportLayout {
    fn default() -> Self {
        Self { cover: false, subtitle: String::new(), authors: String::new(), date: String::new(), logos: vec![], header: String::new(), page_numbers: true, provenance: true, datasets: true }
    }
}

/// PNG or JPEG picture stored in the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageEntry {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// Base 64.
    pub data: String,
}

impl ReportBlock {
    pub fn id(&self) -> &str {
        match self {
            Self::Heading { id, .. } | Self::Note { id, .. } | Self::Result { id, .. } | Self::Image { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectManifest {
    pub format: String,
    pub version: u32,
    pub app_version: String,
    pub name: String,
    pub created_at: i64,
    pub modified_at: i64,
    pub seed: u64,
    #[serde(default)]
    pub datasets: Vec<DatasetEntry>,
    #[serde(default)]
    pub models: Vec<SavedModel>,
    /// Results pinned to the report.
    #[serde(default)]
    pub results: Vec<ResultRecord>,
    #[serde(default)]
    pub report: Vec<ReportBlock>,
    #[serde(default)]
    pub layout: ReportLayout,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageEntry>,
    #[serde(default)]
    pub notes: String,
}

impl ProjectManifest {
    pub fn new(name: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            format: FORMAT.into(),
            version: FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").into(),
            name: name.into(),
            created_at: now,
            modified_at: now,
            seed: DEFAULT_SEED,
            datasets: Vec::new(),
            models: Vec::new(),
            results: Vec::new(),
            report: Vec::new(),
            layout: ReportLayout::default(),
            images: Vec::new(),
            notes: String::new(),
        }
    }

    pub fn from_json(text: &str) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(text)?;
        if value.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err(StatError::Parse(t!("el archivo no es un proyecto de StatAxis.").into()));
        }
        let version = value.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
        if version == 0 || version > u64::from(FORMAT_VERSION) {
            return Err(StatError::Parse(tf!("el proyecto usa la versión de formato {}; esta aplicación admite hasta la {}.", version, FORMAT_VERSION)));
        }
        Ok(serde_json::from_value(value)?)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| StatError::io(path.display().to_string(), e))?;
        Self::from_json(&text)
    }

    /// Writes to a temporary file first so a failure never truncates a project.
    pub fn save(&self, path: &Path) -> Result<()> {
        let fail = |e: std::io::Error| StatError::io(path.display().to_string(), e);
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?).map_err(fail)?;
        std::fs::rename(&tmp, path).map_err(fail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{ImputeMethod, JoinKind, JoinSpec};

    #[test]
    fn round_trip_on_disk() {
        let mut p = ProjectManifest::new("Demo");
        p.datasets.push(DatasetEntry {
            id: "d1".into(),
            name: "ventas".into(),
            source: DataSource::Join {
                left: "a".into(),
                right: "b".into(),
                spec: JoinSpec { kind: JoinKind::Left, left_on: vec!["k".into()], right_on: vec!["k".into()] },
            },
            recipe: vec![TransformStep::Impute { column: "x".into(), method: ImputeMethod::Median, value: serde_json::Value::Null }],
            data: None,
        });
        p.report.push(ReportBlock::Note { id: "n".into(), text: "Nota".into() });
        let path = std::env::temp_dir().join(format!("stataxis-{}.stataxis", uuid::Uuid::new_v4()));
        p.save(&path).unwrap();
        assert_eq!(ProjectManifest::load(&path).unwrap(), p);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_foreign_and_newer_files() {
        assert!(ProjectManifest::from_json("{}").is_err());
        assert!(ProjectManifest::from_json(r#"{"format":"stataxis-project","version":99}"#).is_err());
        assert!(ProjectManifest::from_json("no json").is_err());
    }
}
