//! Versioned `.stataxis` project file.

use crate::{t, tf};
use crate::{events::now_ms, DataSource, Result, ResultRecord, StatError, TransformStep, DEFAULT_SEED};
use serde::{Deserialize, Serialize};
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
    Heading { id: String, text: String },
    Note { id: String, text: String },
    Result { id: String, result_id: String, #[serde(default)] comment: String },
}

impl ReportBlock {
    pub fn id(&self) -> &str {
        match self {
            Self::Heading { id, .. } | Self::Note { id, .. } | Self::Result { id, .. } => id,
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
