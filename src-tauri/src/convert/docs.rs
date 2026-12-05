//! Text documents: Markdown, HTML, TXT, RTF, EPUB and PDF text.
//! Light conversions run in Rust (Markdown <-> HTML, anything -> TXT,
//! EPUB -> text). Word-processor targets go through LibreOffice via HTML.

use std::{io::Write, path::Path};

use anyhow::{Context, Result, anyhow, bail};

use super::{
    data::html_escape,
    kind::{self, Kind},
    office,
    output::Output,
    temp::TempDir,
};

/// Targets of the Docs ring plus the Office ring's PDF/Word.
pub const TARGETS: &[&str] = &["md", "txt", "html", "rtf", "epub", "odt", "pdf", "docx"];

pub fn is_target(t: &str) -> bool {
    TARGETS.contains(&t)
}

/// Convert a document-like input (Doc kind, Office text documents, PDF text).
pub fn convert(input: &Path, target: &str, out: &Output) -> Result<()> {
    let ext = kind::ext(input);
    let kind = kind::of(input);

    // Same family, done natively.
    match (ext.as_str(), target) {
        ("md" | "markdown", "html") => {
            return write(out, &md_to_html_page(&read_text(input)?, &title(input)));
        }
        ("md" | "markdown", "txt") => {
            return write(out, &html_to_text(&md_to_html(&read_text(input)?)));
        }
        ("html" | "htm", "md") => return write(out, &html_to_md(&read_text(input)?)?),
        ("html" | "htm", "txt") => return write(out, &html_to_text(&read_text(input)?)),
        ("txt", "md") => return write(out, &read_text(input)?),
        ("txt", "html") => {
            return write(out, &text_to_html_page(&read_text(input)?, &title(input)));
        }
        ("epub", "html") => return write(out, &epub_to_html(input)?),
        ("epub", "md") => return write(out, &html_to_md(&epub_to_html(input)?)?),
        ("epub", "txt") => return write(out, &html_to_text(&epub_to_html(input)?)),
        ("pdf", "txt") => return write(out, &super::pdf::extract_text(input)?),
        ("pdf", "md") => return write(out, &super::pdf::extract_text(input)?),
        ("pdf", "html") => {
            let text = super::pdf::extract_text(input)?;
            return write(out, &text_to_html_page(&text, &title(input)));
        }
        _ => {}
    }

    // Office documents (and RTF/ODT) to light formats: LibreOffice -> HTML first.
    if matches!(target, "md" | "html") && (kind == Kind::Office || ext == "rtf") {
        let (_work, html) = office::convert_to_temp(input, "html")?;
        let html = read_text(&html)?;
        let text = if target == "md" {
            html_to_md(&html)?
        } else {
            html
        };
        return write(out, &text);
    }
    if target == "txt" && (kind == Kind::Office || ext == "rtf") {
        return office::convert(input, "txt", out);
    }

    // Everything else is a LibreOffice job. Markdown, text and EPUB become
    // HTML first so LibreOffice opens them as rich documents.
    if !office::supports(target) {
        bail!("can't turn .{ext} files into {}", target.to_uppercase());
    }
    let staged;
    let source: &Path = match ext.as_str() {
        "md" | "markdown" | "txt" | "epub" => {
            let html = match ext.as_str() {
                "epub" => epub_to_html(input)?,
                "txt" => text_to_html_page(&read_text(input)?, &title(input)),
                _ => md_to_html_page(&read_text(input)?, &title(input)),
            };
            let dir = TempDir::new("doc")?;
            let path = dir.join(format!("{}.html", file_stem(input)));
            std::fs::write(&path, html)?;
            staged = (dir, path);
            &staged.1
        }
        _ => input,
    };
    office::convert(source, target, out)
}

fn write(out: &Output, text: &str) -> Result<()> {
    out.create()?.write_all(text.as_bytes())?;
    Ok(())
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).context("could not read the file")?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into())
}

fn title(path: &Path) -> String {
    file_stem(path)
}

// ---------------------------------------------------------------- Markdown / HTML

pub fn md_to_html(md: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let parser = Parser::new_ext(
        md,
        Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_HEADING_ATTRIBUTES,
    );
    let mut out = String::with_capacity(md.len() * 3 / 2);
    html::push_html(&mut out, parser);
    out
}

const PAGE_STYLE: &str = "body{font:16px/1.6 -apple-system,Segoe UI,Helvetica,Arial,sans-serif;\
max-width:760px;margin:40px auto;padding:0 20px;color:#1d1d1f}\
pre,code{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:.9em}\
pre{background:#f5f5f7;padding:12px;overflow:auto;border-radius:6px}\
table{border-collapse:collapse}th,td{border:1px solid #ddd;padding:6px 10px}\
blockquote{border-left:3px solid #ddd;margin-left:0;padding-left:16px;color:#555}\
img{max-width:100%}";

fn page(body: &str, title: &str) -> String {
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{}</title><style>{PAGE_STYLE}</style></head>\n<body>\n{body}</body></html>\n",
        html_escape(title)
    )
}

pub fn md_to_html_page(md: &str, title: &str) -> String {
    page(&md_to_html(md), title)
}

fn text_to_html_page(text: &str, title: &str) -> String {
    let body: String = text
        .split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("<p>{}</p>\n", html_escape(p.trim()).replace('\n', "<br>\n")))
        .collect();
    page(&body, title)
}

pub fn html_to_md(html: &str) -> Result<String> {
    htmd::HtmlToMarkdown::builder()
        .skip_tags(vec!["script", "style", "head"])
        .build()
        .convert(html)
        .map_err(|e| anyhow!("could not read the HTML ({e})"))
}

pub fn html_to_text(html: &str) -> String {
    // Plain text: no Markdown-style **emphasis** markers or link footnotes.
    html2text::config::plain_no_decorate()
        .string_from_read(html.as_bytes(), 100)
        .unwrap_or_else(|_| html.to_string())
}

// ---------------------------------------------------------------- EPUB

/// The book's chapters, in reading order, as one HTML page.
fn epub_to_html(path: &Path) -> Result<String> {
    let file = std::fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file).context("not a valid EPUB")?;
    let mut read = |name: &str| -> Result<String> {
        let entry = zip
            .by_name(name)
            .with_context(|| format!("EPUB is missing {name}"))?;
        Ok(String::from_utf8_lossy(&super::temp::read_capped(entry)?).into_owned())
    };

    let container = read("META-INF/container.xml")?;
    let opf_path = attr_after(&container, "rootfile", "full-path")
        .ok_or_else(|| anyhow!("EPUB has no package file"))?;
    let opf = read(&opf_path)?;
    let base = opf_path
        .rsplit_once('/')
        .map_or(String::new(), |(d, _)| format!("{d}/"));

    // manifest id -> href, then spine order.
    let mut items = std::collections::HashMap::new();
    for tag in tags(&opf, "item") {
        if let (Some(id), Some(href)) = (attr(tag, "id"), attr(tag, "href")) {
            items.insert(id, href);
        }
    }
    let mut body = String::new();
    let mut title = file_stem(path);
    if let Some(t) = between(&opf, "<dc:title", "</dc:title>").and_then(|t| t.split_once('>')) {
        title = t.1.trim().to_string();
    }
    for tag in tags(&opf, "itemref") {
        let Some(href) = attr(tag, "idref").and_then(|id| items.get(&id)) else {
            continue;
        };
        let name = format!("{base}{}", percent_decode(href));
        if let Ok(chapter) = read(&name) {
            let inner = between(&chapter, "<body", "</body>")
                .and_then(|b| b.split_once('>').map(|x| x.1.to_string()))
                .unwrap_or(chapter);
            body.push_str(&inner);
            body.push('\n');
        }
    }
    if body.trim().is_empty() {
        bail!("this EPUB has no readable chapters");
    }
    Ok(page(&body, &title))
}

fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name} ");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let tail = &rest[i..];
        let end = tail.find('>').unwrap_or(tail.len());
        out.push(&tail[..end]);
        rest = &tail[end..];
    }
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    for q in ['"', '\''] {
        let key = format!(" {name}={q}");
        if let Some(i) = tag.find(&key) {
            let v = &tag[i + key.len()..];
            return v.find(q).map(|j| v[..j].to_string());
        }
    }
    None
}

fn attr_after(xml: &str, tag: &str, name: &str) -> Option<String> {
    tags(xml, tag).first().and_then(|t| attr(t, name))
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)?;
    let j = s[i..].find(end)?;
    Some(&s[i + start.len()..i + j])
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::output;

    #[test]
    fn markdown_html_round_trip() {
        let md = "# Title\n\nSome **bold** text.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let html = md_to_html(md);
        assert!(html.contains("<h1>Title</h1>"));
        assert!(html.contains("<table>"));
        let back = html_to_md(&html).unwrap();
        assert!(back.contains("# Title"));
        assert!(back.contains("**bold**"));
        assert!(html_to_text(&html).contains("Some bold text."));
    }

    #[test]
    fn reads_a_minimal_epub() {
        let dir = TempDir::new("epub-test").unwrap();
        let epub = dir.join("book.epub");
        {
            let f = std::fs::File::create(&epub).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o: zip::write::SimpleFileOptions = Default::default();
            z.start_file("META-INF/container.xml", o).unwrap();
            z.write_all(br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            z.start_file("OEBPS/content.opf", o).unwrap();
            z.write_all(br#"<package><metadata><dc:title>My Book</dc:title></metadata><manifest><item id="c2" href="ch%202.xhtml" media-type="x"/><item id="c1" href="ch1.xhtml" media-type="x"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#).unwrap();
            z.start_file("OEBPS/ch1.xhtml", o).unwrap();
            z.write_all(b"<html><body class='x'><h1>One</h1><p>First.</p></body></html>")
                .unwrap();
            z.start_file("OEBPS/ch 2.xhtml", o).unwrap();
            z.write_all(b"<html><body><h1>Two</h1></body></html>")
                .unwrap();
            z.finish().unwrap();
        }
        let html = epub_to_html(&epub).unwrap();
        assert!(html.contains("<title>My Book</title>"));
        assert!(html.find("One").unwrap() < html.find("Two").unwrap());

        let out = output::reserve(&epub, None, "_converted", "md").unwrap();
        convert(&epub, "md", &out).unwrap();
        let md = std::fs::read_to_string(out.keep()).unwrap();
        assert!(md.contains("# One") && md.contains("# Two"));
    }
}
