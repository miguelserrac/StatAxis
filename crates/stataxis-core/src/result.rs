//! Uniform result model shared by the interface, the reports and MCP.

use crate::{t, tf, Result, StatError};
use crate::lttb::lttb_indices;
use crate::{DOWNSAMPLE_TARGET, DOWNSAMPLE_TRIGGER};
use serde::{Deserialize, Serialize};

/// Vectors that may hold missing values travel as `null` in JSON.
mod nan_vec {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &[f64], s: S) -> Result<S::Ok, S::Error> {
        v.iter()
            .map(|x| x.is_finite().then_some(*x))
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
        Ok(Vec::<Option<f64>>::deserialize(d)?
            .into_iter()
            .map(|x| x.unwrap_or(f64::NAN))
            .collect())
    }
}

mod nan_matrix {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &[Vec<f64>], s: S) -> Result<S::Ok, S::Error> {
        v.iter()
            .map(|r| r.iter().map(|x| x.is_finite().then_some(*x)).collect::<Vec<_>>())
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<f64>>, D::Error> {
        Ok(Vec::<Vec<Option<f64>>>::deserialize(d)?
            .into_iter()
            .map(|r| r.into_iter().map(|x| x.unwrap_or(f64::NAN)).collect())
            .collect())
    }
}

/// Table or metric cell. Non-finite numbers become [`Cell::Null`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Null,
    Bool(bool),
    Num(f64),
    Text(String),
}

impl From<f64> for Cell {
    fn from(v: f64) -> Self {
        if v.is_finite() {
            Self::Num(v)
        } else {
            Self::Null
        }
    }
}
impl From<Option<f64>> for Cell {
    fn from(v: Option<f64>) -> Self {
        v.map_or(Self::Null, Self::from)
    }
}
impl From<usize> for Cell {
    fn from(v: usize) -> Self {
        Self::Num(v as f64)
    }
}
impl From<bool> for Cell {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}
impl From<&str> for Cell {
    fn from(v: &str) -> Self {
        Self::Text(v.into())
    }
}
impl From<String> for Cell {
    fn from(v: String) -> Self {
        Self::Text(v)
    }
}

impl Cell {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(v) => Some(*v),
            _ => None,
        }
    }

    pub fn display(&self, format: NumberFormat) -> String {
        match self {
            Self::Null => "—".into(),
            Self::Bool(b) => if *b { t!("Sí") } else { t!("No") }.into(),
            Self::Text(t) => t.clone(),
            Self::Num(v) => match format {
                NumberFormat::Auto => crate::format::auto(*v),
                NumberFormat::Integer => crate::format::num(*v, 0),
                NumberFormat::Percent => crate::format::pct(*v, 2),
                NumberFormat::PValue => {
                    if *v < 0.001 {
                        format!("< {}", crate::format::num(0.001, 3))
                    } else {
                        crate::format::num(*v, 4)
                    }
                }
                NumberFormat::Money => crate::format::num(*v, 2),
                NumberFormat::Fine => crate::format::fine(*v),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberFormat {
    #[default]
    Auto,
    Integer,
    Percent,
    PValue,
    Money,
    /// Six significant digits, for limits and tolerances.
    Fine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Warn,
    Violated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub key: String,
    pub label: String,
    pub value: Cell,
    #[serde(default)]
    pub format: NumberFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Status>,
}

impl Metric {
    pub fn new(key: &str, label: &str, value: impl Into<Cell>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: value.into(),
            format: NumberFormat::Auto,
            tone: None,
        }
    }

    pub fn format(mut self, format: NumberFormat) -> Self {
        self.format = format;
        self
    }

    pub fn tone(mut self, tone: Status) -> Self {
        self.tone = Some(tone);
        self
    }
}

/// One-click alternative: re-runs `kind` merging `params` over the current ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickAction {
    pub label: String,
    pub kind: String,
    pub params: serde_json::Value,
    /// Condition added to the selection of rows of the analysis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssumptionCheck {
    pub key: String,
    pub name: String,
    pub status: Status,
    #[serde(default)]
    pub statistic: Option<f64>,
    #[serde(default)]
    pub p_value: Option<f64>,
    pub explanation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<QuickAction>,
}

/// Workspace sub-tab where an element is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    #[default]
    Summary,
    Diagnostics,
    Validation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableColumn {
    pub label: String,
    #[serde(default)]
    pub format: NumberFormat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultTable {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub section: Section,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<Vec<Cell>>,
    /// Rows that stand out, such as totals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strong: Vec<usize>,
}

impl ResultTable {
    pub fn new(id: &str, title: &str, columns: &[(&str, NumberFormat)]) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            section: Section::Summary,
            columns: columns
                .iter()
                .map(|(l, f)| TableColumn {
                    label: (*l).into(),
                    format: *f,
                })
                .collect(),
            rows: Vec::new(),
            strong: Vec::new(),
        }
    }

    pub fn section(mut self, section: Section) -> Self {
        self.section = section;
        self
    }

    pub fn push(&mut self, row: Vec<Cell>) {
        self.rows.push(row);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Step,
}

/// Shading between a line and the axis or the previous series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    #[default]
    None,
    Filled,
    /// On top of the previous series, which has the same points.
    Stacked,
}

impl Area {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LineSeries {
    pub name: String,
    #[serde(with = "nan_vec")]
    pub x: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub y: Vec<f64>,
    #[serde(default)]
    pub style: LineStyle,
    /// Drawn against the secondary axis when true: from 0 to 1, or with a
    /// scale of its own when the chart names that axis.
    #[serde(default)]
    pub secondary: bool,
    #[serde(default, skip_serializing_if = "Area::is_none")]
    pub area: Area,
}

impl LineSeries {
    /// Builds a series, applying LTTB when it is too long for the interface.
    pub fn new(name: &str, x: &[f64], y: &[f64]) -> Self {
        let (x, y) = if x.len() > DOWNSAMPLE_TRIGGER {
            let idx = lttb_indices(x, y, DOWNSAMPLE_TARGET);
            (
                idx.iter().map(|i| x[*i]).collect(),
                idx.iter().map(|i| y[*i]).collect(),
            )
        } else {
            (x.to_vec(), y.to_vec())
        };
        Self {
            name: name.into(),
            x,
            y,
            ..Self::default()
        }
    }

    pub fn dashed(mut self) -> Self {
        self.style = LineStyle::Dashed;
        self
    }

    pub fn step(mut self) -> Self {
        self.style = LineStyle::Step;
        self
    }

    pub fn secondary(mut self) -> Self {
        self.secondary = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub name: String,
    #[serde(with = "nan_vec")]
    pub x: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub lower: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub upper: Vec<f64>,
}

impl Band {
    pub fn new(name: &str, x: &[f64], lower: &[f64], upper: &[f64]) -> Self {
        let idx = if x.len() > DOWNSAMPLE_TRIGGER {
            lttb_indices(x, upper, DOWNSAMPLE_TARGET)
        } else {
            (0..x.len()).collect()
        };
        let pick = |v: &[f64]| idx.iter().map(|i| v[*i]).collect();
        Self {
            name: name.into(),
            x: pick(x),
            lower: pick(lower),
            upper: pick(upper),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PointSet {
    pub name: String,
    #[serde(with = "nan_vec")]
    pub x: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub y: Vec<f64>,
    /// What identifies each point, when it matters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Size of each bubble; empty when all the points are equal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<f64>,
    /// Whether the labels are always written, as in a map of categories.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
}

impl PointSet {
    /// Keeps an evenly spaced subset when there are too many points.
    pub fn new(name: &str, x: &[f64], y: &[f64]) -> Self {
        Self::sized(name, x, y, &[])
    }

    /// Points with a size of their own, unless `sizes` is empty.
    pub fn sized(name: &str, x: &[f64], y: &[f64], sizes: &[f64]) -> Self {
        let n = x.len();
        let idx: Vec<usize> = if n > DOWNSAMPLE_TRIGGER {
            (0..DOWNSAMPLE_TARGET)
                .map(|i| i * (n - 1) / (DOWNSAMPLE_TARGET - 1))
                .collect()
        } else {
            (0..n).collect()
        };
        Self {
            name: name.into(),
            x: idx.iter().map(|i| x[*i]).collect(),
            y: idx.iter().map(|i| y[*i]).collect(),
            labels: Vec::new(),
            sizes: if sizes.is_empty() { Vec::new() } else { idx.iter().map(|i| sizes[*i]).collect() },
            named: false,
        }
    }

    /// Writes the names next to the points.
    pub fn named(mut self, labels: Vec<String>) -> Self {
        self = self.labelled(labels);
        self.named = true;
        self
    }

    /// Labels are dropped when the points were thinned out.
    pub fn labelled(mut self, labels: Vec<String>) -> Self {
        if labels.len() == self.x.len() {
            self.labels = labels;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerAxis {
    X,
    Y,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub axis: MarkerAxis,
    pub value: f64,
    pub label: String,
}

impl Marker {
    pub fn x(value: f64, label: impl Into<String>) -> Self {
        Self {
            axis: MarkerAxis::X,
            value,
            label: label.into(),
        }
    }

    pub fn y(value: f64, label: impl Into<String>) -> Self {
        Self {
            axis: MarkerAxis::Y,
            value,
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BarSeries {
    pub name: String,
    #[serde(with = "nan_vec")]
    pub values: Vec<f64>,
    /// Drawn against the axis on the right; only for lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secondary: bool,
    #[serde(default, skip_serializing_if = "Area::is_none")]
    pub area: Area,
}

impl BarSeries {
    pub fn new(name: &str, values: Vec<f64>) -> Self {
        Self { name: name.into(), values, ..Self::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoxGroup {
    pub name: String,
    pub low: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub high: f64,
    pub mean: f64,
    pub outliers: Vec<f64>,
}

/// Means of a group in every category, with their intervals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeanSeries {
    pub name: String,
    #[serde(with = "nan_vec")]
    pub mean: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub low: Vec<f64>,
    #[serde(with = "nan_vec")]
    pub high: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tick {
    pub value: f64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Merge {
    pub left: usize,
    pub right: usize,
    pub height: f64,
    pub size: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    /// `input`, `equation` or `output`.
    pub role: String,
    pub depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisKind {
    #[default]
    Value,
    /// Epoch milliseconds.
    Time,
}

/// Points of a surface with the same height, as separate segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelLine {
    pub value: f64,
    /// Both ends of each segment: x, y, x, y.
    pub segments: Vec<[f64; 4]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChartData {
    Histogram {
        edges: Vec<f64>,
        counts: Vec<f64>,
        #[serde(default)]
        lines: Vec<LineSeries>,
        #[serde(default)]
        markers: Vec<Marker>,
    },
    Line {
        series: Vec<LineSeries>,
        #[serde(default)]
        bands: Vec<Band>,
        #[serde(default)]
        points: Vec<PointSet>,
        #[serde(default)]
        markers: Vec<Marker>,
        #[serde(default)]
        x_axis: AxisKind,
    },
    Scatter {
        points: Vec<PointSet>,
        #[serde(default)]
        lines: Vec<LineSeries>,
        #[serde(default)]
        bands: Vec<Band>,
        #[serde(default)]
        markers: Vec<Marker>,
        /// Loading arrows from the origin (biplot).
        #[serde(default)]
        vectors: Vec<PointSet>,
    },
    Bar {
        categories: Vec<String>,
        series: Vec<BarSeries>,
        #[serde(default)]
        horizontal: bool,
        #[serde(default)]
        stacked: bool,
        #[serde(default)]
        markers: Vec<Marker>,
        #[serde(default)]
        lines: Vec<BarSeries>,
    },
    Box {
        groups: Vec<BoxGroup>,
    },
    Means {
        categories: Vec<String>,
        series: Vec<MeanSeries>,
        /// Name of the factor of the legend.
        #[serde(default)]
        legend: String,
    },
    Heatmap {
        x: Vec<String>,
        y: Vec<String>,
        #[serde(with = "nan_matrix")]
        values: Vec<Vec<f64>>,
        min: f64,
        max: f64,
    },
    /// Height of a surface over a plane, with its level lines. With three
    /// corners the plane is the triangle of a mixture: its base goes from 0 to 1.
    Contour {
        x: Vec<f64>,
        y: Vec<f64>,
        /// One row for each value of `y`.
        #[serde(with = "nan_matrix")]
        values: Vec<Vec<f64>>,
        lines: Vec<LevelLine>,
        #[serde(default)]
        points: Vec<PointSet>,
        #[serde(default)]
        corners: Vec<String>,
    },
    /// Parts of a total.
    Pie {
        categories: Vec<String>,
        values: Vec<f64>,
    },
    /// Every pair of columns: points below the diagonal, correlations above.
    Matrix {
        names: Vec<String>,
        #[serde(with = "nan_matrix")]
        columns: Vec<Vec<f64>>,
        #[serde(with = "nan_matrix")]
        correlations: Vec<Vec<f64>>,
        /// Names of the colours and the one of each row; empty without them.
        #[serde(default)]
        groups: Vec<String>,
        #[serde(default)]
        codes: Vec<usize>,
    },
    Dendrogram {
        labels: Vec<String>,
        merges: Vec<Merge>,
        cut: f64,
    },
    Graph {
        nodes: Vec<GraphNode>,
        edges: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub section: Section,
    #[serde(default)]
    pub x_label: String,
    #[serde(default)]
    pub y_label: String,
    /// Name of the axis on the right, when some series uses it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub y2_label: String,
    /// Marks of the vertical axis when its scale is not linear.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub y_ticks: Vec<Tick>,
    /// Marks of the horizontal axis when its positions are decimal logarithms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub x_ticks: Vec<Tick>,
    /// Changes made by hand to its look.
    #[serde(default, skip_serializing_if = "ChartStyle::is_default")]
    pub style: ChartStyle,
    pub data: ChartData,
}

/// Look of a chart edited by hand; what is missing keeps its usual value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_label: Option<String>,
    /// Limits of the horizontal and vertical axes as they are drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y_max: Option<f64>,
    /// `#rrggbb` of each series in order; an empty text keeps the usual one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<String>,
    /// Factor over the usual thickness of the lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Writes the title inside the drawing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_title: bool,
}

impl ChartStyle {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn check(&self) -> Result<()> {
        let hex = |c: &str| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
        if let Some(c) = self.colors.iter().filter(|c| !c.is_empty()).chain(&self.background).find(|c| !hex(c)) {
            return Err(StatError::invalid(tf!("«{}» no es un color: usa la forma #RRGGBB.", c)));
        }
        for (lo, hi) in [(self.x_min, self.x_max), (self.y_min, self.y_max)] {
            if [lo, hi].iter().flatten().any(|v| !v.is_finite()) || matches!((lo, hi), (Some(a), Some(b)) if a >= b) {
                return Err(StatError::invalid(t!("El mínimo de un eje debe ser menor que su máximo.")));
            }
        }
        if self.width.is_some_and(|w| !(0.25..=5.0).contains(&w)) {
            return Err(StatError::invalid(t!("El grosor debe estar entre 0,25 y 5 veces el habitual.")));
        }
        Ok(())
    }

    /// Range of an axis with the limits set by hand, unless they leave nothing.
    pub fn limits(min: Option<f64>, max: Option<f64>, usual: (f64, f64)) -> (f64, f64) {
        let r = (min.unwrap_or(usual.0), max.unwrap_or(usual.1));
        if r.0 < r.1 { r } else { usual }
    }
}

impl Chart {
    /// The chart with the texts edited by hand.
    pub fn styled(&self) -> Self {
        let mut c = self.clone();
        let set = |to: &mut String, from: &Option<String>| {
            if let Some(v) = from {
                to.clone_from(v);
            }
        };
        set(&mut c.title, &self.style.title);
        set(&mut c.x_label, &self.style.x_label);
        set(&mut c.y_label, &self.style.y_label);
        c
    }

    pub fn new(id: &str, title: impl Into<String>, data: ChartData) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            section: Section::Summary,
            x_label: String::new(),
            y_label: String::new(),
            y2_label: String::new(),
            y_ticks: Vec::new(),
            x_ticks: Vec::new(),
            style: ChartStyle::default(),
            data,
        }
    }

    pub fn labels(mut self, x: &str, y: &str) -> Self {
        self.x_label = x.into();
        self.y_label = y.into();
        self
    }

    pub fn section(mut self, section: Section) -> Self {
        self.section = section;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Module {
    Data,
    Stats,
    Models,
    Risk,
    Solver,
}

/// Outcome of any analysis, ready to be displayed, reported or summarised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisResult {
    pub module: Module,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    /// Fitted equation, ready to copy.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub equation: String,
    pub metrics: Vec<Metric>,
    #[serde(default)]
    pub assumptions: Vec<AssumptionCheck>,
    #[serde(default)]
    pub interpretation: Vec<String>,
    #[serde(default)]
    pub tables: Vec<ResultTable>,
    #[serde(default)]
    pub charts: Vec<Chart>,
    /// Extra structured data used by interactive widgets.
    #[serde(default)]
    pub payload: serde_json::Value,
}

impl AnalysisResult {
    pub fn new(module: Module, title: impl Into<String>) -> Self {
        Self {
            module,
            title: title.into(),
            subtitle: String::new(),
            equation: String::new(),
            metrics: Vec::new(),
            assumptions: Vec::new(),
            interpretation: Vec::new(),
            tables: Vec::new(),
            charts: Vec::new(),
            payload: serde_json::Value::Null,
        }
    }

    pub fn metric(&self, key: &str) -> Option<f64> {
        self.metrics.iter().find(|m| m.key == key)?.value.as_f64()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Gui,
    Mcp,
}

/// Stored result together with everything needed to reproduce it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultRecord {
    pub id: String,
    pub kind: String,
    pub params: serde_json::Value,
    #[serde(default)]
    pub dataset_id: Option<String>,
    #[serde(default)]
    pub dataset_name: Option<String>,
    /// Condition that the rows had to meet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// Rows that met it and rows in the dataset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<[usize; 2]>,
    /// Identifies the data that were read, to know when they change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    pub seed: u64,
    pub origin: Origin,
    pub created_at: i64,
    pub duration_ms: u64,
    #[serde(flatten)]
    pub result: AnalysisResult,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_values_round_trip_as_null() {
        let line = LineSeries::new("s", &[1.0, 2.0], &[f64::NAN, 3.0]);
        let json = serde_json::to_string(&line).unwrap();
        assert!(json.contains("[null,3.0]"));
        let back: LineSeries = serde_json::from_str(&json).unwrap();
        assert!(back.y[0].is_nan() && back.y[1] == 3.0);
        assert_eq!(serde_json::to_string(&Cell::from(f64::INFINITY)).unwrap(), "null");
        assert_eq!(serde_json::from_str::<Cell>("null").unwrap(), Cell::Null);
    }

    #[test]
    fn long_series_are_downsampled() {
        let x: Vec<f64> = (0..50_000).map(f64::from).collect();
        assert_eq!(LineSeries::new("s", &x, &x).x.len(), DOWNSAMPLE_TARGET);
        let p = PointSet::new("p", &x, &x);
        assert_eq!((p.x[0], *p.x.last().unwrap()), (0.0, 49_999.0));
    }
}
