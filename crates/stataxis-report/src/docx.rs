//! Word document: real tables within the margins, figures, numbered captions,
//! cover, header and page numbers.

use crate::outline::{captions, chart_key, heading, hidden, table_key, Caption, Kind};
use crate::{date_time, picture, provenance, status_label, svg, Block, Document, TABLE_ROWS};
use stataxis_core::i18n::{self, local};
use stataxis_core::{project::Part, t, tf, Cell, Lang, Result, ResultRecord, ResultTable, StatError};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use zip::{write::SimpleFileOptions, ZipWriter};

/// Width of the text of an A4 page with margins of 2,5 cm, in twentieths of a point.
const TEXT_WIDTH: f64 = 9_070.0;
/// English metric units per twentieth of a point.
const EMU: f64 = 635.0;
/// Space at both sides of the text of a cell.
const PADDING: f64 = 120.0;

fn xml(s: &str) -> String {
    svg::escape(s)
}

#[derive(Default)]
struct Writer {
    body: String,
    media: Vec<(String, Vec<u8>)>,
    /// Pictures already stored, by their identifier.
    stored: HashMap<String, usize>,
    drawings: usize,
}

impl Writer {
    fn paragraph(&mut self, style: &str, runs: &str) {
        let _ = write!(self.body, r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{runs}</w:p>"#);
    }

    /// One paragraph per line; lines that start with a hyphen are a list.
    fn text(&mut self, style: &str, text: &str) {
        for line in local(text).lines().map(str::trim).filter(|l| !l.is_empty()) {
            match line.strip_prefix("- ").or_else(|| line.strip_prefix("• ")) {
                Some(item) if style == "Normal" => self.paragraph("ListBullet", &run(item)),
                _ => self.paragraph(style, &run(line)),
            }
        }
    }

    fn caption(&mut self, c: &Caption) {
        let style = if c.kind == Kind::Table { "TableCaption" } else { "Caption" };
        // Plain numbers are fields, so that Word can list tables and figures.
        let number = if c.number.bytes().all(|b| b.is_ascii_digit()) {
            let field = |kind: &str| format!(r#"<w:r><w:rPr><w:b/></w:rPr><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
            format!(
                r#"{}<w:r><w:rPr><w:b/></w:rPr><w:instrText xml:space="preserve"> SEQ {} \* ARABIC \r {} </w:instrText></w:r>{}{}{}"#,
                field("begin"),
                xml(c.name()),
                c.number,
                field("separate"),
                bold(&c.number),
                field("end")
            )
        } else {
            bold(&c.number)
        };
        let runs = format!("{}{number}{}{}", bold(&format!("{} ", local(c.name()))), bold(". "), run(&c.title));
        self.paragraph(style, &runs);
    }

    /// Index of the picture among those of the document.
    fn store(&mut self, key: String, extension: &str, bytes: impl FnOnce() -> Result<Vec<u8>>) -> Result<usize> {
        if let Some(i) = self.stored.get(&key) {
            return Ok(*i);
        }
        let bytes = bytes()?;
        self.media.push((format!("image{}.{extension}", self.media.len() + 1), bytes));
        self.stored.insert(key, self.media.len());
        Ok(self.media.len())
    }

    /// Run with a picture; the sizes are in twentieths of a point.
    fn drawing(&mut self, image: usize, width: f64, height: f64, description: &str) -> String {
        self.drawings += 1;
        let (id, cx, cy) = (self.drawings, (width * EMU).round(), (height * EMU).round());
        let description = xml(description);
        format!(
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Picture {id}" descr="{description}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}" descr="{description}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdImage{image}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )
    }

    /// Picture of the project, with its caption below when it has one.
    fn figure(&mut self, image: usize, pixels: (u32, u32), width: f64, caption: &Caption) {
        let ratio = f64::from(pixels.1) / f64::from(pixels.0.max(1));
        // It must fit in one page together with its caption.
        let width = width.min(11_500.0 / ratio.max(1e-9));
        let run = self.drawing(image, width, width * ratio, &format!("{} {}", caption.label(), caption.title));
        self.paragraph("Figure", &run);
        self.caption(caption);
    }

    fn table(&mut self, head: &[String], rows: &[Vec<String>], numeric: &[bool], strong: &[usize]) {
        let all: Vec<usize> = (0..head.len()).collect();
        let (size, groups) = arrange(head, rows, numeric, &all);
        for (k, (columns, widths)) in groups.iter().enumerate() {
            if k > 0 {
                self.paragraph("Meta", "");
            }
            let total: f64 = widths.iter().sum();
            let _ = write!(
                self.body,
                r#"<w:tbl><w:tblPr><w:tblStyle w:val="StatTable"/><w:tblW w:w="{total:.0}" w:type="dxa"/><w:jc w:val="center"/><w:tblLayout w:type="fixed"/><w:tblLook w:val="0420" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid>"#
            );
            widths.iter().for_each(|w| {
                let _ = write!(self.body, r#"<w:gridCol w:w="{w:.0}"/>"#);
            });
            self.body.push_str("</w:tblGrid>");
            let half_points = (size * 2.0).round();
            let mut line = |cells: &[String], first: bool, bold: bool| {
                self.body.push_str(if first { "<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>" } else { "<w:tr><w:trPr><w:cantSplit/></w:trPr>" });
                for (c, w) in columns.iter().zip(widths) {
                    let align = if numeric.get(*c) == Some(&true) { r#"<w:jc w:val="right"/>"# } else { "" };
                    let strong = if first || bold { "<w:b/>" } else { "" };
                    let _ = write!(
                        self.body,
                        r#"<w:tc><w:tcPr><w:tcW w:w="{w:.0}" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:pStyle w:val="TableText"/>{align}</w:pPr><w:r><w:rPr>{strong}<w:sz w:val="{half_points}"/><w:szCs w:val="{half_points}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p></w:tc>"#,
                        xml(cells.get(*c).map_or("", String::as_str))
                    );
                }
                self.body.push_str("</w:tr>");
            };
            line(head, true, true);
            rows.iter().enumerate().for_each(|(i, r)| line(r, false, strong.contains(&i)));
            self.body.push_str("</w:tbl>");
        }
        self.paragraph("Meta", "");
    }
}

fn run(s: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#, xml(s))
}
fn bold(s: &str) -> String {
    format!(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, xml(s))
}

/// Width of a text in twentieths of a point, a little above the real one.
fn measure(s: &str, size: f64) -> f64 {
    let units: f64 = s
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | '.' | ',' | ';' | ':' | '\'' | '|' | '!' | '(' | ')' | ' ' => 0.32,
            'm' | 'w' | 'M' | 'W' | '%' | '…' => 0.92,
            c if c.is_uppercase() => 0.68,
            _ => 0.54,
        })
        .sum();
    units * size * 20.0
}

type Group = (Vec<usize>, Vec<f64>);

/// Font size and widths with which a table fits between the margins. The
/// texts are wrapped first, then the letter is reduced, and a table that is
/// still too wide continues below, repeating its first column.
fn arrange(head: &[String], rows: &[Vec<String>], numeric: &[bool], columns: &[usize]) -> (f64, Vec<Group>) {
    let sizes = |size: f64| -> (Vec<f64>, Vec<f64>) {
        let word = |s: &str| s.split_whitespace().map(|w| measure(w, size)).fold(0.0, f64::max);
        columns
            .iter()
            .map(|c| {
                let texts = || rows.iter().filter_map(|r| r.get(*c)).map(String::as_str);
                // The header is bold.
                let title = head[*c].as_str();
                let wide = texts().map(|s| measure(s, size)).fold(measure(title, size) * 1.08, f64::max);
                let body = if numeric.get(*c) == Some(&true) { texts().map(|s| measure(s, size)).fold(0.0, f64::max) } else { texts().map(word).fold(0.0, f64::max) };
                (wide + PADDING, (word(title) * 1.08).max(body) + PADDING)
            })
            .unzip()
    };
    for size in [9.0, 8.0, 7.0, 6.5] {
        let (wide, narrow) = sizes(size);
        let (total, least): (f64, f64) = (wide.iter().sum(), narrow.iter().sum());
        if total <= TEXT_WIDTH {
            return (size, vec![(columns.to_vec(), wide)]);
        }
        if least <= TEXT_WIDTH {
            let share = (TEXT_WIDTH - least) / (total - least).max(1e-9);
            return (size, vec![(columns.to_vec(), narrow.iter().zip(&wide).map(|(n, w)| n + (w - n) * share).collect())]);
        }
    }
    let size = 7.0;
    let (_, narrow) = sizes(size);
    let widths: Vec<f64> = narrow.iter().map(|w| w.min(TEXT_WIDTH / 2.0)).collect();
    let mut groups: Vec<Group> = vec![(vec![columns[0]], vec![widths[0]])];
    for (c, w) in columns.iter().zip(&widths).skip(1) {
        let last = groups.len() - 1;
        if groups[last].1.iter().sum::<f64>() + w > TEXT_WIDTH {
            groups.push((vec![columns[0]], vec![widths[0]]));
        }
        let last = groups.len() - 1;
        groups[last].0.push(*c);
        groups[last].1.push(*w);
    }
    (size, groups)
}

fn cover(w: &mut Writer, d: &Document) -> Result<()> {
    let l = &d.layout;
    let mut logos = String::new();
    for i in l.logos.iter().filter_map(|id| d.image(id)) {
        let at = w.store(i.id.clone(), picture::extension(i), || Ok(picture::bytes(i)))?;
        let ratio = f64::from(i.width) / f64::from(i.height.max(1));
        // Up to 2,5 cm high and 6 cm wide.
        let height = 1_417.0f64.min(3_400.0 / ratio.max(1e-9));
        if !logos.is_empty() {
            logos.push_str(&run("      "));
        }
        logos.push_str(&w.drawing(at, height * ratio, height, &i.name));
    }
    w.paragraph("Figure", &logos);
    w.text("Title", &d.title);
    w.text("Subtitle", &l.subtitle);
    w.text("Author", &l.authors);
    w.text("Date", &l.date);
    w.body.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
    Ok(())
}

pub fn to_docx(d: &Document) -> Result<Vec<u8>> {
    i18n::with(d.lang, || build(d))
}

fn build(d: &Document) -> Result<Vec<u8>> {
    let mut w = Writer::default();
    if d.layout.cover {
        cover(&mut w, d)?;
    } else {
        w.text("Title", &d.title);
        w.paragraph("Meta", &run(&tf!("Generado con StatAxis {} el {}", d.app_version, date_time(d.generated_at))));
    }
    w.text("Normal", &d.notes);
    let mut level = 0;
    for (b, own) in d.blocks.iter().zip(captions(d)) {
        match b {
            Block::Heading { text, level: l } => {
                level = *l;
                w.paragraph(&format!("Heading{l}"), &run(text));
            }
            Block::Note { text } => w.text("Normal", text),
            Block::Image { image_id, width, .. } => {
                if let (Some(i), Some(c)) = (d.image(image_id), own.get("image")) {
                    let at = w.store(i.id.clone(), picture::extension(i), || Ok(picture::bytes(i)))?;
                    w.figure(at, (i.width, i.height), TEXT_WIDTH * f64::from(*width) / 100.0, c);
                }
            }
            Block::Result { record, comment, parts } => result(&mut w, record, comment, parts, &own, d.layout.provenance, level + 1)?,
        }
    }
    if d.layout.datasets && !d.datasets.is_empty() {
        w.paragraph("Heading1", &run(t!("Datos utilizados")));
        for s in &d.datasets {
            w.paragraph("Normal", &format!("{}{}", bold(&format!("{} ", local(&s.name))), run(s.source.path().unwrap_or(t!("Conjunto interno del proyecto")))));
            s.recipe.iter().for_each(|r| w.paragraph("ListBullet", &run(&r.describe())));
        }
    }
    pack(d, w)
}

fn result(w: &mut Writer, r: &ResultRecord, comment: &str, parts: &BTreeMap<String, Part>, own: &BTreeMap<String, Caption>, origin: bool, level: u8) -> Result<()> {
    let a = &r.result;
    let shown = |key: &str| !hidden(parts, key);
    if let Some(title) = heading(a, parts) {
        w.paragraph(&format!("Heading{}", level.clamp(1, 3)), &run(&title));
        w.text("Meta", &a.subtitle);
    }
    if origin {
        w.text("Meta", &provenance(r));
    }
    w.text("Normal", comment);
    if shown("metrics") && !a.metrics.is_empty() {
        // Two pairs per row take half the height.
        let items: Vec<(String, String)> = a.metrics.iter().map(|m| (local(&m.label).into_owned(), local(&m.value.display(m.format)).into_owned())).collect();
        let pairs = if items.len() > 3 { 2 } else { 1 };
        let (name, value) = (local(t!("Métrica")).into_owned(), local(t!("Valor")).into_owned());
        let head: Vec<String> = (0..pairs).flat_map(|_| [name.clone(), value.clone()]).collect();
        let half = items.len().div_ceil(pairs);
        let rows: Vec<Vec<String>> = (0..half)
            .map(|i| (0..pairs).flat_map(|p| items.get(i + p * half).map_or([String::new(), String::new()], |(k, v)| [k.clone(), v.clone()])).collect())
            .collect();
        w.table(&head, &rows, &(0..2 * pairs).map(|i| i % 2 == 1).collect::<Vec<_>>(), &[]);
    }
    if shown("equation") && !a.equation.is_empty() {
        w.paragraph("Normal", &bold(t!("Ecuación")));
        for line in local(&a.equation).lines().filter(|l| !l.trim().is_empty()) {
            let _ = write!(w.body, r#"<w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><m:oMath><m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t xml:space="preserve">{}</m:t></m:r></m:oMath></w:p>"#, xml(line.trim()));
        }
    }
    if shown("interpretation") {
        a.interpretation.iter().for_each(|t| w.text("Normal", t));
    }
    if shown("assumptions") && !a.assumptions.is_empty() {
        w.paragraph("Normal", &bold(t!("Supuestos y comprobaciones")));
        for c in &a.assumptions {
            w.paragraph("ListBullet", &format!("{}{}", bold(&format!("{}: {}. ", c.name, status_label(c.status))), run(&c.explanation)));
        }
    }
    for c in &a.charts {
        if let Some(caption) = own.get(&chart_key(&c.id)) {
            let at = w.store(format!("{}/{}", r.id, c.id), "png", || Ok(svg::png(c, 3.0)?.0))?;
            w.figure(at, svg::size(c), TEXT_WIDTH, caption);
        }
    }
    for t in &a.tables {
        if let Some(caption) = own.get(&table_key(&t.id)) {
            w.caption(caption);
            table(w, t);
        }
    }
    Ok(())
}

fn table(w: &mut Writer, t: &ResultTable) {
    let numeric: Vec<bool> = (0..t.columns.len()).map(|c| t.rows.iter().any(|r| matches!(r.get(c), Some(Cell::Num(_))))).collect();
    let head: Vec<String> = t.columns.iter().map(|c| local(&c.label).into_owned()).collect();
    let rows: Vec<Vec<String>> = t
        .rows
        .iter()
        .take(TABLE_ROWS)
        .map(|r| r.iter().enumerate().map(|(c, v)| local(&v.display(t.columns.get(c).map(|c| c.format).unwrap_or_default())).into_owned()).collect())
        .collect();
    if head.is_empty() {
        return;
    }
    w.table(&head, &rows, &numeric, &t.strong);
    if t.rows.len() > TABLE_ROWS {
        w.paragraph("Meta", &run(&tf!("Se muestran {} de {} filas. La exportación a Excel las incluye todas.", TABLE_ROWS, t.rows.len())));
    }
}

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

fn styles(lang: Lang) -> String {
    let lang = match lang {
        Lang::Es => "es-ES",
        Lang::En => "en-GB",
    };
    let mut o = format!(
        r#"{XML}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="{lang}"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="264" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#
    );
    let mut add = |id: &str, name: &str, paragraph: &str, letters: &str| {
        let _ = write!(o, r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr>{paragraph}</w:pPr><w:rPr>{letters}</w:rPr></w:style>"#);
    };
    add("Title", "Title", r#"<w:spacing w:before="1800" w:after="160" w:line="240" w:lineRule="auto"/><w:jc w:val="center"/>"#, r#"<w:b/><w:sz w:val="52"/><w:szCs w:val="52"/>"#);
    add("Subtitle", "Subtitle", r#"<w:spacing w:after="900"/><w:jc w:val="center"/>"#, r#"<w:color w:val="4B5563"/><w:sz w:val="30"/><w:szCs w:val="30"/>"#);
    add("Author", "Author", r#"<w:spacing w:after="60"/><w:jc w:val="center"/>"#, r#"<w:sz w:val="26"/><w:szCs w:val="26"/>"#);
    add("Date", "Date", r#"<w:spacing w:before="600"/><w:jc w:val="center"/>"#, r#"<w:color w:val="6B7280"/>"#);
    for (i, size, before) in [(1, 32, 360), (2, 26, 280), (3, 23, 220)] {
        add(
            &format!("Heading{i}"),
            &format!("heading {i}"),
            &format!(r#"<w:keepNext/><w:keepLines/><w:spacing w:before="{before}" w:after="100"/><w:outlineLvl w:val="{}"/>"#, i - 1),
            &format!(r#"<w:b/><w:color w:val="0F5C75"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/>"#),
        );
    }
    add("Caption", "caption", r#"<w:spacing w:before="60" w:after="240"/><w:jc w:val="center"/>"#, r#"<w:sz w:val="19"/><w:szCs w:val="19"/>"#);
    add("TableCaption", "Table Caption", r#"<w:keepNext/><w:spacing w:before="200" w:after="80"/><w:jc w:val="center"/>"#, r#"<w:sz w:val="19"/><w:szCs w:val="19"/>"#);
    add("Figure", "Figure", r#"<w:keepNext/><w:spacing w:before="160" w:after="0" w:line="240" w:lineRule="auto"/><w:jc w:val="center"/>"#, "");
    add("Meta", "Meta", r#"<w:spacing w:after="80"/>"#, r#"<w:color w:val="6B7280"/><w:sz w:val="17"/><w:szCs w:val="17"/>"#);
    add("TableText", "Table Text", r#"<w:spacing w:before="20" w:after="20" w:line="240" w:lineRule="auto"/>"#, r#"<w:sz w:val="18"/><w:szCs w:val="18"/>"#);
    add("ListBullet", "List Bullet", r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:spacing w:after="60"/><w:contextualSpacing/>"#, "");
    add("Header", "header", r#"<w:spacing w:after="0"/><w:jc w:val="center"/>"#, r#"<w:color w:val="6B7280"/><w:sz w:val="18"/><w:szCs w:val="18"/>"#);
    add("Footer", "footer", r#"<w:spacing w:after="0"/><w:jc w:val="center"/>"#, r#"<w:color w:val="6B7280"/><w:sz w:val="18"/><w:szCs w:val="18"/>"#);
    let edge = |n: &str, size: u8, color: &str| format!(r#"<w:{n} w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/>"#);
    let _ = write!(
        o,
        r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="60" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="60" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:customStyle="1" w:styleId="StatTable"><w:name w:val="StatAxis Table"/><w:basedOn w:val="TableNormal"/><w:tblPr><w:tblBorders>{}{}{}</w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders>{}</w:tcBorders><w:shd w:val="clear" w:color="auto" w:fill="F5F6F8"/></w:tcPr></w:tblStylePr></w:style></w:styles>"#,
        edge("top", 8, "4B5563"),
        edge("bottom", 8, "4B5563"),
        edge("insideH", 4, "DDE1E7"),
        edge("bottom", 6, "4B5563"),
    );
    o
}

fn pack(d: &Document, w: Writer) -> Result<Vec<u8>> {
    let l = &d.layout;
    let has_header = !l.header.trim().is_empty();
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let package = "http://schemas.openxmlformats.org/package/2006";
    let word = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut types = format!(
        r#"{XML}<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="{word}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{word}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{word}.numbering+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#
    );
    let mut links = format!(r#"{XML}<Relationships xmlns="{package}/relationships"><Relationship Id="rIdStyles" Type="{office}/styles" Target="styles.xml"/><Relationship Id="rIdNumbering" Type="{office}/numbering" Target="numbering.xml"/>"#);
    let mut section = String::new();
    for (on, kind) in [(has_header, "header"), (l.page_numbers, "footer")] {
        if on {
            let _ = write!(types, r#"<Override PartName="/word/{kind}1.xml" ContentType="{word}.{kind}+xml"/>"#);
            let _ = write!(links, r#"<Relationship Id="rId{kind}" Type="{office}/{kind}" Target="{kind}1.xml"/>"#);
            let _ = write!(section, r#"<w:{kind}Reference w:type="default" r:id="rId{kind}"/>"#);
        }
    }
    for (i, (name, _)) in w.media.iter().enumerate() {
        let _ = write!(links, r#"<Relationship Id="rIdImage{}" Type="{office}/image" Target="media/{name}"/>"#, i + 1);
    }
    types.push_str("</Types>");
    links.push_str("</Relationships>");
    // The cover has neither header nor number.
    let first = if l.cover { "<w:titlePg/>" } else { "" };
    let document = format!(
        r#"{XML}<w:document {NS}><w:body>{}<w:sectPr>{section}<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1418" w:right="1418" w:bottom="1418" w:left="1418" w:header="709" w:footer="709" w:gutter="0"/>{first}</w:sectPr></w:body></w:document>"#,
        w.body
    );
    let header = format!(r#"{XML}<w:hdr {NS}><w:p><w:pPr><w:pStyle w:val="Header"/><w:pBdr><w:bottom w:val="single" w:sz="4" w:space="4" w:color="DDE1E7"/></w:pBdr></w:pPr>{}</w:p></w:hdr>"#, run(l.header.trim()));
    let footer = format!(
        r#"{XML}<w:ftr {NS}><w:p><w:pPr><w:pStyle w:val="Footer"/></w:pPr><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#
    );
    let numbering = format!(
        r#"{XML}<w:numbering {NS}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="425" w:hanging="283"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let authors = l.authors.lines().map(str::trim).filter(|a| !a.is_empty()).collect::<Vec<_>>().join("; ");
    let stamp = date_time(d.generated_at);
    let stamp = format!("{}T{}:00Z", &stamp[..10], &stamp[11..16]);
    let core = format!(
        r#"{XML}<cp:coreProperties xmlns:cp="{package}/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dcterms:created xsi:type="dcterms:W3CDTF">{stamp}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{stamp}</dcterms:modified></cp:coreProperties>"#,
        xml(&d.title),
        xml(&authors)
    );
    let app = format!(r#"{XML}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>StatAxis</Application></Properties>"#);
    let root = format!(
        r#"{XML}<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="{package}/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="{office}/extended-properties" Target="docProps/app.xml"/></Relationships>"#
    );
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), types.into_bytes()),
        ("_rels/.rels".into(), root.into_bytes()),
        ("docProps/core.xml".into(), core.into_bytes()),
        ("docProps/app.xml".into(), app.into_bytes()),
        ("word/document.xml".into(), document.into_bytes()),
        ("word/_rels/document.xml.rels".into(), links.into_bytes()),
        ("word/styles.xml".into(), styles(d.lang).into_bytes()),
        ("word/numbering.xml".into(), numbering.into_bytes()),
    ];
    if has_header {
        files.push(("word/header1.xml".into(), header.into_bytes()));
    }
    if l.page_numbers {
        files.push(("word/footer1.xml".into(), footer.into_bytes()));
    }
    files.extend(w.media.into_iter().map(|(n, b)| (format!("word/media/{n}"), b)));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let fail = |e: String| StatError::Internal(tf!("no se pudo crear el documento de Word: {}", e));
    for (name, bytes) in files {
        zip.start_file(name, SimpleFileOptions::default()).map_err(|e| fail(e.to_string()))?;
        zip.write_all(&bytes).map_err(|e| fail(e.to_string()))?;
    }
    Ok(zip.finish().map_err(|e| fail(e.to_string()))?.into_inner())
}
