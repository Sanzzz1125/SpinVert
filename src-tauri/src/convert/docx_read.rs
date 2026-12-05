//! Word (.docx) -> Markdown, HTML or text, read straight from the document
//! XML: headings (from the styles, in any language), bold/italic, links,
//! bullet and numbered lists with nesting, tables and images. Clean output,
//! unlike LibreOffice's HTML export, and no LibreOffice needed.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow};
use quick_xml::{Reader, XmlVersion, events::Event};

use super::{data::html_escape, output::Output};

#[derive(Debug, Clone, Default)]
struct Inline {
    text: String,
    bold: bool,
    italic: bool,
    link: Option<String>,
    /// Zip path of an embedded picture.
    image: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum ParaKind {
    Normal,
    Heading(usize),
    Item { ordered: bool, level: usize },
}

#[derive(Debug, Clone)]
struct Para {
    kind: ParaKind,
    inlines: Vec<Inline>,
}

#[derive(Debug)]
enum Block {
    Para(Para),
    Table(Vec<Vec<Vec<Para>>>),
}

struct Doc {
    blocks: Vec<Block>,
    /// Zip path -> bytes for every picture used.
    images: HashMap<String, Vec<u8>>,
}

pub fn convert(input: &Path, format: &str, out: &Output) -> Result<()> {
    let doc = read(input)?;
    let text = match format {
        "md" => markdown(&doc, out.path())?,
        "html" => html(&doc, &title(input)),
        _ => plain(&doc),
    };
    std::fs::write(out.path(), text)?;
    Ok(())
}

fn title(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- reading

fn read(input: &Path) -> Result<Doc> {
    let file = std::fs::File::open(input)?;
    let mut zip = zip::ZipArchive::new(file).context("not a valid Word document")?;
    let mut text = |name: &str| -> Option<String> {
        let bytes = super::temp::read_capped(zip.by_name(name).ok()?).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let body =
        text("word/document.xml").ok_or_else(|| anyhow!("this Word file has no document"))?;
    let rels = parse_rels(&text("word/_rels/document.xml.rels").unwrap_or_default());
    let headings = parse_styles(&text("word/styles.xml").unwrap_or_default());
    let numbering = parse_numbering(&text("word/numbering.xml").unwrap_or_default());
    let blocks = parse_body(&body, &rels, &headings, &numbering)?;

    let mut images = HashMap::new();
    for b in &blocks {
        let paras: Vec<&Para> = match b {
            Block::Para(p) => vec![p],
            Block::Table(rows) => rows.iter().flatten().flatten().collect(),
        };
        for p in paras {
            for i in &p.inlines {
                if let Some(path) = &i.image
                    && !images.contains_key(path)
                    && let Ok(f) = zip.by_name(path)
                    && let Ok(bytes) = super::temp::read_capped(f)
                {
                    images.insert(path.clone(), bytes);
                }
            }
        }
    }
    Ok(Doc { blocks, images })
}

fn attr(e: &quick_xml::events::BytesStart, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name)
        .and_then(|a| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// rId -> target ("media/image1.png" or a URL).
fn parse_rels(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut r = Reader::from_str(xml);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(t)) = (attr(&e, "Id"), attr(&e, "Target")) {
                    map.insert(id, t);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

/// Paragraph style id -> heading level, from names like "heading 2" or an
/// outline level, so localised templates work too.
fn parse_styles(xml: &str) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut cur: Option<String> = None;
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) if e.local_name().as_ref() == "style" => cur = attr(&e, "styleId"),
            Event::End(e) if e.local_name().as_ref() == "style" => cur = None,
            Event::Empty(e) | Event::Start(e) => {
                let Some(id) = &cur else { continue };
                match e.local_name().as_ref() {
                    "name" => {
                        let name = attr(&e, "val").unwrap_or_default().to_lowercase();
                        if name == "title" {
                            map.insert(id.clone(), 1);
                        } else if let Some(n) = name
                            .strip_prefix("heading ")
                            .and_then(|n| n.parse::<usize>().ok())
                        {
                            map.insert(id.clone(), n.clamp(1, 6));
                        }
                    }
                    "outlineLvl" => {
                        if let Some(n) = attr(&e, "val").and_then(|v| v.parse::<usize>().ok())
                            && n < 9
                        {
                            map.entry(id.clone()).or_insert((n + 1).min(6));
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

/// (numId, level) -> ordered?
fn parse_numbering(xml: &str) -> HashMap<(String, usize), bool> {
    let mut abstract_fmt: HashMap<(String, usize), bool> = HashMap::new();
    let mut num_to_abs: HashMap<String, String> = HashMap::new();
    let mut r = Reader::from_str(xml);
    let (mut abs, mut lvl, mut num): (Option<String>, usize, Option<String>) = (None, 0, None);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "abstractNum" => abs = attr(&e, "abstractNumId"),
                "lvl" => lvl = attr(&e, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0),
                "numFmt" => {
                    if let Some(a) = &abs {
                        let fmt = attr(&e, "val").unwrap_or_default();
                        abstract_fmt.insert((a.clone(), lvl), fmt != "bullet" && fmt != "none");
                    }
                }
                "num" => num = attr(&e, "numId"),
                "abstractNumId" => {
                    if let (Some(n), Some(a)) = (&num, attr(&e, "val")) {
                        num_to_abs.insert(n.clone(), a);
                    }
                }
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == "abstractNum" => abs = None,
            Event::Eof => break,
            _ => {}
        }
    }
    let mut out = HashMap::new();
    for (num, a) in num_to_abs {
        for ((aid, l), ordered) in &abstract_fmt {
            if *aid == a {
                out.insert((num.clone(), *l), *ordered);
            }
        }
    }
    out
}

fn parse_body(
    xml: &str,
    rels: &HashMap<String, String>,
    headings: &HashMap<String, usize>,
    numbering: &HashMap<(String, usize), bool>,
) -> Result<Vec<Block>> {
    let mut r = Reader::from_str(xml);
    let mut blocks = Vec::new();
    // Tables can nest; each level is rows -> cells -> paragraphs.
    let mut tables: Vec<Vec<Vec<Vec<Para>>>> = Vec::new();
    let mut para: Option<Para> = None;
    let (mut style, mut num_id, mut ilvl): (Option<String>, Option<String>, usize) =
        (None, None, 0);
    let (mut in_ppr, mut in_rpr, mut in_text) = (false, false, false);
    let (mut bold, mut italic) = (false, false);
    let mut link: Option<String> = None;

    let flag_on = |e: &quick_xml::events::BytesStart| {
        attr(e, "val").is_none_or(|v| v != "0" && v != "false" && v != "none")
    };

    loop {
        match r.read_event().context("damaged Word document")? {
            Event::Start(e) => match e.local_name().as_ref() {
                "tbl" => tables.push(Vec::new()),
                "tr" => {
                    if let Some(t) = tables.last_mut() {
                        t.push(Vec::new());
                    }
                }
                "tc" => {
                    if let Some(row) = tables.last_mut().and_then(|t| t.last_mut()) {
                        row.push(Vec::new());
                    }
                }
                "p" => {
                    para = Some(Para {
                        kind: ParaKind::Normal,
                        inlines: Vec::new(),
                    });
                    (style, num_id, ilvl) = (None, None, 0);
                }
                "pPr" => in_ppr = true,
                "rPr" if !in_ppr => in_rpr = true,
                "r" => (bold, italic) = (false, false),
                "t" => in_text = true,
                "hyperlink" => {
                    link = attr(&e, "id")
                        .and_then(|id| rels.get(&id).cloned())
                        .filter(|url| safe_link(url))
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "pStyle" if in_ppr => style = attr(&e, "val"),
                "numId" if in_ppr => num_id = attr(&e, "val"),
                "ilvl" if in_ppr => {
                    ilvl = attr(&e, "val").and_then(|v| v.parse().ok()).unwrap_or(0)
                }
                "b" if in_rpr => bold = flag_on(&e),
                "i" if in_rpr => italic = flag_on(&e),
                "tab" if !in_ppr => push_text(&mut para, "\t", bold, italic, &link),
                "br" | "cr" => push_text(&mut para, "\n", bold, italic, &link),
                "blip" => {
                    if let (Some(p), Some(target)) = (
                        para.as_mut(),
                        attr(&e, "embed").and_then(|id| rels.get(&id)),
                    ) {
                        let path = if target.starts_with('/') {
                            target.trim_start_matches('/').to_string()
                        } else {
                            format!("word/{target}")
                        };
                        p.inlines.push(Inline {
                            image: Some(path),
                            ..Default::default()
                        });
                    }
                }
                _ => {}
            },
            Event::Text(t) if in_text => {
                let s = t.xml_content(XmlVersion::Implicit1_0);
                push_text(&mut para, &s, bold, italic, &link);
            }
            Event::GeneralRef(g) if in_text => {
                let s = match g.as_ref() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                };
                let s = g
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .map(String::from)
                    .unwrap_or_else(|| s.to_string());
                push_text(&mut para, &s, bold, italic, &link);
            }
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "pPr" => in_ppr = false,
                "rPr" => in_rpr = false,
                "hyperlink" => link = None,
                "p" => {
                    if let Some(mut p) = para.take() {
                        p.kind = match (style.as_ref().and_then(|s| headings.get(s)), &num_id) {
                            (Some(&n), _) => ParaKind::Heading(n),
                            (None, Some(id)) if id != "0" => ParaKind::Item {
                                ordered: numbering
                                    .get(&(id.clone(), ilvl))
                                    .copied()
                                    .unwrap_or(false),
                                level: ilvl,
                            },
                            _ => ParaKind::Normal,
                        };
                        match tables
                            .last_mut()
                            .and_then(|t| t.last_mut())
                            .and_then(|r| r.last_mut())
                        {
                            Some(cell) => cell.push(p),
                            None => blocks.push(Block::Para(p)),
                        }
                    }
                }
                "tbl" => {
                    if let Some(t) = tables.pop() {
                        match tables
                            .last_mut()
                            .and_then(|t| t.last_mut())
                            .and_then(|r| r.last_mut())
                        {
                            // A table inside a table: keep its text in the cell.
                            Some(cell) => cell.extend(t.into_iter().flatten().flatten()),
                            None => blocks.push(Block::Table(t)),
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(blocks)
}

/// Only ordinary web and mail links survive; `javascript:` and friends
/// from a hostile document are dropped.
fn safe_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:")
}

/// A plain file name for a picture taken from inside the document, so a
/// crafted name like "..\\..\\evil" can't escape the output folder.
fn safe_file_name(zip_path: &str) -> String {
    let last = zip_path.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches('.').to_string();
    if clean.is_empty() {
        "image".into()
    } else {
        clean
    }
}

fn push_text(para: &mut Option<Para>, s: &str, bold: bool, italic: bool, link: &Option<String>) {
    let Some(p) = para else { return };
    if let Some(last) = p.inlines.last_mut()
        && last.image.is_none()
        && last.bold == bold
        && last.italic == italic
        && last.link == *link
    {
        last.text.push_str(s);
        return;
    }
    p.inlines.push(Inline {
        text: s.to_string(),
        bold,
        italic,
        link: link.clone(),
        image: None,
    });
}

// ---------------------------------------------------------------- writing

fn md_inline(i: &Inline, image_dir: &str) -> String {
    if let Some(img) = &i.image {
        let name = safe_file_name(img);
        return format!("![]({image_dir}/{name})");
    }
    let text = i.text.replace('\n', "  \n");
    let core = text.trim();
    if core.is_empty() {
        return text;
    }
    // Keep surrounding spaces outside the markers: "**word** next".
    let (lead, trail) = (
        &text[..text.len() - text.trim_start().len()],
        &text[text.trim_end().len()..],
    );
    let mut t = core.replace('*', "\\*");
    if i.bold {
        t = format!("**{t}**");
    }
    if i.italic {
        t = format!("*{t}*");
    }
    if let Some(url) = &i.link {
        t = format!("[{t}]({url})");
    }
    format!("{lead}{t}{trail}")
}

fn markdown(doc: &Doc, out_path: &Path) -> Result<String> {
    // Pictures go into "<name>_files/" next to the Markdown file.
    let stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let image_dir = format!("{stem}_files");
    if !doc.images.is_empty() {
        let dir: PathBuf = out_path.with_file_name(&image_dir);
        std::fs::create_dir_all(&dir)?;
        for (path, bytes) in &doc.images {
            let name = safe_file_name(path);
            std::fs::write(dir.join(name), bytes)?;
        }
    }
    let para_md = |p: &Para| {
        p.inlines
            .iter()
            .map(|i| md_inline(i, &image_dir))
            .collect::<String>()
    };
    let mut out = String::new();
    let mut counters = [0usize; 10];
    for b in &doc.blocks {
        match b {
            Block::Para(p) => {
                let text = para_md(p);
                match &p.kind {
                    ParaKind::Heading(n) => {
                        counters = [0; 10];
                        out.push_str(&format!("{} {}\n\n", "#".repeat(*n), text.trim()));
                    }
                    ParaKind::Item { ordered, level } => {
                        let l = (*level).min(9);
                        counters[l] += 1;
                        for c in counters.iter_mut().skip(l + 1) {
                            *c = 0;
                        }
                        let marker = if *ordered {
                            format!("{}.", counters[l])
                        } else {
                            "-".into()
                        };
                        out.push_str(&format!("{}{marker} {}\n", "   ".repeat(l), text.trim()));
                    }
                    ParaKind::Normal => {
                        if out.ends_with('\n') && !out.ends_with("\n\n") && !out.is_empty() {
                            out.push('\n'); // close a list
                        }
                        counters = [0; 10];
                        if !text.trim().is_empty() {
                            out.push_str(&format!("{}\n\n", text.trim_end()));
                        }
                    }
                }
            }
            Block::Table(rows) => {
                if !out.ends_with("\n\n") && !out.is_empty() {
                    out.push('\n');
                }
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                for (r, row) in rows.iter().enumerate() {
                    let cells: Vec<String> = (0..width)
                        .map(|c| {
                            row.get(c)
                                .map(|paras| {
                                    paras
                                        .iter()
                                        .map(&para_md)
                                        .collect::<Vec<_>>()
                                        .join("<br>")
                                        .replace('|', "\\|")
                                        .replace('\n', " ")
                                })
                                .unwrap_or_default()
                        })
                        .collect();
                    out.push_str(&format!("| {} |\n", cells.join(" | ")));
                    if r == 0 {
                        out.push_str(&format!("|{}|\n", vec![" --- "; width].join("|")));
                    }
                }
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn html_inline(i: &Inline, images: &HashMap<String, Vec<u8>>) -> String {
    if let Some(path) = &i.image {
        let Some(bytes) = images.get(path) else {
            return String::new();
        };
        let mime = if path.ends_with(".png") {
            "image/png"
        } else if path.ends_with(".gif") {
            "image/gif"
        } else {
            "image/jpeg"
        };
        return format!(
            "<img src=\"data:{mime};base64,{}\" alt=\"\">",
            base64(bytes)
        );
    }
    let mut t = html_escape(&i.text).replace('\n', "<br>");
    if i.bold {
        t = format!("<strong>{t}</strong>");
    }
    if i.italic {
        t = format!("<em>{t}</em>");
    }
    if let Some(url) = &i.link {
        t = format!("<a href=\"{}\">{t}</a>", html_escape(url));
    }
    t
}

/// A self-contained page: pictures are embedded, so it works anywhere.
fn html(doc: &Doc, title: &str) -> String {
    let inl = |p: &Para| {
        p.inlines
            .iter()
            .map(|i| html_inline(i, &doc.images))
            .collect::<String>()
    };
    let mut out = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title><style>\
body{{font:16px/1.6 -apple-system,Segoe UI,Calibri,sans-serif;max-width:800px;margin:40px auto;padding:0 20px}}\
table{{border-collapse:collapse}}td{{border:1px solid #ccc;padding:6px 8px;vertical-align:top}}img{{max-width:100%}}\
</style></head><body>\n",
        html_escape(title)
    );
    // Open list tags as a stack of (ordered) per level.
    let mut lists: Vec<bool> = Vec::new();
    let close_to = |lists: &mut Vec<bool>, depth: usize, out: &mut String| {
        while lists.len() > depth {
            let ordered = lists.pop().unwrap();
            out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" });
        }
    };
    for b in &doc.blocks {
        match b {
            Block::Para(p) => match &p.kind {
                ParaKind::Item { ordered, level } => {
                    close_to(&mut lists, level + 1, &mut out);
                    while lists.len() < level + 1 {
                        lists.push(*ordered);
                        out.push_str(if *ordered { "<ol>\n" } else { "<ul>\n" });
                    }
                    out.push_str(&format!("<li>{}</li>\n", inl(p)));
                }
                kind => {
                    close_to(&mut lists, 0, &mut out);
                    let text = inl(p);
                    match kind {
                        ParaKind::Heading(n) => out.push_str(&format!("<h{n}>{text}</h{n}>\n")),
                        _ if !text.trim().is_empty() => out.push_str(&format!("<p>{text}</p>\n")),
                        _ => {}
                    }
                }
            },
            Block::Table(rows) => {
                close_to(&mut lists, 0, &mut out);
                out.push_str("<table>\n");
                for row in rows {
                    out.push_str("<tr>");
                    for cell in row {
                        let body = cell.iter().map(&inl).collect::<Vec<_>>().join("<br>");
                        out.push_str(&format!("<td>{body}</td>"));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
        }
    }
    close_to(&mut lists, 0, &mut out);
    out.push_str("</body></html>\n");
    out
}

fn plain(doc: &Doc) -> String {
    let text = |p: &Para| {
        p.inlines
            .iter()
            .map(|i| i.text.as_str())
            .collect::<String>()
    };
    let mut out = String::new();
    for b in &doc.blocks {
        match b {
            Block::Para(p) => match &p.kind {
                ParaKind::Item { level, .. } => {
                    out.push_str(&format!("{}- {}\n", "  ".repeat(*level), text(p).trim()))
                }
                _ => {
                    let t = text(p);
                    if !t.trim().is_empty() {
                        out.push_str(&format!("{}\n\n", t.trim_end()));
                    }
                }
            },
            Block::Table(rows) => {
                for row in rows {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|c| c.iter().map(&text).collect::<Vec<_>>().join(" "))
                        .collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{output, temp::TempDir};
    use docx_rs::*;

    /// Builds a real .docx with headings, formatting, a list, a link and a table.
    fn sample(dir: &TempDir) -> PathBuf {
        let path = dir.join("report.docx");
        let file = std::fs::File::create(&path).unwrap();
        Docx::new()
            .add_style(Style::new("Heading1", StyleType::Paragraph).name("Heading 1"))
            .add_paragraph(
                Paragraph::new()
                    .style("Heading1")
                    .add_run(Run::new().add_text("Quarterly report")),
            )
            .add_paragraph(
                Paragraph::new()
                    .add_run(Run::new().add_text("Revenue is "))
                    .add_run(Run::new().add_text("up").bold())
                    .add_run(Run::new().add_text(" and costs are "))
                    .add_run(Run::new().add_text("down").italic())
                    .add_run(Run::new().add_text(".")),
            )
            .add_table(Table::new(vec![
                TableRow::new(vec![
                    TableCell::new()
                        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Item"))),
                    TableCell::new()
                        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Cost"))),
                ]),
                TableRow::new(vec![
                    TableCell::new()
                        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Pens"))),
                    TableCell::new()
                        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("12"))),
                ]),
            ]))
            .build()
            .pack(file)
            .unwrap();
        path
    }

    #[test]
    fn word_to_markdown_keeps_structure() {
        let dir = TempDir::new("docx-md").unwrap();
        let src = sample(&dir);
        let out = output::reserve(&src, None, "_converted", "md").unwrap();
        convert(&src, "md", &out).unwrap();
        let md = std::fs::read_to_string(out.keep()).unwrap();
        assert!(md.contains("# Quarterly report"), "{md}");
        assert!(
            md.contains("Revenue is **up** and costs are *down*."),
            "{md}"
        );
        assert!(
            md.contains("| Item | Cost |\n| --- | --- |\n| Pens | 12 |"),
            "{md}"
        );
    }

    #[test]
    fn word_to_html_and_text() {
        let dir = TempDir::new("docx-html").unwrap();
        let src = sample(&dir);
        let out = output::reserve(&src, None, "_converted", "html").unwrap();
        convert(&src, "html", &out).unwrap();
        let h = std::fs::read_to_string(out.keep()).unwrap();
        assert!(
            h.contains("<h1>Quarterly report</h1>")
                && h.contains("<strong>up</strong>")
                && h.contains("<td>Pens</td>")
        );
        let out = output::reserve(&src, None, "_converted", "txt").unwrap();
        convert(&src, "txt", &out).unwrap();
        let t = std::fs::read_to_string(out.keep()).unwrap();
        assert!(t.contains("Revenue is up and costs are down.") && t.contains("Pens\t12"));
    }

    #[test]
    fn hostile_names_and_links_are_neutralised() {
        assert_eq!(safe_file_name("word/media/image1.png"), "image1.png");
        assert_eq!(safe_file_name("word/media/..\\..\\evil.exe"), "evil.exe");
        assert_eq!(safe_file_name("../.."), "image");
        assert_eq!(safe_file_name("word/media/.hidden"), "hidden");
        assert!(safe_link("https://example.com") && safe_link("mailto:a@b.c"));
        assert!(!safe_link("javascript:alert(1)") && !safe_link("file:///etc/passwd"));
    }

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    /// Point SPINVERT_DOCX at a real Word file to check the Markdown by hand.
    #[test]
    #[ignore = "needs a sample .docx"]
    fn converts_sample_docx() {
        let Ok(src) = std::env::var("SPINVERT_DOCX") else {
            return;
        };
        let src = PathBuf::from(src);
        let out = output::reserve(&src, Some(&std::env::temp_dir()), "_md", "md").unwrap();
        convert(&src, "md", &out).unwrap();
        println!("{}", std::fs::read_to_string(out.keep()).unwrap());
    }
}
