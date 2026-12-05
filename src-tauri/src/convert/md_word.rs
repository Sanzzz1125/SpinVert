//! Markdown -> Word, built natively: real Heading styles (Word's navigation
//! pane works), real numbered and bullet lists with nesting, bold/italic/
//! strikethrough, inline code and code blocks, quotes, links, tables and
//! local images. PDF/ODT/RTF/EPUB are made from this .docx by LibreOffice.

use std::path::Path;

use anyhow::{Result, anyhow};
use docx_rs::{
    AbstractNumbering, AlignmentType, Docx, Hyperlink, HyperlinkType, IndentLevel, Level, LevelJc,
    LevelOverride, LevelText, LineSpacing, NumberFormat, Numbering, NumberingId, Paragraph, Pic,
    Run, RunFonts, Shading, SpecialIndentType, Start, Style, StyleType, Table, TableCell, TableRow,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::output::Output;

// docx-rs ships its own list definition with id 1; ours start well above.
const BULLETS: u32 = 21;
const NUMBERS: u32 = 22;
const FIRST_LIST: usize = 30;
const MONO: &str = "Courier New";
const BODY_FONT: &str = "Calibri";
/// Widest an image may be: 6 inches in EMU.
const MAX_IMAGE_EMU: u32 = 5_486_400;

#[derive(Default, Clone, Copy)]
struct RunStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

pub fn convert(input: &Path, out: &Output) -> Result<()> {
    let text = super::data::read_text(input)?;
    let base = input.parent().unwrap_or(Path::new("."));
    let docx = build(&text, base);
    let file = out.create()?;
    docx.build()
        .pack(file)
        .map_err(|e| anyhow!("could not write the Word file ({e})"))?;
    Ok(())
}

fn styles(mut d: Docx) -> Docx {
    // Calibri 11 pt, 1.15 line spacing, 8 pt after paragraphs: Word's look.
    d = d
        .default_fonts(
            RunFonts::new()
                .ascii(BODY_FONT)
                .hi_ansi(BODY_FONT)
                .cs(BODY_FONT),
        )
        .default_size(22)
        .default_line_spacing(LineSpacing::new().after(160).line(276));
    for (id, name, size, before) in [
        ("Heading1", "Heading 1", 40, 360),
        ("Heading2", "Heading 2", 32, 300),
        ("Heading3", "Heading 3", 27, 240),
        ("Heading4", "Heading 4", 24, 200),
    ] {
        d = d.add_style(
            Style::new(id, StyleType::Paragraph)
                .name(name)
                .size(size)
                .bold()
                .color("1F2A44")
                .line_spacing(LineSpacing::new().before(before).after(100)),
        );
    }
    // Bullets and numbers, nine levels each, indented 0.5" per level.
    let mut bullets = AbstractNumbering::new(BULLETS as usize);
    let mut numbers = AbstractNumbering::new(NUMBERS as usize);
    for l in 0..9 {
        let indent = Some(720 * (l as i32 + 1));
        let hang = Some(SpecialIndentType::Hanging(360));
        let glyph = ["•", "◦", "▪"][l % 3];
        bullets = bullets.add_level(
            Level::new(
                l,
                Start::new(1),
                NumberFormat::new("bullet"),
                LevelText::new(glyph),
                LevelJc::new("left"),
            )
            .indent(indent, hang, None, None),
        );
        numbers = numbers.add_level(
            Level::new(
                l,
                Start::new(1),
                NumberFormat::new("decimal"),
                LevelText::new(format!("%{}.", l + 1)),
                LevelJc::new("left"),
            )
            .indent(indent, hang, None, None),
        );
    }
    d.add_abstract_numbering(bullets)
        .add_abstract_numbering(numbers)
}

struct Builder<'a> {
    docx: Docx,
    base: &'a Path,
    para: Option<Paragraph>,
    style: RunStyle,
    link: Option<String>,
    in_image: bool,
    quote: usize,
    /// Open lists: numbering id per depth.
    lists: Vec<usize>,
    next_num: usize,
    code: Option<String>,
    table: Option<(Vec<TableRow>, Vec<TableCell>, bool)>,
}

impl Builder<'_> {
    fn ensure_para(&mut self) -> &mut Paragraph {
        self.para.get_or_insert_with(Paragraph::new)
    }

    fn flush(&mut self) {
        let Some(mut p) = self.para.take() else {
            return;
        };
        if self.quote > 0 {
            p = p.indent(Some(720 * self.quote as i32), None, None, None);
        }
        if let Some((_, cells, _)) = &mut self.table {
            cells.push(TableCell::new().add_paragraph(p));
        } else {
            self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
        }
    }

    fn run(&self, text: &str) -> Run {
        let mut r = Run::new().add_text(text);
        let s = self.style;
        if s.bold || self.table.as_ref().is_some_and(|t| t.2) {
            r = r.bold();
        }
        if s.italic || self.quote > 0 {
            r = r.italic();
        }
        if s.strike {
            r = r.strike();
        }
        if s.code {
            r = r
                .fonts(RunFonts::new().ascii(MONO).hi_ansi(MONO))
                .size(19)
                .shading(Shading::new().fill("F2F2F4"));
        }
        if self.quote > 0 {
            r = r.color("555555");
        }
        r
    }

    fn text(&mut self, text: &str) {
        if self.in_image {
            return;
        }
        if let Some(code) = &mut self.code {
            code.push_str(text);
            return;
        }
        let run = self.run(text);
        let link = self.link.clone();
        let p = self.ensure_para();
        let next = std::mem::take(p);
        *p = match link {
            Some(url) => next.add_hyperlink(
                Hyperlink::new(url, HyperlinkType::External)
                    .add_run(run.color("0563C1").underline("single")),
            ),
            None => next.add_run(run),
        };
    }

    fn image(&mut self, url: &str) {
        let path = self.base.join(url.split(['?', '#']).next().unwrap_or(url));
        let Ok(bytes) = std::fs::read(&path) else {
            return self.text(&format!("[image: {url}]"));
        };
        let Ok((w, h)) = image::load_from_memory(&bytes).map(|i| (i.width(), i.height())) else {
            return;
        };
        let (mut ew, mut eh) = (w * 9525, h * 9525);
        if ew > MAX_IMAGE_EMU {
            eh = (u64::from(eh) * u64::from(MAX_IMAGE_EMU) / u64::from(ew)) as u32;
            ew = MAX_IMAGE_EMU;
        }
        let pic = Pic::new(&bytes).size(ew, eh);
        let p = self.ensure_para();
        let next = std::mem::take(p);
        *p = next.add_run(Run::new().add_image(pic));
    }
}

fn build(md: &str, base: &Path) -> Docx {
    let parser = Parser::new_ext(
        md,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let mut b = Builder {
        docx: styles(Docx::new()),
        base,
        para: None,
        style: RunStyle::default(),
        link: None,
        in_image: false,
        quote: 0,
        lists: Vec::new(),
        next_num: FIRST_LIST,
        code: None,
        table: None,
    };

    for ev in parser {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    // Inside a list item the item's paragraph is already open.
                    if b.para.is_none() {
                        b.para = Some(Paragraph::new());
                    }
                }
                Tag::Heading { level, .. } => {
                    b.flush();
                    let n = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        _ => 4,
                    };
                    b.para = Some(Paragraph::new().style(&format!("Heading{n}")));
                }
                Tag::BlockQuote(_) => {
                    b.flush();
                    b.quote += 1;
                }
                Tag::CodeBlock(_) => {
                    b.flush();
                    b.code = Some(String::new());
                }
                Tag::List(start) => {
                    b.flush();
                    let id = b.next_num;
                    b.next_num += 1;
                    let mut num = Numbering::new(
                        id,
                        if start.is_some() { NUMBERS } else { BULLETS } as usize,
                    );
                    if let Some(s) = start {
                        // Every numbered list starts from its own first number.
                        num = num.add_override(LevelOverride::new(0).start(s as usize));
                    }
                    b.docx = std::mem::take(&mut b.docx).add_numbering(num);
                    b.lists.push(id);
                }
                Tag::Item => {
                    b.flush();
                    let level = b.lists.len().saturating_sub(1);
                    let id = *b.lists.last().unwrap_or(&FIRST_LIST);
                    // Tight list items: 3 pt after instead of the 8 pt paragraph gap.
                    b.para = Some(
                        Paragraph::new()
                            .numbering(NumberingId::new(id), IndentLevel::new(level))
                            .line_spacing(LineSpacing::new().after(60).line(276)),
                    );
                }
                Tag::Table(_) => {
                    b.flush();
                    b.table = Some((Vec::new(), Vec::new(), false));
                }
                Tag::TableHead => {
                    if let Some(t) = &mut b.table {
                        t.2 = true;
                    }
                }
                Tag::TableCell => b.para = Some(Paragraph::new()),
                Tag::Emphasis => b.style.italic = true,
                Tag::Strong => b.style.bold = true,
                Tag::Strikethrough => b.style.strike = true,
                Tag::Link { dest_url, .. } => b.link = Some(dest_url.to_string()),
                Tag::Image { dest_url, .. } => {
                    b.image(&dest_url);
                    b.in_image = true;
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item => b.flush(),
                TagEnd::BlockQuote(_) => {
                    b.flush();
                    b.quote = b.quote.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    let code = b.code.take().unwrap_or_default();
                    let code_style = RunStyle {
                        code: true,
                        ..Default::default()
                    };
                    let saved = std::mem::replace(&mut b.style, code_style);
                    for line in code.trim_end_matches('\n').split('\n') {
                        let run = b.run(if line.is_empty() { " " } else { line });
                        b.para = Some(
                            Paragraph::new()
                                .add_run(run)
                                .indent(Some(240), None, None, None)
                                .line_spacing(LineSpacing::new().after(0).line(240)),
                        );
                        b.flush();
                    }
                    b.style = saved;
                    // Breathing room after the block.
                    b.para =
                        Some(Paragraph::new().line_spacing(LineSpacing::new().after(0).line(120)));
                    b.flush();
                }
                TagEnd::List(_) => {
                    b.flush();
                    b.lists.pop();
                }
                TagEnd::TableCell => b.flush(),
                TagEnd::TableHead | TagEnd::TableRow => {
                    if let Some((rows, cells, head)) = &mut b.table {
                        rows.push(TableRow::new(std::mem::take(cells)));
                        *head = false;
                    }
                }
                TagEnd::Table => {
                    if let Some((rows, _, _)) = b.table.take() {
                        b.docx = std::mem::take(&mut b.docx).add_table(Table::new(rows));
                        b.docx = std::mem::take(&mut b.docx).add_paragraph(Paragraph::new());
                    }
                }
                TagEnd::Emphasis => b.style.italic = false,
                TagEnd::Strong => b.style.bold = false,
                TagEnd::Strikethrough => b.style.strike = false,
                TagEnd::Link => b.link = None,
                TagEnd::Image => b.in_image = false,
                _ => {}
            },
            Event::Text(t) => b.text(&t),
            Event::Code(t) => {
                let saved = b.style;
                b.style.code = true;
                b.text(&t);
                b.style = saved;
            }
            Event::SoftBreak => b.text(" "),
            Event::HardBreak => {
                let p = b.ensure_para();
                let next = std::mem::take(p);
                *p = next.add_run(Run::new().add_break(docx_rs::BreakType::TextWrapping));
            }
            Event::TaskListMarker(done) => b.text(if done { "☑ " } else { "☐ " }),
            Event::Rule => {
                b.flush();
                b.para = Some(
                    Paragraph::new()
                        .align(AlignmentType::Center)
                        .add_run(Run::new().add_text("• • •").color("999999")),
                );
                b.flush();
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                // Keep visible text from inline HTML like <br> or <b>.
                let plain = super::docs::html_to_text(&h);
                if !plain.trim().is_empty() {
                    b.text(plain.trim());
                }
            }
            _ => {}
        }
    }
    b.flush();
    b.docx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{output, temp::TempDir};

    #[test]
    fn markdown_becomes_a_structured_word_file() {
        let dir = TempDir::new("md-word").unwrap();
        let md = dir.join("notes.md");
        std::fs::write(
            &md,
            "# Plan\n\nSome **bold** and *italic* and `code`, see [site](https://example.com).\n\n\
             1. One\n2. Two\n   - nested\n\n> A quote\n\n```\nlet x = 1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        )
        .unwrap();
        let out = output::reserve(&md, None, "_converted", "docx").unwrap();
        convert(&md, &out).unwrap();
        let path = out.keep();

        // Read it back with our own Word reader: structure survives the round trip.
        let back = output::reserve(&path, None, "_back", "md").unwrap();
        super::super::docx_read::convert(&path, "md", &back).unwrap();
        let text = std::fs::read_to_string(back.keep()).unwrap();
        assert!(text.contains("# Plan"), "{text}");
        assert!(
            text.contains("**bold**") && text.contains("*italic*"),
            "{text}"
        );
        assert!(text.contains("[site](https://example.com)"), "{text}");
        assert!(text.contains("1. One\n2. Two\n   - nested"), "{text}");
        assert!(
            text.contains("| **a** | **b** |"),
            "header row is bold: {text}"
        );
    }

    /// SPINVERT_MD=<file.md>: writes <file>_converted.pdf next to it for a visual check.
    #[test]
    #[ignore = "needs LibreOffice and a sample"]
    fn converts_sample_md() {
        let Ok(src) = std::env::var("SPINVERT_MD") else {
            return;
        };
        let target = std::env::var("SPINVERT_TARGET").unwrap_or_else(|_| "pdf".into());
        let made = crate::convert::convert_one(std::path::Path::new(&src), &target, &|_, _, _| {})
            .unwrap();
        println!("wrote {}", made.outputs[0].display());
    }
}
