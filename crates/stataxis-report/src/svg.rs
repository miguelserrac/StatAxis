//! Static vector rendering of charts for documents. The number of nodes is
//! bounded, so reports stay light whatever the size of the data.

use stataxis_core::format::{self, num, pct};
use stataxis_core::i18n::local;
use stataxis_core::{t, tf, Result, StatError};
use stataxis_core::table::iso_date;
use stataxis_core::{Area, AxisKind, Band, BarSeries, Chart, ChartData, ChartStyle, LevelLine, LineSeries, LineStyle, Marker, MarkerAxis, MeanSeries, PointSet, Tick};
use std::fmt::Write;

const W: f64 = 720.0;
const MAX_POINTS: usize = 1_200;
const COLORS: usize = 6;

/// Colours of the documents, as CSS variables.
pub const COLOR_VARS: [(&str, &str); 14] = [
    ("bg", "#EFF1F4"), ("card", "#FFFFFF"), ("soft", "#F5F6F8"), ("border", "#DDE1E7"), ("text", "#161B22"), ("text2", "#4B5563"), ("muted", "#6B7280"), ("accent", "#0F5C75"),
    ("s1", "#0B7BA1"), ("s2", "#C46A2B"), ("s3", "#3E57A6"), ("s4", "#2F8F6B"), ("s5", "#9A5BB0"), ("s6", "#B08A1E"),
];

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in local(s).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

fn short(s: &str, max: usize) -> String {
    let s = local(s);
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max.saturating_sub(1)).chain(['…']).collect()
    }
}

/// Series colour; further series reuse gray instead of repeating a hue.
fn color(i: usize) -> String {
    if i < COLORS {
        format!("var(--s{})", i + 1)
    } else {
        "var(--muted)".into()
    }
}

/// Round tick positions covering a range.
fn ticks(lo: f64, hi: f64, target: usize) -> Vec<f64> {
    let span = hi - lo;
    if !(span > 0.0 && span.is_finite()) {
        return vec![lo];
    }
    let raw = span / target.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|k| k * mag).find(|s| *s >= raw * 0.999).unwrap_or(10.0 * mag);
    let first = (lo / step - 1e-9).ceil() as i64;
    (0..=2 * target as i64 + 2).map(|i| (first + i) as f64 * step).take_while(|t| *t <= hi + step * 1e-9).map(|t| if t.abs() < step * 1e-9 { 0.0 } else { t }).collect()
}

fn tick_label(v: f64) -> String {
    local(&format::axis(v)).into_owned()
}

fn trim(v: f64) -> String {
    local(&format::trimmed(v)).into_owned()
}

#[derive(Default)]
struct Range {
    lo: Option<f64>,
    hi: Option<f64>,
}

impl Range {
    fn add(&mut self, v: f64) {
        if v.is_finite() {
            self.lo = Some(self.lo.map_or(v, |l| l.min(v)));
            self.hi = Some(self.hi.map_or(v, |h| h.max(v)));
        }
    }
    fn all(&mut self, v: &[f64]) {
        v.iter().for_each(|v| self.add(*v));
    }
    fn padded(&self, fraction: f64) -> (f64, f64) {
        let (lo, hi) = (self.lo.unwrap_or(0.0), self.hi.unwrap_or(1.0));
        if hi > lo {
            let p = (hi - lo) * fraction;
            (lo - p, hi + p)
        } else {
            let p = if lo == 0.0 { 1.0 } else { lo.abs() * 0.1 };
            (lo - p, hi + p)
        }
    }
}

/// Plot area with linear scales.
struct Plot {
    out: String,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    x: (f64, f64),
    y: (f64, f64),
    /// Scale of the axis on the right.
    y2: (f64, f64),
    /// Largest bubble.
    biggest: f64,
}

impl Plot {
    fn new(x: (f64, f64), y: (f64, f64), height: f64) -> Self {
        Self { out: String::new(), left: 64.0, right: W - 16.0, top: 12.0, bottom: height - 40.0, x, y, y2: (0.0, 1.0), biggest: 1.0 }
    }
    fn px(&self, v: f64) -> f64 {
        self.left + (v - self.x.0) / (self.x.1 - self.x.0) * (self.right - self.left)
    }
    fn py2(&self, v: f64) -> f64 {
        self.bottom - (v - self.y2.0) / (self.y2.1 - self.y2.0) * (self.bottom - self.top)
    }
    fn at(&self, v: f64, secondary: bool) -> f64 {
        if secondary { self.py2(v) } else { self.py(v) }
    }
    /// Room and marks for the axis on the right, with zero at the height of
    /// the other one when both start there.
    fn second(&mut self, y2: (f64, f64)) {
        self.y2 = y2;
        self.right -= 52.0;
        for t in ticks(y2.0, y2.1, 5) {
            let y = self.py2(t);
            self.text(self.right + 6.0, y + 3.5, "start", &tick_label(t));
        }
    }
    /// Shades from a line down to another one, or to the axis.
    fn shade(&mut self, top: &[(f64, f64)], base: Option<&[(f64, f64)]>, i: usize) {
        let ok: Vec<usize> = (0..top.len()).filter(|k| top[*k].0.is_finite() && top[*k].1.is_finite()).collect();
        let Some(first) = ok.first() else { return };
        let mut d = String::new();
        for (n, k) in ok.iter().enumerate() {
            let _ = write!(d, "{}{:.1} {:.1}", if n == 0 { 'M' } else { 'L' }, top[*k].0, top[*k].1);
        }
        match base {
            Some(b) => ok.iter().rev().for_each(|k| { let _ = write!(d, "L{:.1} {:.1}", b[*k].0, b[*k].1); }),
            None => { let _ = write!(d, "V{:.1}H{:.1}", self.by(0.0), top[*first].0); }
        }
        let _ = write!(self.out, r#"<path d="{d}Z" fill="{}" fill-opacity="{}" clip-path="url(#c)"/>"#, color(i), if base.is_some() { ".55" } else { ".22" });
    }
    fn py(&self, v: f64) -> f64 {
        self.bottom - (v - self.y.0) / (self.y.1 - self.y.0) * (self.bottom - self.top)
    }
    /// Positions that never leave the plot area.
    fn bx(&self, v: f64) -> f64 {
        self.px(v).clamp(self.left, self.right)
    }
    fn by(&self, v: f64) -> f64 {
        self.py(v).clamp(self.top, self.bottom)
    }
    fn line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, style: &str) {
        let _ = write!(self.out, r#"<path d="M{x1:.1} {y1:.1}L{x2:.1} {y2:.1}" {style}/>"#);
    }
    fn text(&mut self, x: f64, y: f64, anchor: &str, s: &str) {
        let _ = write!(self.out, r#"<text x="{x:.1}" y="{y:.1}" text-anchor="{anchor}">{}</text>"#, escape(s));
    }
    fn y_axis(&mut self) {
        for t in ticks(self.y.0, self.y.1, 5) {
            let y = self.py(t);
            self.line(self.left, y, self.right, y, r#"class="grid""#);
            self.text(self.left - 6.0, y + 3.5, "end", &tick_label(t));
        }
    }
    /// Written marks instead of round values, as in probability paper.
    fn y_marks(&mut self, marks: &[Tick]) {
        let (lo, hi) = self.y;
        for t in marks.iter().filter(|t| t.value >= lo && t.value <= hi) {
            let y = self.py(t.value);
            self.line(self.left, y, self.right, y, r#"class="grid""#);
            self.text(self.left - 6.0, y + 3.5, "end", &short(&t.label, 28));
        }
    }
    fn x_marks(&mut self, marks: &[Tick]) {
        self.x_axis_line();
        let (lo, hi) = self.x;
        for t in marks.iter().filter(|t| t.value >= lo && t.value <= hi) {
            self.text(self.px(t.value), self.bottom + 15.0, "middle", &t.label);
        }
    }
    fn x_axis_line(&mut self) {
        self.line(self.left, self.bottom, self.right, self.bottom, r#"class="axis""#);
    }
    fn x_axis(&mut self, kind: AxisKind) {
        let base = self.bottom;
        self.x_axis_line();
        let marks = match kind {
            AxisKind::Value => ticks(self.x.0, self.x.1, 7),
            AxisKind::Time => (0..6).map(|i| self.x.0 + (self.x.1 - self.x.0) * (i as f64 + 0.5) / 6.0).collect(),
        };
        let long = self.x.1 - self.x.0 > 86_400_000.0 * 200.0;
        for t in marks {
            let label = match kind {
                AxisKind::Value => tick_label(t),
                AxisKind::Time => {
                    let d = iso_date(t as i64);
                    if long { d.chars().take(7).collect() } else { d }
                }
            };
            self.text(self.px(t), base + 15.0, "middle", &label);
        }
    }
    fn path(&mut self, xy: impl Iterator<Item = (f64, f64)>, style: &str) {
        let mut d = String::new();
        let mut open = false;
        for (x, y) in xy {
            if !x.is_finite() || !y.is_finite() {
                open = false;
                continue;
            }
            let _ = write!(d, "{}{x:.1} {y:.1}", if open { 'L' } else { 'M' });
            open = true;
        }
        if !d.is_empty() {
            let _ = write!(self.out, r#"<path d="{d}" fill="none" {style}/>"#);
        }
    }
    fn series(&mut self, s: &LineSeries, i: usize) {
        let dash = if s.style == LineStyle::Dashed { r#" stroke-dasharray="6 4""# } else { "" };
        let style = format!(r#"stroke="{}" stroke-width="@1.8" clip-path="url(#c)"{dash}"#, color(i));
        let mut pts: Vec<(f64, f64)> = s.x.iter().zip(&s.y).map(|(x, y)| (self.px(*x), self.at(*y, s.secondary))).collect();
        if s.area == Area::Filled {
            self.shade(&pts, None, i);
        }
        if s.style == LineStyle::Step {
            pts = pts.windows(2).flat_map(|w| [w[0], (w[1].0, w[0].1)]).chain(pts.last().copied()).collect();
        }
        self.path(pts.into_iter(), &style);
    }
    fn band(&mut self, b: &Band, i: usize) {
        let ok = |i: &usize| b.x[*i].is_finite() && b.lower[*i].is_finite() && b.upper[*i].is_finite();
        let idx: Vec<usize> = (0..b.x.len()).filter(ok).collect();
        let mut d = String::new();
        for (k, i) in idx.iter().enumerate() {
            let _ = write!(d, "{}{:.1} {:.1}", if k == 0 { 'M' } else { 'L' }, self.px(b.x[*i]), self.py(b.upper[*i]));
        }
        for i in idx.iter().rev() {
            let _ = write!(d, "L{:.1} {:.1}", self.px(b.x[*i]), self.py(b.lower[*i]));
        }
        if !d.is_empty() {
            let _ = write!(self.out, r#"<path d="{d}Z" fill="{}" fill-opacity=".14" clip-path="url(#c)"/>"#, color(i));
        }
    }
    fn points(&mut self, p: &PointSet, i: usize, radius: f64) {
        if !p.sizes.is_empty() {
            // The area, and not the radius, follows the value.
            for k in (0..p.x.len()).filter(|k| p.x[*k].is_finite() && p.y[*k].is_finite()) {
                let r = 2.5 + radius * (p.sizes[k] / self.biggest).max(0.0).sqrt();
                let _ = write!(self.out, r#"<circle cx="{:.1}" cy="{:.1}" r="{r:.1}" fill="{}" fill-opacity=".45" stroke="{}" clip-path="url(#c)"/>"#, self.px(p.x[k]), self.py(p.y[k]), color(i), color(i));
            }
            return;
        }
        // One path with round caps instead of one node per point.
        let n = p.x.len();
        let step = n.div_ceil(MAX_POINTS).max(1);
        let mut d = String::new();
        for k in (0..n).step_by(step) {
            if p.x[k].is_finite() && p.y[k].is_finite() {
                let _ = write!(d, "M{:.1} {:.1}h0", self.px(p.x[k]), self.py(p.y[k]));
            }
        }
        let opacity = if n > 300 { 0.45 } else { 0.8 };
        let _ = write!(self.out, r#"<path d="{d}" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-opacity="{opacity}" clip-path="url(#c)"/>"#, color(i), radius * 2.0);
    }
    fn markers(&mut self, m: &[Marker]) {
        for (k, m) in m.iter().enumerate() {
            let style = r#"stroke="var(--text2)" stroke-dasharray="3 3""#;
            match m.axis {
                MarkerAxis::X if m.value >= self.x.0 && m.value <= self.x.1 => {
                    let x = self.px(m.value);
                    self.line(x, self.top, x, self.bottom, style);
                    let (anchor, dx) = if x > (self.left + self.right) / 2.0 { ("end", -4.0) } else { ("start", 4.0) };
                    self.text(x + dx, self.top + 10.0 + 12.0 * (k % 8) as f64, anchor, &m.label);
                }
                MarkerAxis::Y if m.value >= self.y.0 && m.value <= self.y.1 => {
                    let y = self.py(m.value);
                    self.line(self.left, y, self.right, y, style);
                    self.text(self.right - 4.0, y - 4.0, "end", &m.label);
                }
                _ => {}
            }
        }
    }
}

struct Legend(Vec<(String, String)>);

impl Legend {
    /// Returns the markup and the height it needs.
    fn draw(&self, y: f64) -> (String, f64) {
        if self.0.len() < 2 {
            return (String::new(), 0.0);
        }
        let mut out = String::new();
        let (mut x, mut row) = (64.0, 0.0);
        for (name, color) in self.0.iter().take(16) {
            let name = short(name, 34);
            let w = 24.0 + name.chars().count() as f64 * 6.2;
            if x + w > W && x > 64.0 {
                x = 64.0;
                row += 1.0;
            }
            let cy = y + row * 16.0;
            let _ = write!(out, r#"<rect x="{x:.1}" y="{:.1}" width="10" height="10" rx="2" fill="{color}"/><text x="{:.1}" y="{:.1}">{}</text>"#, cy - 9.0, x + 14.0, cy, escape(&name));
            x += w + 8.0;
        }
        (out, (row + 1.0) * 16.0 + 4.0)
    }
}

/// Texts and lines that can be read over a dark background.
const DARK: &str = "--text:#E8EBF0;--text2:#C3C9D2;--muted:#A3ABB8;--border:#4A5362;";

fn is_dark(hex: &str) -> bool {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xFFFFFF);
    0.299 * f64::from(n >> 16) + 0.587 * f64::from((n >> 8) & 255) + 0.114 * f64::from(n & 255) <= 128.0
}

/// Gives the lines their final thickness.
fn thicken(body: &str, factor: f64) -> String {
    let mut parts = body.split(r#"stroke-width="@"#);
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        let (value, rest) = p.split_once('"').unwrap_or((p, ""));
        let _ = write!(out, r#"stroke-width="{:.2}"{rest}"#, value.parse::<f64>().unwrap_or(1.0) * factor);
    }
    out
}

/// Complete `<svg>` element, coloured through CSS variables of the document.
pub fn render(c: &Chart) -> String {
    let c = &c.styled();
    let st = &c.style;
    let (body, height, legend) = match &c.data {
        ChartData::Histogram { edges, counts, lines, markers } => histogram(edges, counts, lines, markers, st),
        ChartData::Line { series, bands, points, markers, x_axis } => xy(points, series, bands, markers, &[], *x_axis, [&c.x_ticks, &c.y_ticks], !c.y2_label.is_empty(), false, st),
        ChartData::Scatter { points, lines, bands, markers, vectors } => xy(points, lines, bands, markers, vectors, AxisKind::Value, [&c.x_ticks, &c.y_ticks], !c.y2_label.is_empty(), true, st),
        ChartData::Bar { categories, series, horizontal, stacked, markers, lines } => bars(categories, series, lines, markers, *horizontal, *stacked, st),
        ChartData::Box { groups } => boxes(groups, st),
        ChartData::Means { categories, series, .. } => means(categories, series, st),
        ChartData::Heatmap { x, y, values, min, max } => heatmap(x, y, values, *min, *max),
        ChartData::Contour { x, y, values, lines, points, corners } => contour(x, y, values, lines, points, corners),
        ChartData::Pie { categories, values } => pie(categories, values),
        ChartData::Matrix { names, columns, correlations, groups, codes } => matrix(names, columns, correlations, groups, codes),
        ChartData::Dendrogram { labels, merges, cut } => dendrogram(labels, merges, *cut, st),
        ChartData::Graph { nodes, edges } => graph(nodes, edges),
    };
    let (legend, extra) = Legend(legend).draw(height + 22.0);
    let mut labels = String::new();
    // Horizontal bars show the value on the x axis, as declared by the chart.
    if !c.x_label.is_empty() {
        let _ = write!(labels, r#"<text x="{:.1}" y="{:.1}" text-anchor="middle">{}</text>"#, (64.0 + W) / 2.0, height - 8.0, escape(&c.x_label));
    }
    if !c.y_label.is_empty() {
        let y = (height - 40.0) / 2.0;
        let _ = write!(labels, r#"<text x="12" y="{y:.1}" text-anchor="middle" transform="rotate(-90 12 {y:.1})">{}</text>"#, escape(&c.y_label));
    }
    if !c.y2_label.is_empty() {
        let (x, y) = (W - 6.0, (height - 40.0) / 2.0);
        let _ = write!(labels, r#"<text x="{x:.0}" y="{y:.1}" text-anchor="middle" transform="rotate(-90 {x:.0} {y:.1})">{}</text>"#, escape(&c.y2_label));
    }
    let total = height + if extra > 0.0 { extra + 10.0 } else { 0.0 };
    // Clip paths need an identifier that is unique in the whole document.
    let id = uuid::Uuid::new_v4().simple().to_string();
    let body = thicken(&body, st.width.unwrap_or(1.0)).replace("url(#c)", &format!("url(#c{id})"));
    let mut own = String::new();
    for (i, color) in st.colors.iter().enumerate().take(COLORS).filter(|(_, c)| !c.is_empty()) {
        let _ = write!(own, "--s{}:{color};", i + 1);
    }
    if st.background.as_deref().is_some_and(is_dark) {
        own.push_str(DARK);
    }
    let own = if own.is_empty() { own } else { format!(r#" style="{own}""#) };
    // The title goes above the drawing, which keeps its coordinates.
    let above = if st.show_title && !c.title.is_empty() { 26.0 } else { 0.0 };
    let title = if above > 0.0 { format!(r#"<text x="{:.0}" y="-8" text-anchor="middle" class="t">{}</text>"#, W / 2.0, escape(&c.title)) } else { String::new() };
    let paper = st.background.as_ref().map(|b| format!(r#"<rect x="0" y="{:.0}" width="{W}" height="{:.0}" fill="{b}"/>"#, -above, total + above)).unwrap_or_default();
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 {:.0} {W} {:.0}" role="img" aria-label="{}"{own}><defs><clipPath id="c{id}"><rect x="64" y="8" width="{:.0}" height="{:.0}"/></clipPath></defs>{paper}{title}{body}{labels}{legend}</svg>"#,
        -above,
        total + above,
        escape(&c.title),
        W - 80.0,
        (height - 44.0).max(1.0)
    )
}

/// Top, width and height of a drawing.
fn view(s: &str) -> (f64, f64, f64) {
    let v: Vec<f64> = s.split_once("viewBox=\"").and_then(|p| p.1.split('"').next()).unwrap_or_default().split(' ').filter_map(|n| n.parse().ok()).collect();
    match v[..] {
        [_, y, w, h] => (y, w, h),
        _ => (0.0, W, 300.0),
    }
}

/// Proportions of the drawing.
pub(crate) fn size(c: &Chart) -> (u32, u32) {
    let (_, w, h) = view(&render(c));
    (w as u32, h as u32)
}

/// The drawing on its own, with its colours resolved and a white background.
pub fn standalone(c: &Chart) -> String {
    let mut s = render(c);
    let (y, w, h) = view(&s);
    let dark = c.style.background.as_deref().is_some_and(is_dark);
    let mut css = "text{fill:var(--text2)}.v{fill:var(--text);font-size:10px}.t{fill:var(--text);font-size:14px;font-weight:bold}.grid{stroke:var(--border)}.axis{stroke:var(--muted)}".to_string();
    for (i, (name, value)) in COLOR_VARS.iter().enumerate() {
        let own = i.checked_sub(COLOR_VARS.len() - COLORS).and_then(|k| c.style.colors.get(k)).filter(|c| !c.is_empty());
        let over = DARK.split(&format!("--{name}:")).nth(1).filter(|_| dark).and_then(|v| v.split(';').next());
        let color = own.map(String::as_str).or(over).unwrap_or(value);
        s = s.replace(&format!("var(--{name})"), color);
        css = css.replace(&format!("var(--{name})"), color);
    }
    let head = format!(r##"<svg width="{w:.0}" height="{h:.0}" font-family="Segoe UI, Inter, Arial, DejaVu Sans, sans-serif" font-size="11" "##);
    let paper = format!(r##"<style>{css}</style><rect x="0" y="{y:.0}" width="{w:.0}" height="{h:.0}" fill="#FFFFFF"/><defs>"##);
    s.replacen("<svg ", &head, 1).replacen("<defs>", &paper, 1)
}

/// Fonts of the system, read once.
fn fonts() -> &'static resvg::usvg::FontdbResolver {
    static FONTS: std::sync::OnceLock<resvg::usvg::FontdbResolver> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        resvg::usvg::FontdbResolver::new(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            let has = |name: &&&str| db.faces().any(|f| f.families.iter().any(|(n, _)| n == **name));
            let known = ["Segoe UI", "Inter", "Arial", "Liberation Sans", "DejaVu Sans"].iter().find(has).map(|n| n.to_string());
            if let Some(name) = known.or_else(|| db.faces().next().and_then(|f| f.families.first().map(|(n, _)| n.clone()))) {
                db.set_sans_serif_family(name.clone());
                db.set_serif_family(name);
            }
            db
        })
    })
}

/// PNG of the chart with its size in pixels; `scale` 1 is 720 pixels wide.
pub fn png(c: &Chart, scale: f64) -> Result<(Vec<u8>, u32, u32)> {
    use resvg::{tiny_skia, usvg};
    let fail = |e: String| StatError::Internal(tf!("no se pudo dibujar el gráfico: {}", e));
    let resolvers = usvg::Resolvers { font: fonts(), ..Default::default() };
    let tree = usvg::Tree::from_str(&standalone(c), &usvg::Options::default(), &resolvers).map_err(|e| fail(e.to_string()))?;
    let scale = scale.clamp(0.5, 8.0);
    let (w, h) = ((f64::from(tree.size().width()) * scale).round() as u32, (f64::from(tree.size().height()) * scale).round() as u32);
    let mut map = tiny_skia::Pixmap::new(w, h).ok_or_else(|| fail(format!("{w}×{h}")))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale as f32, scale as f32), &mut map.as_mut());
    Ok((map.encode_png().map_err(|e| fail(e.to_string()))?, w, h))
}

type Drawn = (String, f64, Vec<(String, String)>);

fn x_range(st: &ChartStyle, usual: (f64, f64)) -> (f64, f64) {
    ChartStyle::limits(st.x_min, st.x_max, usual)
}
fn y_range(st: &ChartStyle, usual: (f64, f64)) -> (f64, f64) {
    ChartStyle::limits(st.y_min, st.y_max, usual)
}

fn histogram(edges: &[f64], counts: &[f64], lines: &[LineSeries], markers: &[Marker], st: &ChartStyle) -> Drawn {
    let mut x = Range::default();
    x.all(edges);
    let mut y = Range::default();
    y.all(counts);
    lines.iter().filter(|l| !l.secondary).for_each(|l| y.all(&l.y));
    let mut p = Plot::new(x_range(st, x.padded(0.01)), y_range(st, (0.0, y.hi.unwrap_or(1.0).max(1e-300) * 1.05)), 300.0);
    if lines.iter().any(|l| l.secondary) {
        p.right -= 32.0;
        for i in 0..=4 {
            let v = f64::from(i) / 4.0;
            let py = p.bottom - v * (p.bottom - p.top);
            p.text(p.right + 5.0, py + 3.5, "start", &pct(v, 0));
        }
    }
    p.y_axis();
    let step = counts.len().div_ceil(400).max(1);
    let mut d = String::new();
    for i in (0..counts.len().min(edges.len().saturating_sub(1))).step_by(step) {
        let (a, b, t) = (p.bx(edges[i]), p.bx(edges[i + 1]), p.by(counts[i]));
        if b <= a {
            continue;
        }
        let gap = ((b - a) * 0.08).min(1.0);
        let _ = write!(d, "M{:.1} {:.1}V{t:.1}H{:.1}V{:.1}Z", a + gap, p.bottom, b - gap, p.bottom);
    }
    let _ = write!(p.out, r#"<path d="{d}" fill="{}" fill-opacity=".75"/>"#, color(0));
    for (i, l) in lines.iter().enumerate() {
        p.series(l, i + 1);
    }
    p.markers(markers);
    p.x_axis(AxisKind::Value);
    let mut legend = vec![(t!("Frecuencia").to_string(), color(0))];
    legend.extend(lines.iter().enumerate().map(|(i, l)| (l.name.clone(), color(i + 1))));
    (p.out, 300.0, legend)
}

fn xy(points: &[PointSet], lines: &[LineSeries], bands: &[Band], markers: &[Marker], vectors: &[PointSet], kind: AxisKind, [x_marks, y_marks]: [&[Tick]; 2], own: bool, guides: bool, st: &ChartStyle) -> Drawn {
    let (mut x, mut y) = (Range::default(), Range::default());
    for s in points.iter().chain(vectors) {
        x.all(&s.x);
        y.all(&s.y);
    }
    // Stacked series are drawn at the sum of all the previous ones.
    let mut base: Vec<f64> = Vec::new();
    let mut stacked: Vec<LineSeries> = Vec::new();
    let mut right = Range::default();
    for s in lines {
        x.all(&s.x);
        let mut s = s.clone();
        if s.area == Area::Stacked {
            base.resize(s.y.len(), 0.0);
            s.y.iter_mut().zip(&mut base).for_each(|(v, b)| {
                *b += if v.is_finite() { *v } else { 0.0 };
                *v = *b;
            });
        }
        if s.secondary { right.all(&s.y) } else { y.all(&s.y) }
        if !s.area.is_none() {
            y.add(0.0);
        }
        stacked.push(s);
    }
    let lines = &stacked[..];
    for b in bands {
        x.all(&b.x);
        y.all(&b.lower);
        y.all(&b.upper);
    }
    markers.iter().filter(|m| m.axis == MarkerAxis::Y).for_each(|m| y.add(m.value));
    let mut p = Plot::new(x_range(st, x.padded(if points.is_empty() { 0.0 } else { 0.03 })), y_range(st, y.padded(0.05)), 320.0);
    p.biggest = points.iter().flat_map(|s| &s.sizes).copied().fold(f64::MIN_POSITIVE, f64::max);
    if own {
        p.second(right.padded(0.05));
    }
    if y_marks.is_empty() {
        p.y_axis();
    } else {
        // Names, such as those of the terms of a model, need more room.
        let widest = y_marks.iter().map(|t| t.label.chars().count().min(28)).max().unwrap_or(0) as f64;
        p.left = (widest * 6.2 + 14.0).max(64.0);
        p.y_marks(y_marks);
    }
    for (i, b) in bands.iter().enumerate() {
        p.band(b, if !guides && bands.len() > 1 && bands.len() == lines.len() { points.len() + i } else { i });
    }
    let first_line = points.len();
    // Over a cloud of points, guides stay in grey as on screen.
    // On probability paper each line belongs to a cloud.
    let paired = !x_marks.is_empty() && points.len() > 1 && lines.len() == points.len();
    let line_color = |i: usize| if points.is_empty() || paired { i } else if guides && first_line + i > 1 && st.colors.get(first_line + i).is_none_or(String::is_empty) { COLORS } else { first_line + i };
    for (i, s) in points.iter().enumerate() {
        p.points(s, i, if !s.sizes.is_empty() { 22.0 * (150.0 / s.x.len() as f64).sqrt().clamp(0.25, 1.0) } else if s.x.len() == 1 { 5.0 } else { 2.6 });
        // Only the few points that were singled out carry their name.
        if (i > 0 && s.x.len() <= 20) || s.named {
            for ((x, y), name) in s.x.iter().zip(&s.y).zip(&s.labels) {
                let (px, py) = (p.px(*x), p.py(*y));
                let (anchor, dx) = if px > W * 0.75 { ("end", -6.0) } else { ("start", 6.0) };
                p.text(px + dx, py + 3.5, anchor, &short(name, 16));
            }
        }
    }
    let mut below: Option<Vec<(f64, f64)>> = None;
    for (i, s) in lines.iter().enumerate() {
        if s.area == Area::Stacked {
            let top: Vec<(f64, f64)> = s.x.iter().zip(&s.y).map(|(x, y)| (p.px(*x), p.py(*y))).collect();
            let floor = p.by(0.0);
            let base = below.take().unwrap_or_else(|| top.iter().map(|t| (t.0, floor)).collect());
            p.shade(&top, Some(&base), line_color(i));
            below = Some(top);
        }
        p.series(s, line_color(i));
    }
    for v in vectors {
        if let (Some(a), Some(b)) = (v.x.last(), v.y.last()) {
            let (x0, y0, x1, y1) = (p.px(0.0), p.py(0.0), p.px(*a), p.py(*b));
            p.line(x0, y0, x1, y1, r#"stroke="var(--text2)" stroke-width="@1.2""#);
            p.text(x1, y1 - 4.0, "middle", &short(&v.name, 18));
        }
    }
    p.markers(markers);
    if x_marks.is_empty() {
        p.x_axis(kind);
    } else {
        p.x_marks(x_marks);
    }
    let mut legend: Vec<(String, String)> = points.iter().enumerate().map(|(i, s)| (s.name.clone(), color(i))).collect();
    legend.extend(lines.iter().enumerate().map(|(i, s)| (s.name.clone(), color(line_color(i)))));
    legend.dedup_by(|a, b| a == b);
    (p.out, 320.0, legend)
}

fn bars(categories: &[String], series: &[BarSeries], lines: &[BarSeries], markers: &[Marker], horizontal: bool, stacked: bool, st: &ChartStyle) -> Drawn {
    let n = categories.len().min(80);
    let mut v = Range::default();
    v.add(0.0);
    for i in 0..n {
        if stacked {
            v.add(series.iter().map(|s| s.values.get(i).copied().unwrap_or(0.0).max(0.0)).sum());
            v.add(series.iter().map(|s| s.values.get(i).copied().unwrap_or(0.0).min(0.0)).sum());
        } else {
            series.iter().for_each(|s| v.add(s.values.get(i).copied().unwrap_or(f64::NAN)));
        }
    }
    // The lines of stacked areas are drawn at their accumulated height.
    let mut base = vec![0.0; n];
    let lines: Vec<BarSeries> = lines
        .iter()
        .map(|l| {
            let mut l = l.clone();
            l.values.truncate(n);
            if l.area == Area::Stacked {
                l.values.iter_mut().zip(&mut base).for_each(|(v, b)| {
                    *b += if v.is_finite() { *v } else { 0.0 };
                    *v = *b;
                });
            }
            l
        })
        .collect();
    // Without bars or areas nothing forces the axis to start at zero.
    if series.is_empty() && lines.iter().all(|l| l.area.is_none()) {
        v = Range::default();
    }
    let mut right = Range::default();
    lines.iter().for_each(|l| if l.secondary { right.all(&l.values) } else { v.all(&l.values) });
    markers.iter().for_each(|m| v.add(m.value));
    let (mut lo, mut hi) = v.padded(0.04);
    if v.lo == Some(0.0) {
        lo = 0.0;
    }
    if v.hi == Some(0.0) && v.lo != Some(0.0) {
        hi = 0.0;
    }
    let (lo, hi) = if horizontal { x_range(st, (lo, hi)) } else { y_range(st, (lo, hi)) };
    let mut legend: Vec<(String, String)> = series.iter().enumerate().map(|(i, s)| (s.name.clone(), color(i))).collect();
    legend.extend(lines.iter().enumerate().map(|(i, s)| (s.name.clone(), color(series.len() + i))));
    let groups = if stacked { 1 } else { series.len().max(1) } as f64;
    let height = if horizontal { (n as f64 * (8.0 + 12.0 * groups)).clamp(80.0, 900.0) + 56.0 } else { 300.0 };
    let mut p = Plot::new((lo, hi), (lo, hi), height);
    if lines.iter().any(|l| l.secondary) && !horizontal {
        if right.lo.is_some_and(|l| l >= 0.0) {
            right.add(0.0);
        }
        let (lo, hi) = right.padded(0.04);
        p.second((if right.lo == Some(0.0) { 0.0 } else { lo }, hi));
    }
    if horizontal {
        let widest = categories.iter().take(n).map(|c| c.chars().count().min(28)).max().unwrap_or(0) as f64;
        p.left = (widest * 6.2 + 14.0).max(64.0);
        let (top, bottom) = (p.top, p.bottom);
        for t in ticks(lo, hi, 6) {
            let x = p.px(t);
            p.line(x, top, x, bottom, r#"class="grid""#);
            p.text(x, bottom + 15.0, "middle", &tick_label(t));
        }
    } else {
        p.y_axis();
    }
    let slot = if horizontal { p.bottom - p.top } else { p.right - p.left } / n.max(1) as f64;
    let thick = (slot * 0.76 / groups).min(46.0);
    let every = (n as f64 * 44.0 / (p.right - p.left)).ceil().max(1.0) as usize;
    let mut drawn = vec![String::new(); series.len()];
    for i in 0..n {
        let center = (i as f64 + 0.5) * slot + if horizontal { p.top } else { p.left };
        let (mut up, mut down) = (0.0, 0.0);
        for (k, s) in series.iter().enumerate() {
            let value = s.values.get(i).copied().unwrap_or(f64::NAN);
            if !value.is_finite() {
                continue;
            }
            let (a, b, at) = if stacked {
                let base = if value >= 0.0 { &mut up } else { &mut down };
                let a = *base;
                *base += value;
                (a, *base, center - thick / 2.0)
            } else {
                (0.0, value, center + (k as f64 - groups / 2.0) * thick)
            };
            let _ = if horizontal {
                write!(drawn[k], "M{:.1} {at:.1}H{:.1}v{:.1}H{:.1}Z", p.bx(a), p.bx(b), thick - 1.0, p.bx(a))
            } else {
                write!(drawn[k], "M{at:.1} {:.1}V{:.1}h{:.1}V{:.1}Z", p.by(a), p.by(b), thick - 1.0, p.by(a))
            };
        }
        if horizontal {
            p.text(p.left - 6.0, center + 3.5, "end", &short(&categories[i], 28));
        } else if i % every == 0 {
            p.text(center, p.bottom + 15.0, "middle", &short(&categories[i], (7 * every).min(24)));
        }
    }
    for (k, d) in drawn.iter().enumerate().filter(|d| !d.1.is_empty()) {
        let _ = write!(p.out, r#"<path d="{d}" fill="{}"/>"#, color(k));
    }
    let left = p.left;
    let mut below: Option<Vec<(f64, f64)>> = None;
    for (k, l) in lines.iter().enumerate().filter(|_| !horizontal) {
        let pts: Vec<(f64, f64)> = l.values.iter().take(n).enumerate().map(|(i, v)| (left + (i as f64 + 0.5) * slot, p.at(*v, l.secondary))).collect();
        match l.area {
            Area::None => {}
            Area::Filled => p.shade(&pts, None, series.len() + k),
            Area::Stacked => {
                let floor = p.by(0.0);
                let base = below.take().unwrap_or_else(|| pts.iter().map(|t| (t.0, floor)).collect());
                p.shade(&pts, Some(&base), series.len() + k);
                below = Some(pts.clone());
            }
        }
        p.path(pts.into_iter(), &format!(r#"stroke="{}" stroke-width="@1.8" clip-path="url(#c)""#, color(series.len() + k)));
    }
    if horizontal {
        let zero = p.bx(0.0);
        p.line(zero, p.top, zero, p.bottom, r#"class="axis""#);
    } else {
        let zero = p.by(0.0);
        p.line(p.left, zero, p.right, zero, r#"class="axis""#);
    }
    p.markers(markers);
    (p.out, height, legend)
}

fn boxes(groups: &[stataxis_core::BoxGroup], st: &ChartStyle) -> Drawn {
    let groups = &groups[..groups.len().min(40)];
    let mut y = Range::default();
    for g in groups {
        [g.low, g.high].iter().chain(&g.outliers).for_each(|v| y.add(*v));
    }
    let mut p = Plot::new((0.0, groups.len().max(1) as f64), y_range(st, y.padded(0.05)), 300.0);
    p.y_axis();
    for (i, g) in groups.iter().enumerate() {
        let c = p.px(i as f64 + 0.5);
        let half = ((p.right - p.left) / groups.len() as f64 * 0.3).min(36.0);
        let (l, a, m, b, h) = (p.by(g.low), p.by(g.q1), p.by(g.median), p.by(g.q3), p.by(g.high));
        let _ = write!(
            p.out,
            r#"<path d="M{c:.1} {l:.1}V{a:.1}M{c:.1} {b:.1}V{h:.1}M{:.1} {b:.1}H{:.1}V{a:.1}H{:.1}Z" fill="{}" fill-opacity=".22" stroke="{}" stroke-width="@1.4"/><path d="M{:.1} {m:.1}H{:.1}" stroke="{}" stroke-width="@2.4"/>"#,
            c - half, c + half, c - half, color(0), color(0), c - half, c + half, color(0)
        );
        let x = i as f64 + 0.5;
        p.points(&PointSet { name: String::new(), x: vec![x; g.outliers.len()], y: g.outliers.clone(), ..Default::default() }, 1, 2.2);
        p.points(&PointSet { name: String::new(), x: vec![x], y: vec![g.mean], ..Default::default() }, 2, 3.0);
        p.text(c, p.bottom + 15.0, "middle", &short(&g.name, (110 / groups.len().max(1)).max(4)));
    }
    (p.out, 300.0, vec![(t!("Mediana y cuartiles").into(), color(0)), (t!("Atípicos").into(), color(1)), (t!("Media").into(), color(2))])
}

/// Means joined by lines with their interval at every category.
fn means(categories: &[String], series: &[MeanSeries], st: &ChartStyle) -> Drawn {
    let n = categories.len();
    let mut y = Range::default();
    for s in series {
        [&s.mean, &s.low, &s.high].into_iter().for_each(|v| y.all(v));
    }
    let mut p = Plot::new((0.0, n.max(1) as f64), y_range(st, y.padded(0.05)), 300.0);
    p.y_axis();
    p.x_axis_line();
    let shown = &series[..series.len().min(12)];
    // Series sharing a category are set apart so that their bars do not overlap.
    let gap = (0.5 / shown.len().max(1) as f64).min(0.08);
    for (k, s) in shown.iter().enumerate() {
        let shift = (k as f64 - (shown.len() as f64 - 1.0) / 2.0) * gap;
        let at = |i: usize| i as f64 + 0.5 + shift;
        let line: Vec<(f64, f64)> = s.mean.iter().enumerate().map(|(i, m)| (p.px(at(i)), p.py(*m))).collect();
        p.path(line.into_iter(), &format!(r#"stroke="{}" stroke-width="@1.4" clip-path="url(#c)""#, color(k)));
        let mut d = String::new();
        for i in (0..n).filter(|i| s.low[*i].is_finite() && s.high[*i].is_finite()) {
            let (x, a, b) = (p.px(at(i)), p.py(s.low[i]), p.py(s.high[i]));
            let _ = write!(d, "M{x:.1} {a:.1}V{b:.1}M{:.1} {a:.1}h8M{:.1} {b:.1}h8", x - 4.0, x - 4.0);
        }
        let _ = write!(p.out, r#"<path d="{d}" fill="none" stroke="{}" stroke-width="@1.6" clip-path="url(#c)"/>"#, color(k));
        p.points(&PointSet { name: String::new(), x: (0..n).map(at).collect(), y: s.mean.clone(), ..Default::default() }, k, 3.2);
    }
    let every = n.div_ceil(16).max(1);
    for (i, c) in categories.iter().enumerate().step_by(every) {
        p.text(p.px(i as f64 + 0.5), p.bottom + 15.0, "middle", &short(c, (110 * every / n.max(1)).clamp(4, 30)));
    }
    (p.out, 300.0, shown.iter().enumerate().map(|(i, s)| (s.name.clone(), color(i))).collect())
}

/// Slices of a total with their names and shares.
fn pie(categories: &[String], values: &[f64]) -> Drawn {
    let total: f64 = values.iter().filter(|v| **v > 0.0).sum();
    let (cx, cy, r) = (W / 2.0, 150.0, 112.0);
    let mut out = String::new();
    let mut at = 0.0;
    for (i, v) in values.iter().enumerate().filter(|v| *v.1 > 0.0) {
        let share = v / total;
        let point = |f: f64, r: f64| { let a = std::f64::consts::TAU * f; (cx + r * a.sin(), cy - r * a.cos()) };
        let ((x0, y0), (x1, y1)) = (point(at, r), point(at + share, r));
        let shape = if share > 0.999_999 {
            format!("M{cx:.1} {:.1}a{r} {r} 0 1 1 -.01 0Z", cy - r)
        } else {
            format!("M{cx:.1} {cy:.1}L{x0:.2} {y0:.2}A{r} {r} 0 {} 1 {x1:.2} {y1:.2}Z", u8::from(share > 0.5))
        };
        let _ = write!(out, r#"<path d="{shape}" fill="{}" stroke="var(--card)" stroke-width="1.5"/>"#, color(i));
        if share >= 0.015 {
            let (x, y) = point(at + share / 2.0, r + 14.0);
            let anchor = if (x - cx).abs() < 12.0 { "middle" } else if x > cx { "start" } else { "end" };
            let _ = write!(out, r#"<text x="{x:.1}" y="{:.1}" text-anchor="{anchor}">{} · {}</text>"#, y + 3.5, escape(&short(&categories[i], 30)), escape(&pct(share, 1)));
        }
        at += share;
    }
    // The smallest slices have no room for their name.
    let hidden = values.iter().any(|v| *v / total < 0.015);
    (out, 300.0, if hidden { categories.iter().enumerate().map(|(i, c)| (c.clone(), color(i))).collect() } else { vec![] })
}

/// Points below the diagonal, names on it and correlations above.
fn matrix(names: &[String], columns: &[Vec<f64>], correlations: &[Vec<f64>], groups: &[String], codes: &[usize]) -> Drawn {
    let k = names.len().max(1);
    let (left, top, side) = (24.0, 10.0, (W - 48.0) / k as f64);
    let tall = side.min(150.0);
    let mut out = String::new();
    let ranges: Vec<(f64, f64)> = columns.iter().map(|c| { let mut r = Range::default(); r.all(c); r.padded(0.06) }).collect();
    for i in 0..names.len() {
        for j in 0..names.len() {
            let (x, y) = (left + j as f64 * side, top + i as f64 * tall);
            let _ = write!(out, r#"<path d="M{x:.1} {y:.1}h{:.1}v{:.1}h-{:.1}Z" fill="none" class="grid"/>"#, side - 4.0, tall - 4.0, side - 4.0);
            let middle = (x + side / 2.0 - 2.0, y + tall / 2.0 + 2.0);
            if i == j {
                let _ = write!(out, r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" class="v" font-weight="bold">{}</text>"#, middle.0, middle.1, escape(&short(&names[i], (side / 6.5) as usize)));
            } else if j > i {
                let c = correlations[i][j];
                let size = 11.0 + 9.0 * if c.is_finite() { c.abs() } else { 0.0 };
                let _ = write!(out, r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" style="font-size:{size:.0}px">{}</text>"#, middle.0, middle.1 + 2.0, escape(&num(c, 2)));
            } else {
                let place = |v: f64, r: (f64, f64)| (v - r.0) / (r.1 - r.0);
                let mut drawn = vec![String::new(); groups.len() + 1];
                for (r, (a, b)) in columns[j].iter().zip(&columns[i]).enumerate().filter(|p| p.1 .0.is_finite() && p.1 .1.is_finite()) {
                    let g = codes.get(r).copied().unwrap_or(0).min(groups.len());
                    let _ = write!(drawn[g], "M{:.1} {:.1}h0", x + place(*a, ranges[j]) * (side - 4.0), y + tall - 4.0 - place(*b, ranges[i]) * (tall - 4.0));
                }
                for (g, d) in drawn.iter().enumerate().filter(|d| !d.1.is_empty()) {
                    let _ = write!(out, r#"<path d="{d}" stroke="{}" stroke-width="3" stroke-linecap="round" stroke-opacity=".65"/>"#, color(g));
                }
            }
        }
    }
    (out, top + tall * k as f64 + 4.0, groups.iter().enumerate().map(|(i, g)| (g.clone(), color(i))).collect())
}

fn heatmap(x: &[String], y: &[String], values: &[Vec<f64>], min: f64, max: f64) -> Drawn {
    let (nx, ny) = (x.len().min(60), y.len().min(60));
    let left = 130.0;
    let cell = ((W - left - 16.0) / nx.max(1) as f64).min(64.0);
    let tall = cell.clamp(14.0, 32.0);
    let mut out = String::new();
    let diverging = min < 0.0 && max > 0.0;
    for (r, row) in values.iter().take(ny).enumerate() {
        let cy = 8.0 + r as f64 * tall;
        let _ = write!(out, r#"<text x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#, left - 6.0, cy + tall / 2.0 + 3.5, escape(&short(&y[r], 20)));
        for (c, v) in row.iter().take(nx).enumerate() {
            let (fill, strength) = if !v.is_finite() {
                ("var(--muted)", 0.1)
            } else if diverging {
                (if *v < 0.0 { "var(--s2)" } else { "var(--s1)" }, (v / if *v < 0.0 { min } else { max }).clamp(0.0, 1.0))
            } else {
                ("var(--s1)", ((v - min) / (max - min).max(1e-300)).clamp(0.0, 1.0))
            };
            let cx = left + c as f64 * cell;
            let _ = write!(out, r#"<rect x="{cx:.1}" y="{cy:.1}" width="{:.1}" height="{:.1}" fill="{fill}" fill-opacity="{:.2}"/>"#, cell - 1.0, tall - 1.0, 0.04 + 0.8 * strength);
            if cell >= 34.0 && v.is_finite() {
                let _ = write!(out, r#"<text x="{:.1}" y="{:.1}" text-anchor="middle" class="v">{}</text>"#, cx + cell / 2.0, cy + tall / 2.0 + 3.5, trim((v * 100.0).round() / 100.0));
            }
        }
    }
    let base = 8.0 + ny as f64 * tall;
    for (c, name) in x.iter().take(nx).enumerate() {
        let cx = left + (c as f64 + 0.5) * cell;
        let _ = write!(out, r#"<text x="{cx:.1}" y="{:.1}" text-anchor="end" transform="rotate(-35 {cx:.1} {:.1})">{}</text>"#, base + 12.0, base + 12.0, escape(&short(name, 18)));
    }
    (out, base + 78.0, vec![])
}

/// Part of a polygon of points (x, y, height) where `f` is positive.
fn clip(p: &[[f64; 3]], f: &dyn Fn(&[f64; 3]) -> f64) -> Vec<[f64; 3]> {
    let mut out = vec![];
    for (i, a) in p.iter().enumerate() {
        let b = &p[(i + 1) % p.len()];
        let (u, v) = (f(a), f(b));
        if u >= 0.0 {
            out.push(*a);
        }
        if (u > 0.0 && v < 0.0) || (u < 0.0 && v > 0.0) {
            let t = u / (u - v);
            out.push([0, 1, 2].map(|k| a[k] + t * (b[k] - a[k])));
        }
    }
    out
}

/// Every level adds a coat of colour over the ones below. The plane is a
/// rectangle or the triangle of a mixture.
fn contour(x: &[f64], y: &[f64], values: &[Vec<f64>], lines: &[LevelLine], points: &[PointSet], corners: &[String]) -> Drawn {
    let ends = |v: &[f64]| (v.first().copied().unwrap_or(0.0), v.last().copied().unwrap_or(1.0));
    let triangle = corners.len() == 3;
    let height = if triangle { 420.0 } else { 380.0 };
    let mut p = Plot::new(ends(x), ends(y), height);
    if triangle {
        // Same scale in both directions.
        let side = (p.bottom - p.top - 24.0) / (p.y.1 - p.y.0);
        p.left = (W - side) / 2.0;
        p.right = p.left + side;
        p.top += 24.0;
    }
    let slope = 2.0 * (p.y.1 - p.y.0);
    let levels: Vec<f64> = std::iter::once(f64::NEG_INFINITY).chain(lines.iter().map(|l| l.value)).collect();
    for level in levels {
        let mut d = String::new();
        for i in 1..y.len() {
            // Whole cells of a row are joined.
            let mut run: Option<(f64, f64)> = None;
            for j in 1..=x.len() {
                let cell = (j < x.len()).then(|| [(i - 1, j - 1), (i - 1, j), (i, j), (i, j - 1)].map(|(r, c)| [x[c], y[r], values.get(r).and_then(|v| v.get(c)).copied().unwrap_or(f64::NAN)])).filter(|c| c.iter().all(|c| c[2].is_finite()));
                let mut part = cell.map(|c| c.to_vec()).unwrap_or_default();
                if triangle {
                    part = clip(&clip(&part, &|q| slope * q[0] - q[1]), &|q| slope * (1.0 - q[0]) - q[1]);
                }
                part = if level.is_finite() { clip(&part, &|q| q[2] - level) } else { part };
                let whole = cell.is_some_and(|c| part == c);
                if whole {
                    run = Some((run.map_or(x[j - 1], |r| r.0), x[j]));
                    continue;
                }
                if let Some((a, b)) = run.take() {
                    let _ = write!(d, "M{:.1} {:.1}H{:.1}V{:.1}H{:.1}Z", p.px(a), p.py(y[i - 1]), p.px(b), p.py(y[i]), p.px(a));
                }
                if part.len() > 2 {
                    part.iter().enumerate().for_each(|(k, q)| { let _ = write!(d, "{}{:.1} {:.1}", if k == 0 { 'M' } else { 'L' }, p.px(q[0]), p.py(q[1])); });
                    d.push('Z');
                }
            }
        }
        let _ = write!(p.out, r#"<path d="{d}" fill="{}" fill-opacity="{}"/>"#, color(0), if level.is_finite() { ".12" } else { ".05" });
    }
    let mut placed: Vec<(f64, f64)> = vec![];
    let mut labels = vec![];
    for l in lines {
        let mut d = String::new();
        for s in &l.segments {
            let _ = write!(d, "M{:.1} {:.1}L{:.1} {:.1}", p.px(s[0]), p.py(s[1]), p.px(s[2]), p.py(s[3]));
        }
        let _ = write!(p.out, r#"<path d="{d}" fill="none" stroke="{}" stroke-width="@1"/>"#, color(0));
        // The value goes where the line is farthest from the other values.
        let free = |q: &(f64, f64)| placed.iter().map(|o| (o.0 - q.0).hypot(1.6 * (o.1 - q.1))).chain([2.0 * (q.0 - p.left), 2.0 * (p.right - q.0), 3.0 * (q.1 - p.top), 3.0 * (p.bottom - q.1)]).fold(f64::INFINITY, f64::min);
        let spot = l.segments.iter().map(|s| (p.px((s[0] + s[2]) / 2.0), p.py((s[1] + s[3]) / 2.0))).max_by(|a, b| free(a).total_cmp(&free(b)));
        if let Some(q) = spot.filter(|q| free(q) > 26.0) {
            placed.push(q);
            labels.push((q, trim(l.value)));
        }
    }
    for ((lx, ly), s) in labels {
        let _ = write!(p.out, r#"<text x="{lx:.1}" y="{:.1}" text-anchor="middle" class="v" stroke="var(--card)" stroke-opacity=".7" stroke-width="3" paint-order="stroke">{}</text>"#, ly + 3.5, escape(&s));
    }
    if triangle {
        let (l, r, b, t) = (p.left, p.right, p.bottom, p.top);
        let m = (l + r) / 2.0;
        let _ = write!(p.out, r#"<path d="M{l:.1} {b:.1}H{r:.1}L{m:.1} {t:.1}Z" fill="none" class="axis"/>"#);
        p.text(l, b + 16.0, "middle", &short(&corners[0], 30));
        p.text(r, b + 16.0, "middle", &short(&corners[1], 24));
        p.text(m, t - 8.0, "middle", &short(&corners[2], 40));
    } else {
        for t in ticks(p.y.0, p.y.1, 5) {
            let at = p.py(t);
            p.text(p.left - 6.0, at + 3.5, "end", &tick_label(t));
        }
        p.x_axis(AxisKind::Value);
    }
    let mut legend = vec![];
    for (i, s) in points.iter().enumerate() {
        let last = i + 1 == points.len();
        let fill = if last { color(1) } else { "var(--text2)".to_string() };
        for (a, b) in s.x.iter().zip(&s.y).filter(|(a, b)| a.is_finite() && b.is_finite()) {
            let _ = write!(p.out, r#"<circle cx="{:.1}" cy="{:.1}" r="{}" fill="{fill}" stroke="var(--card)"/>"#, p.px(*a), p.py(*b), if last { 5.5 } else { 3.2 });
        }
        legend.push((s.name.clone(), fill));
    }
    (p.out, height, legend)
}

fn dendrogram(labels: &[String], merges: &[stataxis_core::Merge], cut: f64, st: &ChartStyle) -> Drawn {
    let n = labels.len();
    let top = merges.iter().map(|m| m.height).fold(0.0, f64::max).max(1e-12) * 1.05;
    let mut p = Plot::new((0.0, n.max(1) as f64), y_range(st, (0.0, top)), 320.0);
    p.y_axis();
    // Leaf order follows a depth-first walk of the tree.
    let mut order = Vec::with_capacity(n);
    let mut stack = vec![(n + merges.len()).saturating_sub(1)];
    while let Some(k) = stack.pop() {
        if k < n {
            order.push(k);
        } else if let Some(m) = merges.get(k - n) {
            stack.push(m.right);
            stack.push(m.left);
        }
    }
    let mut at = vec![(0.0, 0.0); n + merges.len()];
    order.iter().enumerate().for_each(|(i, k)| at[*k] = (i as f64 + 0.5, 0.0));
    let mut d = String::new();
    for (i, m) in merges.iter().enumerate() {
        let (a, b) = (at[m.left], at[m.right]);
        let _ = write!(d, "M{:.1} {:.1}V{:.1}H{:.1}V{:.1}", p.px(a.0), p.py(a.1), p.py(m.height), p.px(b.0), p.py(b.1));
        at[n + i] = ((a.0 + b.0) / 2.0, m.height);
    }
    let _ = write!(p.out, r#"<path d="{d}" fill="none" stroke="{}" stroke-width="@1.2" clip-path="url(#c)"/>"#, color(0));
    if n <= 40 {
        for (i, k) in order.iter().enumerate() {
            p.text(p.px(i as f64 + 0.5), p.bottom + 14.0, "middle", &short(&labels[*k], (100 / n.max(1)).max(3)));
        }
    }
    p.markers(&[Marker::y(cut, t!("Corte"))]);
    (p.out, 320.0, vec![])
}

fn graph(nodes: &[stataxis_core::GraphNode], edges: &[(String, String)]) -> Drawn {
    let nodes = &nodes[..nodes.len().min(120)];
    let depth = nodes.iter().map(|n| n.depth).max().unwrap_or(0) + 1;
    let mut column = vec![0usize; depth];
    let col_w = (W - 16.0) / depth as f64;
    let box_w = (col_w - 26.0).clamp(24.0, 150.0);
    let mut at = std::collections::HashMap::new();
    for n in nodes {
        at.insert(n.id.as_str(), (8.0 + n.depth as f64 * col_w, 10.0 + column[n.depth] as f64 * 34.0));
        column[n.depth] += 1;
    }
    let mut out = String::new();
    for (a, b) in edges.iter().take(600) {
        if let (Some(a), Some(b)) = (at.get(a.as_str()), at.get(b.as_str())) {
            let (x1, y1, x2, y2) = (a.0 + box_w, a.1 + 12.0, b.0, b.1 + 12.0);
            let m = (x1 + x2) / 2.0;
            let _ = write!(out, r#"<path d="M{x1:.1} {y1:.1}C{m:.1} {y1:.1} {m:.1} {y2:.1} {x2:.1} {y2:.1}" fill="none" class="axis"/>"#);
        }
    }
    for n in nodes {
        let (x, y) = at[n.id.as_str()];
        let c = match n.role.as_str() {
            "input" => color(0),
            "output" => color(1),
            _ => color(2),
        };
        let _ = write!(
            out,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{box_w:.1}" height="24" rx="4" fill="{c}" fill-opacity=".12" stroke="{c}"/><text x="{:.1}" y="{:.1}" text-anchor="middle">{}</text>"#,
            x + box_w / 2.0,
            y + 15.5,
            escape(&short(&n.label, (box_w / 6.2) as usize))
        );
    }
    let height = 20.0 + column.iter().max().copied().unwrap_or(1) as f64 * 34.0;
    (out, height, vec![(t!("Entradas").into(), color(0)), (t!("Resultados").into(), color(1)), (t!("Ecuaciones").into(), color(2))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_ticks() {
        assert_eq!(ticks(0.0, 10.0, 5), [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        assert_eq!(ticks(-0.3, 0.31, 3), [-0.25, 0.0, 0.25]);
        assert_eq!((tick_label(2_500_000.0), tick_label(0.25), tick_label(120.0)), ("2,5 M".into(), "0,25".into(), "120".into()));
    }
}
