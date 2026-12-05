//! What kind of file a path is, by extension. Dispatch in `convert_one`
//! decides what each kind can become.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
    /// Word processor, spreadsheet and slide formats (LibreOffice).
    Office,
    /// Tabular data: CSV, JSON, YAML, XML, SQL, Markdown tables.
    Data,
    /// Text documents: Markdown, TXT, HTML, RTF, EPUB.
    Doc,
    Video,
    Audio,
    Unknown,
}

pub fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn of(path: &Path) -> Kind {
    match ext(path).as_str() {
        "jpg" | "jpeg" | "jfif" | "png" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
        | "tga" | "qoi" | "pnm" | "ppm" | "pgm" | "pbm" | "exr" | "hdr" | "dds" | "heic"
        | "heif" | "avif" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "raf" | "orf" | "rw2"
        | "psd" | "jp2" => Kind::Image,
        "pdf" => Kind::Pdf,
        "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "pages"
        | "numbers" | "key" => Kind::Office,
        "csv" | "tsv" | "json" | "yaml" | "yml" | "xml" | "sql" => Kind::Data,
        "md" | "markdown" | "txt" | "html" | "htm" | "rtf" | "epub" => Kind::Doc,
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "flv" | "wmv" | "mpg" | "mpeg" | "3gp"
        | "ts" | "mts" => Kind::Video,
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "oga" | "opus" | "aiff" | "aif"
        | "wma" | "caf" | "alac" => Kind::Audio,
        _ => Kind::Unknown,
    }
}
