//! End-to-end quality suite: builds realistic documents, runs them through
//! every main conversion path, and checks the CONTENT survives (headings,
//! table cells, text, sizes), not just that a file was written.
//! LibreOffice-dependent cases skip themselves when it isn't installed.

use std::path::{Path, PathBuf};

use super::{convert_one, data, image as img, office, temp::TempDir};

const HEADING: &str = "Quarterly Results";
const CELL: &str = "Bengaluru";

fn noop(_: u32, _: u32, _: &'static str) {}

fn convert(input: &Path, target: &str) -> Vec<PathBuf> {
    convert_one(input, target, &noop)
        .unwrap_or_else(|e| panic!("{} -> {target}: {e:#}", input.display()))
        .outputs
}

fn first(input: &Path, target: &str) -> PathBuf {
    convert(input, target).remove(0)
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn has_office() -> bool {
    let ok = office::find().is_some();
    if !ok {
        eprintln!("LibreOffice not installed; skipping");
    }
    ok
}

/// A report with a heading, a paragraph and a ruled table, as Markdown.
fn report_md(dir: &TempDir) -> PathBuf {
    let p = dir.join("report.md");
    std::fs::write(
        &p,
        format!(
            "# {HEADING}\n\nRevenue grew **12%** across all regions.\n\n\
             | City | Revenue | Growth |\n|---|---|---|\n| {CELL} | 4200 | 12% |\n| Pune | 3100 | 9% |\n"
        ),
    )
    .unwrap();
    p
}

#[test]
fn text_pdf_to_every_document_format() {
    if !has_office() {
        return;
    }
    let dir = TempDir::new("corpus-pdf").unwrap();
    let pdf = first(&report_md(&dir), "pdf");

    let md = read(&first(&pdf, "md"));
    assert!(md.contains(HEADING), "heading kept: {md}");
    assert!(
        md.contains(&format!("| {CELL} | 4200 | 12% |")),
        "table rebuilt: {md}"
    );

    let html = read(&first(&pdf, "html"));
    assert!(html.contains("<table>") && html.contains(CELL), "{html}");

    let txt = read(&first(&pdf, "txt"));
    assert!(
        txt.contains("Revenue grew 12% across all regions."),
        "{txt}"
    );

    // Word: one real table, no floating text boxes.
    let docx = first(&pdf, "docx");
    let xml = zip_entry(&docx, "word/document.xml");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "one table");
    assert!(!xml.contains("txbxContent"), "no text boxes");

    // Excel and CSV: the table's cells, numbers as numbers.
    let xlsx = first(&pdf, "xlsx");
    let t = data::read(&xlsx).unwrap();
    assert!(t.rows.iter().flatten().any(|c| c.text() == CELL), "{t:?}");
    let csv = read(&first(&pdf, "csv"));
    assert!(csv.starts_with("City,Revenue,Growth\n"), "{csv}");
}

#[cfg(target_os = "macos")]
#[test]
fn scanned_pdf_is_read_with_ocr() {
    if !has_office() {
        return;
    }
    let dir = TempDir::new("corpus-scan").unwrap();
    let pdf = first(&report_md(&dir), "pdf");
    // Picture of the page -> picture-only PDF: a "scan" with no text layer.
    let page = first(&pdf, "png");
    let scan = first(&page, "pdf");
    let txt = read(&first(&scan, "txt"));
    assert!(txt.contains(HEADING), "OCR found the heading: {txt}");
    assert!(txt.contains(CELL), "OCR found the table text: {txt}");
}

#[test]
fn word_round_trips_through_markdown_and_html() {
    let dir = TempDir::new("corpus-docx").unwrap();
    let docx = first(&report_md(&dir), "docx");
    let md = read(&first(&docx, "md"));
    assert!(md.contains(&format!("# {HEADING}")), "{md}");
    assert!(md.contains("**12%**"), "{md}");
    assert!(md.contains(CELL), "{md}");
    let html = read(&first(&docx, "html"));
    assert!(html.contains(&format!("<h1>{HEADING}</h1>")), "{html}");
}

#[test]
fn spreadsheets_and_csv_variants() {
    let dir = TempDir::new("corpus-data").unwrap();
    // European Excel export: semicolons, decimal commas, Windows-1252.
    let csv = dir.join("umsatz.csv");
    std::fs::write(&csv, b"Stadt;Umsatz\nK\xf6ln;1,5\nM\xfcnchen;2,0\n").unwrap();
    let xlsx = first(&csv, "xlsx");
    let back = data::read(&xlsx).unwrap();
    assert_eq!(back.columns, ["Stadt", "Umsatz"]);
    assert_eq!(back.rows[0][0].text(), "Köln");

    // Multi-sheet workbook -> one CSV per sheet.
    let book = dir.join("book.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    for name in ["North", "South"] {
        let s = wb.add_worksheet();
        s.set_name(name).unwrap();
        s.write_string(0, 0, "region").unwrap();
        s.write_string(1, 0, name).unwrap();
    }
    wb.save(&book).unwrap();
    let outs = convert(&book, "csv");
    assert_eq!(outs.len(), 2);
    assert!(read(&outs[1]).contains("South"));
}

#[test]
fn photos_keep_quality_where_it_matters() {
    let dir = TempDir::new("corpus-photo").unwrap();
    // A screenshot-like graphic: red text on white must stay crisp (4:4:4).
    let shot = dir.join("screenshot.png");
    image::RgbImage::from_fn(400, 200, |x, y| {
        if (x / 8 + y / 8) % 5 == 0 {
            image::Rgb([220, 20, 20])
        } else {
            image::Rgb([255, 255, 255])
        }
    })
    .save(&shot)
    .unwrap();
    let jpg = std::fs::read(first(&shot, "jpg")).unwrap();
    assert_eq!(
        luma_sampling(&jpg),
        Some((1, 1)),
        "graphics use full colour (4:4:4)"
    );

    // A photo uses 4:2:0 and stays smaller than the PNG.
    let photo = dir.join("photo.png");
    image::RgbImage::from_fn(400, 300, |x, y| {
        image::Rgb([
            (x * 7 % 256) as u8,
            (y * 3 % 256) as u8,
            ((x * y) % 251) as u8,
        ])
    })
    .save(&photo)
    .unwrap();
    let pj = first(&photo, "jpg");
    assert_eq!(luma_sampling(&std::fs::read(&pj).unwrap()), Some((2, 2)));
    assert!(img::file_size(&pj) < img::file_size(&photo));

    // Pages of a merged PDF follow file names, and come back out as images.
    let (a, b) = (dir.join("scan 2.png"), dir.join("scan 10.png"));
    image::RgbImage::new(100, 200).save(&a).unwrap();
    image::RgbImage::new(200, 100).save(&b).unwrap();
    let made = super::run_batch(&[b.clone(), a.clone()], "pdf", &|_| {});
    let pdf = PathBuf::from(&made.outputs[0]);
    assert!(
        pdf.ends_with("scan 2_merged.pdf"),
        "named after the first page: {pdf:?}"
    );
    let pages = convert(&pdf, "png");
    let first_page = image::open(&pages[0]).unwrap();
    assert!(
        first_page.height() > first_page.width(),
        "scan 2 (portrait) comes first"
    );
}

#[test]
fn compression_shrinks_and_never_grows() {
    let dir = TempDir::new("corpus-compress").unwrap();
    let photo = dir.join("big.jpg");
    let pixels = image::RgbImage::from_fn(2400, 1600, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8])
    });
    std::fs::write(
        &photo,
        img::encode_to_vec_q(&image::DynamicImage::ImageRgb8(pixels), "jpg", Some(97)).unwrap(),
    )
    .unwrap();
    let pdf = first(&photo, "pdf");
    for (input, level) in [(&photo, "compress:strong"), (&pdf, "compress:balanced")] {
        let out = first(input, level);
        assert!(
            img::file_size(&out) < img::file_size(input),
            "{level} shrinks {}",
            input.display()
        );
    }
}

/// Horizontal and vertical sampling of the first (luma) JPEG component.
fn luma_sampling(b: &[u8]) -> Option<(u8, u8)> {
    let mut i = 2;
    while i + 11 < b.len() {
        let marker = b[i + 1];
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if (0xC0..=0xC2).contains(&marker) {
            let s = b[i + 11];
            return Some((s >> 4, s & 0x0F));
        }
        i += 2 + len;
    }
    None
}

fn zip_entry(path: &Path, name: &str) -> String {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}
