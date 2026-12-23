//! Report of the project: pictures, look of the charts, numbers and words.

use super::{lock, new_id, Engine};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use stataxis_core::project::{ImageEntry, ReportBlock};
use stataxis_core::{tf, Chart, ChartStyle, Result, ResultRecord, StatError};
use std::path::Path;
use std::sync::Arc;

/// A stored picture without its data.
#[derive(Debug, Clone, Serialize)]
pub struct ImageInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Png {
    pub width: u32,
    pub height: u32,
    /// Base 64.
    pub data: String,
}

impl Engine {
    pub fn add_image(&self, name: &str, bytes: &[u8]) -> Result<ImageInfo> {
        let e = stataxis_report::picture(&new_id("img"), name, bytes)?;
        let info = ImageInfo { id: e.id.clone(), name: e.name.clone(), width: e.width, height: e.height };
        lock(&self.0.images).push(Arc::new(e));
        Ok(info)
    }

    pub fn add_image_file(&self, path: &Path) -> Result<ImageInfo> {
        let bytes = std::fs::read(path).map_err(|e| StatError::io(path.display().to_string(), e))?;
        self.add_image(&path.file_name().unwrap_or_default().to_string_lossy(), &bytes)
    }

    pub fn image(&self, id: &str) -> Result<Arc<ImageEntry>> {
        lock(&self.0.images).iter().find(|i| i.id == id).cloned().ok_or_else(|| StatError::NotFound(tf!("la imagen «{}»", id)))
    }

    /// Pictures that the report still shows; the others are not saved.
    pub(super) fn images_of(&self, p: &super::ProjectState) -> Vec<ImageEntry> {
        let used = |id: &str| p.layout.logos.iter().any(|l| l == id) || p.report.iter().any(|b| matches!(b, ReportBlock::Image { image_id, .. } if image_id == id));
        lock(&self.0.images).iter().filter(|i| used(&i.id)).map(|i| (**i).clone()).collect()
    }

    fn chart(&self, id: &str, chart: &str) -> Result<Chart> {
        self.result(id)?.result.charts.iter().find(|c| c.id == chart).cloned().ok_or_else(|| StatError::NotFound(tf!("el gráfico «{}»", chart)))
    }

    /// Changes the look of a chart; nothing is computed again.
    pub fn style_chart(&self, id: &str, chart: &str, style: ChartStyle) -> Result<Arc<ResultRecord>> {
        style.check()?;
        self.chart(id, chart)?;
        let mut record = (*self.result(id)?).clone();
        if let Some(c) = record.result.charts.iter_mut().find(|c| c.id == chart) {
            c.style = style;
        }
        let record = Arc::new(record);
        self.keep(record.clone());
        Ok(record)
    }

    pub fn chart_png(&self, id: &str, chart: &str, scale: f64) -> Result<Png> {
        let c = self.chart(id, chart)?;
        let (bytes, width, height) = stataxis_core::i18n::with(self.lang(), || stataxis_report::svg::png(&c, scale))?;
        Ok(Png { width, height, data: BASE64.encode(bytes) })
    }

    pub fn save_chart_png(&self, id: &str, chart: &str, scale: f64, path: &Path) -> Result<()> {
        let png = self.chart_png(id, chart, scale)?;
        let bytes = BASE64.decode(png.data).map_err(|e| StatError::Internal(e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| StatError::io(path.display().to_string(), e))
    }

    pub fn outline(&self) -> Result<stataxis_report::Outline> {
        Ok(stataxis_report::outline(&self.document(&[], None)?))
    }
}

/// Looks of the charts of `old` on the new version of the same result. Limits
/// and texts only stay when the chart still shows the same thing.
pub(super) fn carry(old: &ResultRecord, new: &mut stataxis_core::AnalysisResult) {
    for c in &mut new.charts {
        let Some(o) = old.result.charts.iter().find(|o| o.id == c.id && !o.style.is_default()) else { continue };
        c.style = o.style.clone();
        if (&o.title, &o.x_label, &o.y_label) != (&c.title, &c.x_label, &c.y_label) {
            c.style = ChartStyle { colors: o.style.colors.clone(), width: o.style.width, background: o.style.background.clone(), show_title: o.style.show_title, ..Default::default() };
        }
    }
}
