//! PDF -> Word that you can actually edit. LibreOffice's PDF import turns
//! every line into a floating text box; this rebuilds the document instead:
//! - text comes from PDFium with exact positions, sizes and weights;
//! - words -> lines -> paragraphs (headings keep their size, centred lines stay centred);
//! - ruled tables are rebuilt from their border lines, merged cells included,
//!   and a table that continues on the next page stays one table;
//! - page size and orientation follow the PDF.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use docx_rs::{
    AlignmentType, BreakType, Docx, PageMargin, PageOrientationType, Paragraph, Run, RunFonts,
    Shading, Table, TableCell, TableCellMargins, TableRow, VMergeType, WidthType,
};
use pdfium_render::prelude::*;

use super::{output::Output, pdf};

/// Snap distance for lines and positions, in points.
const SNAP: f32 = 3.0;
/// Twips per point.
const TW: f32 = 20.0;

#[derive(Debug, Clone)]
struct Word {
    x0: f32,
    x1: f32,
    y0: f32, // top, measured down from the page top
    y1: f32,
    text: String,
    size: f32,
    bold: bool,
    /// Text colour as RRGGBB.
    color: String,
    font: String,
}

#[derive(Debug, Clone, Copy)]
struct Seg {
    /// Horizontal: y = a, from b0 to b1 (x). Vertical: x = a, from b0 to b1 (y).
    a: f32,
    b0: f32,
    b1: f32,
}

#[derive(Debug)]
struct Grid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    /// Cells as (row, col, row span, col span, text runs).
    cells: Vec<CellOut>,
}

#[derive(Debug)]
struct CellOut {
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
    lines: Vec<Vec<Word>>,
    shading: Option<String>,
    centred: bool,
}

enum Block {
    Para {
        lines: Vec<Vec<Word>>,
        centred: bool,
    },
    Table(Grid),
    PageBreak,
}

pub fn convert(input: &Path, out: &Output) -> Result<()> {
    let (blocks, page_w, page_h) = read_blocks(input)?;
    write_docx(&blocks, page_w, page_h, out)
}

/// PDF -> Markdown, HTML or plain text with real paragraphs, headings and
/// tables (the same layout engine as PDF -> Word).
pub fn to_text(input: &Path, format: &str, out: &Output) -> Result<()> {
    let (blocks, _, _) = read_blocks(input)?;
    let title = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = match format {
        "md" => markdown(&blocks),
        "html" => html(&blocks, &title),
        _ => plain(&blocks),
    };
    std::fs::write(out.path(), text)?;
    Ok(())
}

/// Every page laid out into blocks; returns them with the first page's size.
fn read_blocks(input: &Path) -> Result<(Vec<Block>, f32, f32)> {
    let doc = pdf::open(input)?;
    let pages = doc.pages();
    if pages.is_empty() {
        bail!("this PDF has no pages");
    }
    let first = pages.get(0).map_err(|e| anyhow!("{e}"))?;
    let (page_w, page_h) = (first.width().value, first.height().value);

    let mut blocks: Vec<Block> = Vec::new();
    let mut any_text = false;
    for (i, page) in pages.iter().enumerate() {
        let mut words = page_words(&page)?;
        let (mut h, mut v, fills) = page_rules(&page);
        if words.is_empty() {
            // A scanned page: OCR the text and find the table lines in the pixels.
            if let Ok((w, sh, sv)) = ocr_page(&page) {
                words = w;
                h.extend(sh);
                v.extend(sv);
            }
        }
        any_text |= !words.is_empty();
        let mut page_blocks = layout(words, &h, &v, &fills, page.width().value);
        if i > 0 {
            // A table that simply continues from the previous page stays one table.
            let continues = matches!(
                (blocks.last(), page_blocks.first()),
                (Some(Block::Table(a)), Some(Block::Table(b))) if same_columns(&a.xs, &b.xs)
            );
            if continues {
                if let (Some(Block::Table(prev)), Block::Table(next)) =
                    (blocks.last_mut(), page_blocks.remove(0))
                {
                    append_rows(prev, next);
                }
            } else {
                blocks.push(Block::PageBreak);
            }
        }
        blocks.extend(page_blocks);
    }
    if !any_text {
        bail!(if cfg!(target_os = "macos") {
            "no readable text found in this PDF"
        } else {
            "this PDF is a scan; reading scanned text needs macOS for now"
        });
    }
    Ok((blocks, page_w, page_h))
}

// ---------------------------------------------------------------- spreadsheets

/// PDF tables -> Excel: one sheet per table with merged cells, colours, bold
/// and the PDF's own column widths and row heights. Text-only PDFs become a
/// one-column sheet of paragraphs.
pub fn to_xlsx(input: &Path, out: &Output) -> Result<()> {
    use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};

    let (blocks, _, _) = read_blocks(input)?;
    let mut wb = Workbook::new();
    let tables: Vec<&Grid> = blocks
        .iter()
        .filter_map(|b| {
            if let Block::Table(g) = b {
                Some(g)
            } else {
                None
            }
        })
        .collect();

    if tables.is_empty() {
        let sheet = wb.add_worksheet();
        sheet.set_column_width(0, 100)?;
        let wrap = Format::new().set_text_wrap();
        let mut row = 0;
        for b in &blocks {
            if let Block::Para { lines, .. } = b {
                sheet.write_string_with_format(row, 0, para_text(lines), &wrap)?;
                row += 1;
            }
        }
    }

    for (i, g) in tables.iter().enumerate() {
        let sheet = wb.add_worksheet();
        let _ = sheet.set_name(format!("Table {}", i + 1));
        for (c, w) in g.xs.windows(2).enumerate() {
            // Excel width units are roughly one character of 5.3 pt.
            sheet.set_column_width(c as u16, f64::from((w[1] - w[0]) / 5.3).max(2.0))?;
        }
        for (r, h) in g.ys.windows(2).enumerate() {
            sheet.set_row_height(r as u32, f64::from((h[1] - h[0]).max(12.0)))?;
        }
        for c in &g.cells {
            let words: Vec<&Word> = c.lines.iter().flatten().collect();
            let text = c
                .lines
                .iter()
                .map(|l| line_text(l))
                .collect::<Vec<_>>()
                .join(" ");
            let mut fmt = Format::new()
                .set_text_wrap()
                .set_border(FormatBorder::Thin)
                .set_align(FormatAlign::Top)
                .set_font_name(words.first().map_or("Calibri", |w| w.font.as_str()))
                .set_font_size(
                    words
                        .first()
                        .map_or(10.0, |w| f64::from(w.size.clamp(6.0, 36.0))),
                );
            if !words.is_empty() && words.iter().all(|w| w.bold) {
                fmt = fmt.set_bold();
            }
            if let Some(w) = words.first().filter(|w| w.color != "000000")
                && let Ok(rgb) = u32::from_str_radix(&w.color, 16)
            {
                fmt = fmt.set_font_color(rgb);
            }
            if let Some(rgb) = c
                .shading
                .as_deref()
                .and_then(|f| u32::from_str_radix(f, 16).ok())
            {
                fmt = fmt.set_background_color(rgb);
            }
            if c.centred {
                fmt = fmt.set_align(FormatAlign::Center);
            }
            let (r0, c0) = (c.row as u32, c.col as u16);
            let (r1, c1) = (r0 + c.rows as u32 - 1, c0 + c.cols as u16 - 1);
            if r0 != r1 || c0 != c1 {
                sheet.merge_range(r0, c0, r1, c1, &text, &fmt)?;
            } else if let super::data::Cell::Int(n) = super::data::Cell::infer(&text) {
                sheet.write_number_with_format(r0, c0, n as f64, &fmt)?;
            } else if let super::data::Cell::Float(n) = super::data::Cell::infer(&text) {
                sheet.write_number_with_format(r0, c0, n, &fmt)?;
            } else {
                sheet.write_string_with_format(r0, c0, &text, &fmt)?;
            }
        }
    }
    wb.save(out.path())
        .map_err(|e| anyhow!("could not write the Excel file ({e})"))?;
    Ok(())
}

/// PDF tables -> CSV, one file per table (title rows dropped, header kept).
pub fn to_csv(input: &Path) -> Result<Vec<std::path::PathBuf>> {
    use super::data::{Cell, Table};
    let (blocks, _, _) = read_blocks(input)?;
    let tables: Vec<&Grid> = blocks
        .iter()
        .filter_map(|b| {
            if let Block::Table(g) = b {
                Some(g)
            } else {
                None
            }
        })
        .collect();
    if tables.is_empty() {
        bail!("no tables found in this PDF");
    }
    let mut outputs = Vec::new();
    for (i, g) in tables.iter().enumerate() {
        let m = matrix(g);
        let body = &m[title_rows(g)..];
        let Some((head, rows)) = body.split_first() else {
            continue;
        };
        let table = Table {
            columns: head.clone(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| Cell::infer(c)).collect())
                .collect(),
        };
        let suffix = if tables.len() == 1 {
            "_converted".to_string()
        } else {
            format!("_table{}", i + 1)
        };
        let out = super::output::reserve(input, None, &suffix, "csv")?;
        super::data::write(&table, "csv", "table", &out)?;
        outputs.push(out.keep());
    }
    Ok(outputs)
}

// ---------------------------------------------------------------- text outputs

fn line_text(line: &[Word]) -> String {
    line.iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn para_text(lines: &[Vec<Word>]) -> String {
    // Re-join words hyphenated across lines ("Re-" + "registration").
    let mut out = String::new();
    for l in lines {
        let t = line_text(l);
        if out.ends_with('-') {
            out.push_str(&t);
        } else {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&t);
        }
    }
    out
}

/// Heading level from size relative to body text: 1, 2, 3 or 0 for body.
fn heading_level(lines: &[Vec<Word>], body: f32) -> usize {
    let size = lines.iter().map(|l| avg_size(l)).fold(0.0, f32::max);
    let bold = lines.iter().flatten().all(|w| w.bold);
    let short = para_text(lines).len() < 120;
    if !short {
        0
    } else if size > body * 1.8 {
        1
    } else if size > body * 1.35 {
        2
    } else if size > body * 1.1 && bold {
        3
    } else {
        0
    }
}

/// A table as a row x column matrix; merged cells keep their text in the first slot.
fn matrix(g: &Grid) -> Vec<Vec<String>> {
    let (rows, cols) = (g.ys.len() - 1, g.xs.len() - 1);
    let mut m = vec![vec![String::new(); cols]; rows];
    for c in &g.cells {
        m[c.row][c.col] = c
            .lines
            .iter()
            .map(|l| line_text(l))
            .collect::<Vec<_>>()
            .join(" ");
    }
    m
}

/// How many leading rows are a single cell spanning every column.
fn title_rows(g: &Grid) -> usize {
    let cols = g.xs.len() - 1;
    let rows = g.ys.len() - 1;
    (0..rows)
        .take_while(|&r| {
            g.cells
                .iter()
                .any(|c| c.row == r && c.col == 0 && c.cols == cols && c.rows == 1)
        })
        .count()
        .min(rows.saturating_sub(1))
}

fn markdown(blocks: &[Block]) -> String {
    let body = body_size(blocks);
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Para { lines, .. } => {
                let level = heading_level(lines, body);
                let text = para_text(lines);
                if level > 0 {
                    out.push_str(&format!("{} {}\n\n", "#".repeat(level), text));
                } else if lines.iter().flatten().all(|w| w.bold) {
                    out.push_str(&format!("**{text}**\n\n"));
                } else {
                    out.push_str(&format!("{text}\n\n"));
                }
            }
            Block::Table(g) => {
                // Title rows spanning the full width read better as headings.
                let titles = title_rows(g);
                let m = matrix(g);
                for row in &m[..titles] {
                    out.push_str(&format!("### {}\n\n", row[0]));
                }
                let cell = |s: &str| s.replace('|', "\\|");
                for (i, row) in m[titles..].iter().enumerate() {
                    out.push_str(&format!(
                        "| {} |\n",
                        row.iter().map(|c| cell(c)).collect::<Vec<_>>().join(" | ")
                    ));
                    if i == 0 {
                        out.push_str(&format!("|{}|\n", vec![" --- "; row.len()].join("|")));
                    }
                }
                out.push('\n');
            }
            Block::PageBreak => out.push_str("---\n\n"),
        }
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn html(blocks: &[Block], title: &str) -> String {
    let body = body_size(blocks);
    let mut out = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title><style>\
body{{font:15px/1.5 -apple-system,Segoe UI,Calibri,sans-serif;max-width:1100px;margin:32px auto;padding:0 20px}}\
table{{border-collapse:collapse;margin:12px 0}}td{{border:1px solid #ccc;padding:4px 6px;vertical-align:top}}\
hr{{border:0;border-top:1px dashed #ccc;margin:28px 0}}</style></head><body>\n",
        esc(title)
    );
    for b in blocks {
        match b {
            Block::Para { lines, centred } => {
                let level = heading_level(lines, body);
                let style = if *centred {
                    " style=\"text-align:center\""
                } else {
                    ""
                };
                let inner: String = lines
                    .iter()
                    .flatten()
                    .map(|w| {
                        let t = esc(&w.text);
                        let t = if w.color != "000000" {
                            format!("<span style=\"color:#{}\">{t}</span>", w.color)
                        } else {
                            t
                        };
                        if w.bold && level == 0 {
                            format!("<strong>{t}</strong>")
                        } else {
                            t
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let tag = if level > 0 {
                    format!("h{level}")
                } else {
                    "p".into()
                };
                out.push_str(&format!("<{tag}{style}>{inner}</{tag}>\n"));
            }
            Block::Table(g) => {
                out.push_str("<table>\n");
                for r in 0..g.ys.len() - 1 {
                    out.push_str("<tr>");
                    for c in g.cells.iter().filter(|c| c.row == r) {
                        let mut attrs = String::new();
                        if c.cols > 1 {
                            attrs.push_str(&format!(" colspan=\"{}\"", c.cols));
                        }
                        if c.rows > 1 {
                            attrs.push_str(&format!(" rowspan=\"{}\"", c.rows));
                        }
                        let mut style = String::new();
                        if let Some(f) = &c.shading {
                            style.push_str(&format!("background:#{f};"));
                        }
                        if c.centred {
                            style.push_str("text-align:center;");
                        }
                        if !style.is_empty() {
                            attrs.push_str(&format!(" style=\"{style}\""));
                        }
                        let text: String = c
                            .lines
                            .iter()
                            .flatten()
                            .map(|w| {
                                let t = esc(&w.text);
                                let t = if w.color != "000000" {
                                    format!("<span style=\"color:#{}\">{t}</span>", w.color)
                                } else {
                                    t
                                };
                                if w.bold {
                                    format!("<strong>{t}</strong>")
                                } else {
                                    t
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        out.push_str(&format!("<td{attrs}>{text}</td>"));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            Block::PageBreak => out.push_str("<hr>\n"),
        }
    }
    out.push_str("</body></html>\n");
    out
}

fn plain(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Para { lines, .. } => out.push_str(&format!("{}\n\n", para_text(lines))),
            Block::Table(g) => {
                let titles = title_rows(g);
                for (i, row) in matrix(g).into_iter().enumerate() {
                    if i < titles {
                        out.push_str(&format!("{}\n", row[0]));
                        continue;
                    }
                    out.push_str(&row.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::PageBreak => out.push_str("\u{c}\n"),
        }
    }
    out
}

// ---------------------------------------------------------------- reading

/// A scanned page: OCR (macOS: Apple Vision) for the words, and table
/// border lines found in the pixels, so scanned tables come back as tables.
#[cfg(target_os = "macos")]
fn ocr_page(page: &PdfPage) -> Result<(Vec<Word>, Vec<Seg>, Vec<Seg>)> {
    let (pw, ph) = (page.width().value, page.height().value);
    // ~300 DPI is where OCR accuracy stops improving.
    let cfg = PdfRenderConfig::new()
        .scale_page_by_factor(300.0 / 72.0)
        .set_maximum_width(5000)
        .set_maximum_height(5000);
    let image = page
        .render_with_config(&cfg)
        .and_then(|b| b.as_image())
        .map_err(|e| anyhow!("could not render the page ({e})"))?;
    let lines = crate::platform::vision::recognize_text(&image)?;

    // One body size for the page; only clearly taller lines count as headings.
    let mut heights: Vec<f32> = lines.iter().map(|l| (l.y1 - l.y0) as f32 * ph).collect();
    heights.sort_by(f32::total_cmp);
    let median = heights.get(heights.len() / 2).copied().unwrap_or(12.0);
    let words = lines
        .into_iter()
        .filter(|l| !l.text.trim().is_empty())
        .map(|l| {
            let (y0, y1) = (l.y0 as f32 * ph, l.y1 as f32 * ph);
            let h = y1 - y0;
            let size = if h > median * 1.5 {
                h * 0.8
            } else {
                median * 0.8
            };
            Word {
                x0: l.x0 as f32 * pw,
                x1: l.x1 as f32 * pw,
                y0,
                y1,
                text: l.text.trim().to_string(),
                size: size.clamp(6.0, 72.0),
                bold: false,
                color: "000000".into(),
                font: "Calibri".into(),
            }
        })
        .collect();
    let (h, v) = image_rules(
        &image.to_luma8(),
        pw / image.width() as f32,
        ph / image.height() as f32,
    );
    Ok((words, h, v))
}

#[cfg(not(target_os = "macos"))]
fn ocr_page(_page: &PdfPage) -> Result<(Vec<Word>, Vec<Seg>, Vec<Seg>)> {
    Ok((Vec::new(), Vec::new(), Vec::new()))
}

/// Long dark straight runs in a scan are table borders. `sx`/`sy` convert
/// pixels to points. (Used by OCR, which is macOS-only for now.)
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn image_rules(gray: &image::GrayImage, sx: f32, sy: f32) -> (Vec<Seg>, Vec<Seg>) {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    let dark = |x: usize, y: usize| gray.get_pixel(x as u32, y as u32)[0] < 140;
    // A border is at least 6% of the page long; text strokes never are.
    let (min_h, min_v) = (w * 6 / 100, h * 4 / 100);
    let mut hs: Vec<Seg> = Vec::new();
    for y in 0..h {
        let mut run = 0usize;
        for x in 0..=w {
            if x < w && dark(x, y) {
                run += 1;
            } else {
                if run >= min_h {
                    hs.push(Seg {
                        a: y as f32 * sy,
                        b0: (x - run) as f32 * sx,
                        b1: x as f32 * sx,
                    });
                }
                run = 0;
            }
        }
    }
    let mut vs: Vec<Seg> = Vec::new();
    for x in 0..w {
        let mut run = 0usize;
        for y in 0..=h {
            if y < h && dark(x, y) {
                run += 1;
            } else {
                if run >= min_v {
                    vs.push(Seg {
                        a: x as f32 * sx,
                        b0: (y - run) as f32 * sy,
                        b1: y as f32 * sy,
                    });
                }
                run = 0;
            }
        }
    }
    (merge_thick(hs), merge_thick(vs))
}

/// A 3-pixel-thick line shows up as 3 neighbouring runs; keep one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn merge_thick(mut segs: Vec<Seg>) -> Vec<Seg> {
    segs.sort_by(|a, b| a.a.total_cmp(&b.a).then(a.b0.total_cmp(&b.b0)));
    let mut out: Vec<Seg> = Vec::new();
    for s in segs {
        if let Some(last) = out
            .iter_mut()
            .rev()
            .take(8)
            .find(|l| (s.a - l.a).abs() < 2.0 && s.b0 < l.b1 && s.b1 > l.b0)
        {
            last.b0 = last.b0.min(s.b0);
            last.b1 = last.b1.max(s.b1);
        } else {
            out.push(s);
        }
    }
    out
}

fn page_words(page: &PdfPage) -> Result<Vec<Word>> {
    let height = page.height().value;
    let text = page
        .text()
        .map_err(|e| anyhow!("could not read the text ({e})"))?;
    let mut words: Vec<Word> = Vec::new();
    let mut cur: Option<Word> = None;
    for ch in text.chars().iter() {
        let Some(c) = ch.unicode_char() else { continue };
        // PDFium marks a soft hyphen at a line break with U+0002; other
        // control characters are invalid in Word's XML.
        let c = if c == '\u{2}' { '-' } else { c };
        if c.is_control() && !c.is_whitespace() {
            continue;
        }
        let Ok(r) = ch.loose_bounds() else { continue };
        let size = ch.scaled_font_size().value.max(1.0);
        let (x0, x1) = (r.left().value, r.right().value);
        let (y0, y1) = (height - r.top().value, height - r.bottom().value);
        if c.is_whitespace() || c == '\u{0}' {
            if let Some(w) = cur.take() {
                words.push(w);
            }
            continue;
        }
        let color = ch
            .fill_color()
            .map(|c| format!("{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue()))
            .unwrap_or_else(|_| "000000".into());
        let font = family(&ch.font_name());
        let bold = ch.font_weight().is_some_and(|w| {
            matches!(
                w,
                PdfFontWeight::Weight600
                    | PdfFontWeight::Weight700Bold
                    | PdfFontWeight::Weight800
                    | PdfFontWeight::Weight900
            )
        }) || ch.font_name().to_ascii_lowercase().contains("bold");
        match &mut cur {
            Some(w)
                if (-size..size * 0.3).contains(&(x0 - w.x1))
                    && (y0 - w.y0).abs() < size * 0.5
                    && w.bold == bold
                    && w.color == color =>
            {
                w.text.push(c);
                w.x1 = w.x1.max(x1);
                w.y0 = w.y0.min(y0);
                w.y1 = w.y1.max(y1);
            }
            _ => {
                if let Some(w) = cur.take() {
                    words.push(w);
                }
                cur = Some(Word {
                    x0,
                    x1,
                    y0,
                    y1,
                    text: c.to_string(),
                    size,
                    bold,
                    color,
                    font,
                });
            }
        }
    }
    if let Some(w) = cur {
        words.push(w);
    }
    Ok(words)
}

/// "ABCDEF+Calibri-Bold" -> "Calibri"; PostScript names -> Word names.
fn family(name: &str) -> String {
    let n = name.split_once('+').map_or(name, |(_, b)| b);
    let n = n.split(['-', ',']).next().unwrap_or(n);
    let n = n.trim_end_matches("MT").trim_end_matches("PS");
    match n {
        "TimesNewRoman" | "TimesNewRomanPS" | "Times" => "Times New Roman".into(),
        "CourierNew" => "Courier New".into(),
        "ArialNarrow" => "Arial Narrow".into(),
        "SegoeUI" => "Segoe UI".into(),
        "" => "Calibri".into(),
        other => other.into(),
    }
}

/// Filled shapes (cell backgrounds) as (left, top, right, bottom, RRGGBB).
type Fill = (f32, f32, f32, f32, String);

/// Border lines: thin paths become lines; stroked rectangles give four edges.
fn page_rules(page: &PdfPage) -> (Vec<Seg>, Vec<Seg>, Vec<Fill>) {
    let height = page.height().value;
    let (mut h, mut v, mut fills) = (Vec::new(), Vec::new(), Vec::new());
    for obj in page.objects().iter() {
        let Some(path) = obj.as_path_object() else {
            continue;
        };
        let Ok(q) = obj.bounds() else { continue };
        let (l, r) = (q.left().value, q.right().value);
        let (t, b) = (height - q.top().value, height - q.bottom().value);
        let (w, ht) = (r - l, b - t);
        let filled = path.fill_mode().is_ok_and(|m| m != PdfPathFillMode::None);
        if filled
            && w > 4.0
            && ht > 4.0
            && let Ok(c) = obj.fill_color()
            && !(c.red() > 245 && c.green() > 245 && c.blue() > 245)
        {
            fills.push((
                l,
                t,
                r,
                b,
                format!("{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue()),
            ));
        }
        if ht <= 2.5 && w > 4.0 {
            h.push(Seg {
                a: (t + b) / 2.0,
                b0: l,
                b1: r,
            });
        } else if w <= 2.5 && ht > 4.0 {
            v.push(Seg {
                a: (l + r) / 2.0,
                b0: t,
                b1: b,
            });
        } else if w > 4.0 && ht > 4.0 && path.is_stroked().unwrap_or(false) {
            h.push(Seg { a: t, b0: l, b1: r });
            h.push(Seg { a: b, b0: l, b1: r });
            v.push(Seg { a: l, b0: t, b1: b });
            v.push(Seg { a: r, b0: t, b1: b });
        }
    }
    (h, v, fills)
}

// ---------------------------------------------------------------- layout

fn layout(mut words: Vec<Word>, h: &[Seg], v: &[Seg], fills: &[Fill], page_w: f32) -> Vec<Block> {
    let mut blocks: Vec<(f32, Block)> = Vec::new();

    for (top, grid_lines) in tables(h, v) {
        let (gh, gv) = grid_lines;
        let mut grid = build_grid(&gh, &gv);
        if grid.cells.is_empty() {
            continue;
        }
        let (x0, x1) = (grid.xs[0], *grid.xs.last().unwrap());
        let (y0, y1) = (grid.ys[0], *grid.ys.last().unwrap());
        let (inside, rest): (Vec<Word>, Vec<Word>) = words.into_iter().partition(|w| {
            let (cx, cy) = ((w.x0 + w.x1) / 2.0, (w.y0 + w.y1) / 2.0);
            cx > x0 && cx < x1 && cy > y0 && cy < y1
        });
        words = rest;
        for w in inside {
            let (cx, cy) = ((w.x0 + w.x1) / 2.0, (w.y0 + w.y1) / 2.0);
            if let Some(cell) = grid.cells.iter_mut().find(|c| {
                cx >= grid.xs[c.col]
                    && cx <= grid.xs[c.col + c.cols]
                    && cy >= grid.ys[c.row]
                    && cy <= grid.ys[c.row + c.rows]
            }) {
                cell.lines.push(vec![w]);
            }
        }
        for cell in &mut grid.cells {
            let ws: Vec<Word> = cell.lines.drain(..).flatten().collect();
            cell.lines = lines(ws);
            let (cx0, cx1) = (grid.xs[cell.col], grid.xs[cell.col + cell.cols]);
            let (cy0, cy1) = (grid.ys[cell.row], grid.ys[cell.row + cell.rows]);
            let (mx, my) = ((cx0 + cx1) / 2.0, (cy0 + cy1) / 2.0);
            // Smallest fill under the cell's centre is its background.
            cell.shading = fills
                .iter()
                .filter(|f| f.0 <= mx && mx <= f.2 && f.1 <= my && my <= f.3)
                .min_by(|a, b| ((a.2 - a.0) * (a.3 - a.1)).total_cmp(&((b.2 - b.0) * (b.3 - b.1))))
                .map(|f| f.4.clone());
            cell.centred = !cell.lines.is_empty()
                && cell.lines.iter().all(|l| {
                    let (a, b) = (l[0].x0, l.last().unwrap().x1);
                    ((a + b) / 2.0 - mx).abs() < 4.0 && (a - cx0) > 6.0
                });
        }
        blocks.push((top, Block::Table(grid)));
    }

    // Free text -> lines -> paragraphs.
    let all_lines = lines(words);
    let mut para: Vec<Vec<Word>> = Vec::new();
    let flush = |para: &mut Vec<Vec<Word>>, blocks: &mut Vec<(f32, Block)>| {
        if para.is_empty() {
            return;
        }
        let top = para[0][0].y0;
        let centred = para.iter().all(|l| {
            let (a, b) = (l[0].x0, l.last().unwrap().x1);
            ((a + b) / 2.0 - page_w / 2.0).abs() < page_w * 0.05 && b - a < page_w * 0.7
        });
        blocks.push((
            top,
            Block::Para {
                lines: std::mem::take(para),
                centred,
            },
        ));
    };
    for line in all_lines {
        if let Some(prev) = para.last() {
            let (ps, ls) = (avg_size(prev), avg_size(&line));
            let gap = line[0].y0 - prev[0].y1;
            let same_style = (ps - ls).abs() < 1.0 && prev[0].bold == line[0].bold;
            if gap > ls * 0.8 || !same_style {
                flush(&mut para, &mut blocks);
            }
        }
        para.push(line);
    }
    flush(&mut para, &mut blocks);

    blocks.sort_by(|a, b| a.0.total_cmp(&b.0));
    blocks.into_iter().map(|(_, b)| b).collect()
}

fn avg_size(line: &[Word]) -> f32 {
    line.iter().map(|w| w.size).sum::<f32>() / line.len().max(1) as f32
}

/// Group words into reading-order lines.
fn lines(mut words: Vec<Word>) -> Vec<Vec<Word>> {
    words.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut out: Vec<Vec<Word>> = Vec::new();
    for w in words {
        let mid = (w.y0 + w.y1) / 2.0;
        match out.last_mut() {
            Some(line)
                if {
                    let l = &line[0];
                    (mid - (l.y0 + l.y1) / 2.0).abs() < (l.y1 - l.y0).max(1.0) * 0.5
                } =>
            {
                line.push(w)
            }
            _ => out.push(vec![w]),
        }
    }
    for line in &mut out {
        line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
    out
}

/// Clusters of touching border lines that form a grid of at least 2x2 cells.
#[allow(clippy::type_complexity)]
fn tables(h: &[Seg], v: &[Seg]) -> Vec<(f32, (Vec<Seg>, Vec<Seg>))> {
    // Union-find over all segments; h and v touch when they cross or meet.
    let n = h.len() + v.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (i, hs) in h.iter().enumerate() {
        for (j, vs) in v.iter().enumerate() {
            let touch = vs.a >= hs.b0 - SNAP
                && vs.a <= hs.b1 + SNAP
                && hs.a >= vs.b0 - SNAP
                && hs.a <= vs.b1 + SNAP;
            if touch {
                let (a, b) = (find(&mut parent, i), find(&mut parent, h.len() + j));
                parent[a] = b;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, (Vec<Seg>, Vec<Seg>)> = Default::default();
    for (i, s) in h.iter().enumerate() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().0.push(*s);
    }
    for (j, s) in v.iter().enumerate() {
        let r = find(&mut parent, h.len() + j);
        groups.entry(r).or_default().1.push(*s);
    }
    groups
        .into_values()
        .filter(|(gh, gv)| {
            snap(gh.iter().map(|s| s.a)).len() >= 2 && snap(gv.iter().map(|s| s.a)).len() >= 2
        })
        .map(|(gh, gv)| (gh.iter().map(|s| s.a).fold(f32::MAX, f32::min), (gh, gv)))
        .collect()
}

fn snap(values: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut v: Vec<f32> = values.collect();
    v.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::new();
    for x in v {
        if out.last().is_none_or(|&l| x - l > SNAP) {
            out.push(x);
        }
    }
    out
}

fn covered(segs: &[Seg], a: f32, b: f32) -> bool {
    segs.iter()
        .any(|s| (s.a - a).abs() <= SNAP && s.b0 - SNAP <= b && b <= s.b1 + SNAP)
}

/// Grid lines -> cells, merging where a border is missing.
fn build_grid(h: &[Seg], v: &[Seg]) -> Grid {
    let xs = snap(v.iter().map(|s| s.a));
    let ys = snap(h.iter().map(|s| s.a));
    let (rows, cols) = (ys.len() - 1, xs.len() - 1);
    let mid_x = |c: usize| (xs[c] + xs[c + 1]) / 2.0;
    let mid_y = |r: usize| (ys[r] + ys[r + 1]) / 2.0;
    let mut taken = vec![vec![false; cols]; rows];
    let mut cells = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            if taken[r][c] {
                continue;
            }
            let mut cs = 1;
            while c + cs < cols && !covered(v, xs[c + cs], mid_y(r)) {
                cs += 1;
            }
            let mut rs = 1;
            while r + rs < rows && (c..c + cs).all(|k| !covered(h, ys[r + rs], mid_x(k))) {
                rs += 1;
            }
            for row in taken.iter_mut().skip(r).take(rs) {
                for t in row.iter_mut().skip(c).take(cs) {
                    *t = true;
                }
            }
            cells.push(CellOut {
                row: r,
                col: c,
                rows: rs,
                cols: cs,
                lines: Vec::new(),
                shading: None,
                centred: false,
            });
        }
    }
    Grid { xs, ys, cells }
}

fn same_columns(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= SNAP * 2.0)
}

fn append_rows(prev: &mut Grid, next: Grid) {
    let offset = prev.ys.len() - 1;
    let base = *prev.ys.last().unwrap();
    let shift = base - next.ys[0];
    prev.ys.extend(next.ys.iter().skip(1).map(|y| y + shift));
    for mut c in next.cells {
        c.row += offset;
        prev.cells.push(c);
    }
}

// ---------------------------------------------------------------- writing

fn runs(lines: &[Vec<Word>], body: f32) -> Paragraph {
    let mut p = Paragraph::new();
    let words: Vec<&Word> = lines.iter().flatten().collect();
    let mut i = 0;
    while i < words.len() {
        // One run per stretch of words with the same look.
        let w = words[i];
        let mut j = i + 1;
        while j < words.len()
            && words[j].bold == w.bold
            && words[j].color == w.color
            && words[j].font == w.font
            && (words[j].size - w.size).abs() < 0.6
        {
            j += 1;
        }
        let mut text = words[i..j]
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if j < words.len() {
            text.push(' ');
        }
        // Keep real heading sizes; normalise body text to one size.
        let half_points = if w.size > body * 1.2 {
            (w.size * 2.0).round()
        } else {
            (body * 2.0).round()
        };
        let mut run = Run::new()
            .add_text(text)
            .size(half_points.clamp(12.0, 96.0) as usize)
            .fonts(RunFonts::new().ascii(&w.font).hi_ansi(&w.font).cs(&w.font));
        if w.bold {
            run = run.bold();
        }
        if w.color != "000000" {
            run = run.color(&w.color);
        }
        p = p.add_run(run);
        i = j;
    }
    p
}

fn body_size(blocks: &[Block]) -> f32 {
    let mut sizes: Vec<f32> = Vec::new();
    for b in blocks {
        match b {
            Block::Para { lines, .. } => sizes.extend(lines.iter().map(|l| avg_size(l))),
            Block::Table(g) => sizes.extend(
                g.cells
                    .iter()
                    .flat_map(|c| c.lines.iter().map(|l| avg_size(l))),
            ),
            Block::PageBreak => {}
        }
    }
    sizes.sort_by(f32::total_cmp);
    sizes
        .get(sizes.len() / 2)
        .copied()
        .unwrap_or(11.0)
        .clamp(7.0, 14.0)
}

fn write_docx(blocks: &[Block], page_w: f32, page_h: f32, out: &Output) -> Result<()> {
    let landscape = page_w > page_h;
    // Margins follow the PDF's content edges, so tables keep their real width.
    let (mut left, mut right) = (f32::MAX, f32::MIN);
    for b in blocks {
        match b {
            Block::Table(g) => {
                left = left.min(g.xs[0]);
                right = right.max(*g.xs.last().unwrap());
            }
            Block::Para { lines, .. } => {
                for l in lines {
                    left = left.min(l[0].x0);
                    right = right.max(l.last().unwrap().x1);
                }
            }
            Block::PageBreak => {}
        }
    }
    let margin = if left < right {
        left.min(page_w - right).clamp(14.0, 72.0) - 2.0
    } else {
        36.0
    };
    let mut docx = Docx::new()
        .page_size((page_w * TW) as u32, (page_h * TW) as u32)
        .page_margin(
            PageMargin::new()
                .top((margin * TW) as i32)
                .bottom((margin * TW) as i32)
                .left((margin * TW) as i32)
                .right((margin * TW) as i32),
        );
    if landscape {
        docx = docx.page_orient(PageOrientationType::Landscape);
    }
    let body = body_size(blocks);
    let usable = (page_w - 2.0 * margin) * TW;

    for block in blocks {
        match block {
            Block::PageBreak => {
                docx = docx
                    .add_paragraph(Paragraph::new().add_run(Run::new().add_break(BreakType::Page)));
            }
            Block::Para { lines, centred } => {
                let mut p = runs(lines, body);
                if *centred {
                    p = p.align(AlignmentType::Center);
                }
                docx = docx.add_paragraph(p);
            }
            Block::Table(g) => docx = docx.add_table(table(g, body, usable)),
        }
    }
    let file = out.create()?;
    docx.build()
        .pack(file)
        .map_err(|e| anyhow!("could not write the Word file ({e})"))?;
    Ok(())
}

fn table(g: &Grid, body: f32, usable: f32) -> Table {
    let total: f32 = g.xs.last().unwrap() - g.xs[0];
    // Scale columns to the printable width.
    let scale = (usable / (total * TW)).min(1.0) * TW;
    let widths: Vec<usize> =
        g.xs.windows(2)
            .map(|w| ((w[1] - w[0]) * scale) as usize)
            .collect();
    let rows_n = g.ys.len() - 1;
    let mut rows = Vec::with_capacity(rows_n);
    for r in 0..rows_n {
        let mut cells = Vec::new();
        let mut c = 0;
        while c < widths.len() {
            // The cell that starts here, or one spanning down from above.
            let own = g.cells.iter().find(|x| x.row == r && x.col == c);
            let above = g
                .cells
                .iter()
                .find(|x| x.col == c && x.row < r && x.row + x.rows > r);
            let (span, mut cell) = match (own, above) {
                (Some(x), _) => {
                    let mut p = if x.lines.is_empty() {
                        Paragraph::new()
                    } else {
                        runs(&x.lines, body)
                    };
                    if x.centred {
                        p = p.align(AlignmentType::Center);
                    }
                    let mut cell = TableCell::new().add_paragraph(p);
                    if x.rows > 1 {
                        cell = cell.vertical_merge(VMergeType::Restart);
                    }
                    if let Some(fill) = &x.shading {
                        cell = cell.shading(Shading::new().fill(fill));
                    }
                    (x.cols, cell)
                }
                (None, Some(x)) => (
                    x.cols,
                    TableCell::new()
                        .add_paragraph(Paragraph::new())
                        .vertical_merge(VMergeType::Continue),
                ),
                (None, None) => (1, TableCell::new().add_paragraph(Paragraph::new())),
            };
            let w: usize = widths[c..(c + span).min(widths.len())].iter().sum();
            if span > 1 {
                cell = cell.grid_span(span);
            }
            cells.push(cell.width(w, WidthType::Dxa));
            c += span;
        }
        rows.push(TableRow::new(cells));
    }
    // Tight cell padding (2 pt) like the PDF, so narrow columns don't wrap.
    Table::new(rows).set_grid(widths).margins(
        TableCellMargins::new()
            .margin_left(40, WidthType::Dxa)
            .margin_right(40, WidthType::Dxa),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(a: f32, b0: f32, b1: f32) -> Seg {
        Seg { a, b0, b1 }
    }

    #[test]
    fn finds_grid_and_merged_cells() {
        // 2x2 grid where the top row has no middle border -> one wide cell.
        let h = vec![
            seg(0.0, 0.0, 100.0),
            seg(20.0, 0.0, 100.0),
            seg(40.0, 0.0, 100.0),
        ];
        let v = vec![
            seg(0.0, 0.0, 40.0),
            seg(50.0, 20.0, 40.0),
            seg(100.0, 0.0, 40.0),
        ];
        let t = tables(&h, &v);
        assert_eq!(t.len(), 1);
        let g = build_grid(&t[0].1.0, &t[0].1.1);
        assert_eq!(family("ABCDEF+Calibri-Bold"), "Calibri");
        assert_eq!(family("TimesNewRomanPSMT"), "Times New Roman");
        assert_eq!((g.xs.len(), g.ys.len()), (3, 3));
        let top = g.cells.iter().find(|c| c.row == 0).unwrap();
        assert_eq!(top.cols, 2, "top row merged");
        assert_eq!(g.cells.len(), 3);
    }

    #[test]
    fn finds_border_lines_in_pixels() {
        // A 2x2 table drawn as 2-pixel lines on a white page.
        let mut g = image::GrayImage::from_pixel(400, 300, image::Luma([255]));
        for t in 0..2 {
            for x in 50..350 {
                for y in [50, 150, 250] {
                    g.put_pixel(x, y + t, image::Luma([0]));
                }
            }
            for y in 50..252 {
                for x in [50, 200, 349] {
                    g.put_pixel(x + t - 1, y, image::Luma([0]));
                }
            }
        }
        let (h, v) = image_rules(&g, 1.0, 1.0);
        assert_eq!(h.len(), 3, "{h:?}");
        assert_eq!(v.len(), 3, "{v:?}");
        let t = tables(&h, &v);
        let grid = build_grid(&t[0].1.0, &t[0].1.1);
        assert_eq!(grid.cells.len(), 4);
    }

    #[test]
    fn words_group_into_lines() {
        let w = |x: f32, y: f32, t: &str| Word {
            x0: x,
            x1: x + 20.0,
            y0: y,
            y1: y + 10.0,
            text: t.into(),
            size: 10.0,
            bold: false,
            color: "000000".into(),
            font: "Calibri".into(),
        };
        let l = lines(vec![
            w(50.0, 100.0, "b"),
            w(10.0, 101.0, "a"),
            w(10.0, 130.0, "c"),
        ]);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0][0].text, "a");
    }

    /// Point SPINVERT_PDF at a real PDF to check the result by hand.
    #[test]
    #[ignore = "needs a sample PDF"]
    fn converts_sample() {
        let Ok(src) = std::env::var("SPINVERT_PDF") else {
            return;
        };
        let src = std::path::PathBuf::from(src);
        let out = super::super::output::reserve(&src, Some(&std::env::temp_dir()), "_word", "docx")
            .unwrap();
        convert(&src, &out).unwrap();
        println!("wrote {}", out.keep().display());
        let x = super::super::output::reserve(&src, Some(&std::env::temp_dir()), "_sheet", "xlsx")
            .unwrap();
        to_xlsx(&src, &x).unwrap();
        println!("wrote {}", x.keep().display());
        for fmt in ["md", "html", "txt"] {
            let o = super::super::output::reserve(&src, Some(&std::env::temp_dir()), "_text", fmt)
                .unwrap();
            to_text(&src, fmt, &o).unwrap();
            println!("wrote {}", o.keep().display());
        }
    }
}
