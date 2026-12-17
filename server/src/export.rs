//! Portable plaintext export formatters for saved journal Entries and Weekly Reviews.
//!
//! Operates strictly on saved `Entry` and `WeeklyReview` records (decrypted in memory
//! when encryption is enabled and unlocked) — never Drafts and never files inside
//! `.trash`. The bulk JSON schema is documented in `docs/export-schema.md`.

use std::io::{self, Cursor, Write};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::journal::{journal_day_for, slugify_title};
use crate::models::{Entry, EntryDetail, WeeklyReview};

pub const EXPORT_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Markdown,
    Zip,
}

impl ExportFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json" => Some(Self::Json),
            "markdown" | "md" => Some(Self::Markdown),
            "zip" => Some(Self::Zip),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleEntryExportFormat {
    Markdown,
    Text,
    Pdf,
    Json,
}

impl SingleEntryExportFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "markdown" | "md" => Some(Self::Markdown),
            "text" | "txt" => Some(Self::Text),
            "pdf" => Some(Self::Pdf),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Build a readable, unique export filename using Journal Day and 8-char UUID.
pub fn entry_export_filename(entry: &Entry, day_boundary_hour: u32, extension: &str) -> String {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let slug = slugify_title(&entry.title);
    let short_id = &entry.id.to_string()[..8];
    format!("{}_{}_{}.{extension}", day.format("%Y-%m-%d"), slug, short_id)
}

fn sorted_entries(entries: &[Entry]) -> Vec<&Entry> {
    let mut ordered: Vec<&Entry> = entries.iter().collect();
    ordered.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
    });
    ordered
}

fn sorted_reviews(reviews: &[WeeklyReview]) -> Vec<&WeeklyReview> {
    let mut ordered: Vec<&WeeklyReview> = reviews.iter().collect();
    ordered.sort_by(|a, b| {
        a.week_start
            .cmp(&b.week_start)
            .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
    });
    ordered
}

fn format_utc(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn format_valence(valence: i8) -> String {
    if valence > 0 {
        format!("+{valence}")
    } else {
        valence.to_string()
    }
}

fn yaml_scalar(value: &str) -> String {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if safe {
        value.to_string()
    } else {
        serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
    }
}

/// Serialize all saved Entries and Weekly Reviews into the portable JSON backup format.
pub fn render_json_export(
    entries: &[Entry],
    weekly_reviews: &[WeeklyReview],
    day_boundary_hour: u32,
    exported_at: DateTime<Utc>,
) -> Vec<u8> {
    let ordered = sorted_entries(entries);
    let details: Vec<EntryDetail> = ordered
        .into_iter()
        .map(|entry| {
            let day = journal_day_for(entry.created_at, day_boundary_hour);
            EntryDetail::from_entry(entry.clone(), day)
        })
        .collect();

    let payload = json!({
        "schema_version": EXPORT_SCHEMA_VERSION,
        "exported_at": format_utc(exported_at),
        "entry_count": details.len(),
        "entries": details,
        "weekly_review_count": weekly_reviews.len(),
        "weekly_reviews": sorted_reviews(weekly_reviews),
    });

    let mut out = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out.into_bytes()
}

/// Serialize a single saved Entry as pretty JSON.
pub fn render_entry_json(entry: &Entry, day_boundary_hour: u32) -> Vec<u8> {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let detail = EntryDetail::from_entry(entry.clone(), day);
    let mut out = serde_json::to_string_pretty(&detail).unwrap_or_else(|_| "{}".to_string());
    out.push('\n');
    out.into_bytes()
}

fn render_entry_markdown_body(entry: &Entry, day_boundary_hour: u32) -> String {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let valence_label = format_valence(entry.mood.valence());
    let tags_line = entry.tags.join(", ");

    let mut sections = vec![
        format!("# {}", entry.title),
        format!(
            "**Journal Day:** {} · **Mood:** {} ({}) · **Tags:** {}",
            day.format("%Y-%m-%d"),
            entry.mood.as_str(),
            valence_label,
            tags_line
        ),
    ];

    if let Some(ref prompt) = entry.prompt {
        sections.push(format!("## Prompt\n\n{prompt}"));
    }

    sections.push(format!("## Summary\n\n{}", entry.summary));

    if !entry.action_items.is_empty() {
        sections.push(format!(
            "## Action Items\n\n{}",
            markdown_bullets(&entry.action_items)
        ));
    }

    sections.push(format!("## Transcript\n\n{}", entry.raw_transcript));
    sections.join("\n\n")
}

/// Render a single saved Entry as standalone Markdown with YAML frontmatter.
pub fn render_entry_markdown(entry: &Entry, day_boundary_hour: u32) -> String {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let edited = match entry.edited_at {
        Some(dt) => format_utc(dt),
        None => "null".to_string(),
    };

    let mut fm = vec![
        "---".to_string(),
        format!("id: {}", entry.id),
        format!("journal_day: {}", day.format("%Y-%m-%d")),
        format!("created_at: {}", format_utc(entry.created_at)),
        format!("edited_at: {edited}"),
        format!("mood: {}", entry.mood.as_str()),
        format!("valence: {}", entry.mood.valence()),
        "tags:".to_string(),
    ];
    for tag in &entry.tags {
        fm.push(format!("  - {}", yaml_scalar(tag)));
    }
    fm.push(format!(
        "audio_duration_seconds: {}",
        entry.audio_duration_seconds
    ));
    fm.push("---".to_string());

    let body = render_entry_markdown_body(entry, day_boundary_hour);
    format!("{}\n\n{body}\n", fm.join("\n"))
}

fn markdown_bullets(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("- {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Render a Weekly Review body whose title uses `heading` (e.g. `#` or `##`).
///
/// The review is always introduced by its interpretation label so it can never be
/// mistaken for the Author's own words.
fn render_weekly_review_markdown_body(review: &WeeklyReview, heading: &str) -> String {
    let entry_noun = if review.source_entry_count == 1 {
        "Entry"
    } else {
        "Entries"
    };
    let mut callout = format!(
        "> **{}** — generated from {} {entry_noun} on {}. This is the model's reading of the week, not the Author's own words.",
        review.interpretation_label,
        review.source_entry_count,
        format_utc(review.generated_at)
    );
    if review.outdated {
        callout
            .push_str("\n>\n> Outdated: source Entries changed after this Weekly Review was generated.");
    }

    let mut sections = vec![
        format!("{heading} {}", review.title),
        format!(
            "**Week:** {} – {}",
            review.week_start.format("%Y-%m-%d"),
            review.week_end.format("%Y-%m-%d")
        ),
        callout,
        format!("{heading}# Overview\n\n{}", review.overview),
        format!("{heading}# Themes\n\n{}", markdown_bullets(&review.themes)),
    ];
    if !review.highlights.is_empty() {
        sections.push(format!(
            "{heading}# Highlights\n\n{}",
            markdown_bullets(&review.highlights)
        ));
    }
    if !review.open_threads.is_empty() {
        sections.push(format!(
            "{heading}# Open Threads\n\n{}",
            markdown_bullets(&review.open_threads)
        ));
    }
    sections.join("\n\n")
}

/// Render a single saved Weekly Review as standalone Markdown with YAML frontmatter.
pub fn render_weekly_review_markdown(review: &WeeklyReview) -> String {
    let outdated_at = match review.outdated_at {
        Some(dt) => format_utc(dt),
        None => "null".to_string(),
    };
    let mut fm = vec![
        "---".to_string(),
        format!("id: {}", review.id),
        "type: weekly_review".to_string(),
        format!("week_start: {}", review.week_start.format("%Y-%m-%d")),
        format!("week_end: {}", review.week_end.format("%Y-%m-%d")),
        format!("generated_at: {}", format_utc(review.generated_at)),
        format!(
            "is_model_interpretation: {}",
            review.is_model_interpretation
        ),
        format!(
            "interpretation_label: {}",
            yaml_scalar(&review.interpretation_label)
        ),
        format!("outdated: {}", review.outdated),
        format!("outdated_at: {outdated_at}"),
        "source_entry_ids:".to_string(),
    ];
    for id in &review.source_entry_ids {
        fm.push(format!("  - {id}"));
    }
    fm.push("---".to_string());

    let body = render_weekly_review_markdown_body(review, "#");
    format!("{}\n\n{body}\n", fm.join("\n"))
}

/// Build a readable, unique ZIP path for a Weekly Review keyed by its Monday.
pub fn weekly_review_export_filename(review: &WeeklyReview) -> String {
    format!(
        "weekly-reviews/{}_weekly-review.md",
        review.week_start.format("%Y-%m-%d")
    )
}

/// Render all saved Entries and Weekly Reviews into a single readable Markdown document.
pub fn render_markdown_export(
    entries: &[Entry],
    weekly_reviews: &[WeeklyReview],
    day_boundary_hour: u32,
) -> Vec<u8> {
    let ordered = sorted_entries(entries);
    let reviews = sorted_reviews(weekly_reviews);
    if ordered.is_empty() && reviews.is_empty() {
        return b"# Voice Journal Export\n\nNo saved Entries.\n".to_vec();
    }

    let mut out = if ordered.is_empty() {
        "# Voice Journal Export\n\nNo saved Entries.".to_string()
    } else {
        ordered
            .into_iter()
            .map(|entry| render_entry_markdown_body(entry, day_boundary_hour))
            .collect::<Vec<_>>()
            .join("\n\n---\n\n")
    };

    if !reviews.is_empty() {
        let rendered_reviews = reviews
            .into_iter()
            .map(|review| render_weekly_review_markdown_body(review, "##"))
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");
        out.push_str("\n\n---\n\n# Weekly Reviews\n\n");
        out.push_str(&rendered_reviews);
    }
    out.push('\n');
    out.into_bytes()
}

/// Bundle all saved Entries and Weekly Reviews as individual Markdown files inside a
/// ZIP archive. Weekly Reviews live under `weekly-reviews/`.
pub fn render_markdown_zip_export(
    entries: &[Entry],
    weekly_reviews: &[WeeklyReview],
    day_boundary_hour: u32,
) -> io::Result<Vec<u8>> {
    let ordered = sorted_entries(entries);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut archive = ZipWriter::new(&mut cursor);
        let options =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for entry in ordered {
            let filename = entry_export_filename(entry, day_boundary_hour, "md");
            let markdown = render_entry_markdown(entry, day_boundary_hour);
            archive
                .start_file(filename, options)
                .map_err(|err| io::Error::other(err.to_string()))?;
            archive.write_all(markdown.as_bytes())?;
        }
        for review in sorted_reviews(weekly_reviews) {
            let filename = weekly_review_export_filename(review);
            let markdown = render_weekly_review_markdown(review);
            archive
                .start_file(filename, options)
                .map_err(|err| io::Error::other(err.to_string()))?;
            archive.write_all(markdown.as_bytes())?;
        }
        archive
            .finish()
            .map_err(|err| io::Error::other(err.to_string()))?;
    }
    Ok(cursor.into_inner())
}

/// Render a single saved Entry as standalone plain text.
pub fn render_entry_text(entry: &Entry, day_boundary_hour: u32) -> String {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let valence_label = format_valence(entry.mood.valence());
    let mut meta_lines = vec![
        format!("Journal Day: {}", day.format("%Y-%m-%d")),
        format!("Created: {}", format_utc(entry.created_at)),
    ];
    if let Some(edited) = entry.edited_at {
        meta_lines.push(format!("Edited: {}", format_utc(edited)));
    }
    meta_lines.push(format!("Mood: {} ({valence_label})", entry.mood.as_str()));
    meta_lines.push(format!("Tags: {}", entry.tags.join(", ")));

    let mut sections = vec![entry.title.clone(), meta_lines.join("\n")];
    if let Some(ref prompt) = entry.prompt {
        sections.push(format!("Prompt\n{prompt}"));
    }
    sections.push(format!("Summary\n{}", entry.summary));
    if !entry.action_items.is_empty() {
        let items_text = entry
            .action_items
            .iter()
            .map(|item| format!("- {item}"))
            .collect::<Vec<_>>()
            .join("\n");
        sections.push(format!("Action Items\n{items_text}"));
    }
    sections.push(format!("Transcript\n{}", entry.raw_transcript));
    format!("{}\n", sections.join("\n\n"))
}

// ---------------------------------------------------------------------------
// Minimal, spec-compliant PDF 1.4 renderer for single-Entry export
// ---------------------------------------------------------------------------

const PDF_PAGE_WIDTH: f64 = 612.0;
const PDF_PAGE_HEIGHT: f64 = 792.0;
const PDF_MARGIN: f64 = 54.0;
const PDF_CONTENT_WIDTH: f64 = PDF_PAGE_WIDTH - 2.0 * PDF_MARGIN;

#[derive(Clone, Copy)]
struct PdfStyle {
    font: &'static str,
    size: f64,
    leading: f64,
    space_after: f64,
}

impl PdfStyle {
    fn bold(self) -> bool {
        self.font == "F2"
    }
}

const PDF_TITLE_STYLE: PdfStyle = PdfStyle {
    font: "F2",
    size: 18.0,
    leading: 23.0,
    space_after: 6.0,
};
const PDF_META_STYLE: PdfStyle = PdfStyle {
    font: "F1",
    size: 9.5,
    leading: 13.5,
    space_after: 4.0,
};
const PDF_HEADING_STYLE: PdfStyle = PdfStyle {
    font: "F2",
    size: 12.0,
    leading: 16.0,
    space_after: 3.0,
};
const PDF_BODY_STYLE: PdfStyle = PdfStyle {
    font: "F1",
    size: 11.0,
    leading: 15.0,
    space_after: 12.0,
};
const PDF_TRANSCRIPT_STYLE: PdfStyle = PdfStyle {
    font: "F1",
    size: 11.0,
    leading: 15.0,
    space_after: 0.0,
};

fn encode_winansi(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if (0x20..=0x7E).contains(&code) || (0xA0..=0xFF).contains(&code) {
            out.push(code as u8);
        } else {
            let mapped = match ch {
                '\u{2018}' => Some(0x91),
                '\u{2019}' => Some(0x92),
                '\u{201C}' => Some(0x93),
                '\u{201D}' => Some(0x94),
                '\u{2022}' => Some(0x95),
                '\u{2013}' => Some(0x96),
                '\u{2014}' => Some(0x97),
                '\u{2026}' => Some(0x85),
                '\u{20AC}' => Some(0x80),
                _ => None,
            };
            out.push(mapped.unwrap_or(b'?'));
        }
    }
    out
}

fn pdf_literal(text: &str) -> String {
    let encoded = encode_winansi(text);
    let mut out = String::with_capacity(encoded.len() + 2);
    out.push('(');
    for byte in encoded {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'(' => out.push_str("\\("),
            b')' => out.push_str("\\)"),
            0x20..=0x7E => out.push(byte as char),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "\\{byte:03o}");
            }
        }
    }
    out.push(')');
    out
}

fn estimate_helvetica_width(text: &str, style: PdfStyle) -> f64 {
    let scale = if style.bold() { 1.07 } else { 1.0 };
    let mut total = 0.0;
    for ch in text.chars() {
        let factor = if " ilI1.,;:'!|jtfr()[]".contains(ch) {
            0.34
        } else if "MWmw@#%&—".contains(ch) {
            0.88
        } else if ch.is_uppercase() {
            0.72
        } else {
            0.56
        };
        total += style.size * factor * scale;
    }
    total
}

fn wrap_pdf_paragraph(
    text: &str,
    style: PdfStyle,
    initial_indent: &str,
    subsequent_indent: &str,
) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in text.replace("\r\n", "\n").split('\n') {
        if raw_line.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = initial_indent.to_string();
        for word in raw_line.split_whitespace() {
            let prefix = if current.is_empty()
                || current == initial_indent
                || current == subsequent_indent
            {
                ""
            } else {
                " "
            };
            let candidate = format!("{current}{prefix}{word}");
            if estimate_helvetica_width(&candidate, style) <= PDF_CONTENT_WIDTH {
                current = candidate;
                continue;
            }
            if !current.trim().is_empty() {
                lines.push(current);
                current = format!("{subsequent_indent}{word}");
            } else {
                current = candidate;
            }
            while estimate_helvetica_width(&current, style) > PDF_CONTENT_WIDTH {
                let chars: Vec<char> = current.chars().collect();
                let min_len = subsequent_indent.chars().count() + 1;
                if chars.len() <= min_len {
                    break;
                }
                let mut cut = chars.len() - 1;
                while cut > min_len {
                    let prefix_str: String = chars[..cut].iter().collect();
                    if estimate_helvetica_width(&prefix_str, style) <= PDF_CONTENT_WIDTH {
                        break;
                    }
                    cut -= 1;
                }
                let head: String = chars[..cut].iter().collect();
                let tail: String = chars[cut..].iter().collect();
                lines.push(head);
                current = format!("{subsequent_indent}{tail}");
            }
        }
        if !current.trim().is_empty() {
            lines.push(current);
        }
    }
    lines
}

fn build_pdf_document(page_streams: &[Vec<u8>]) -> Vec<u8> {
    let mut objects: std::collections::BTreeMap<usize, Vec<u8>> = std::collections::BTreeMap::new();
    objects.insert(
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );
    objects.insert(
        4,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );

    let mut kid_refs = Vec::with_capacity(page_streams.len());
    for (idx, stream) in page_streams.iter().enumerate() {
        let page_obj = 5 + 2 * idx;
        let content_obj = 6 + 2 * idx;
        kid_refs.push(format!("{page_obj} 0 R"));
        objects.insert(
            page_obj,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_obj} 0 R >>",
                PDF_PAGE_WIDTH as i32, PDF_PAGE_HEIGHT as i32
            )
            .into_bytes(),
        );
        let mut content = format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes();
        content.extend_from_slice(stream);
        content.extend_from_slice(b"\nendstream");
        objects.insert(content_obj, content);
    }

    objects.insert(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.insert(
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kid_refs.join(" "),
            kid_refs.len()
        )
        .into_bytes(),
    );

    let total_objects = objects.len() + 1;
    let mut output = b"%PDF-1.4\n".to_vec();
    let mut offsets: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();

    for obj_num in 1..total_objects {
        offsets.insert(obj_num, output.len());
        output.extend_from_slice(format!("{obj_num} 0 obj\n").as_bytes());
        output.extend_from_slice(&objects[&obj_num]);
        output.extend_from_slice(b"\nendobj\n");
    }

    let xref_offset = output.len();
    output.extend_from_slice(format!("xref\n0 {total_objects}\n").as_bytes());
    output.extend_from_slice(b"0000000000 65535 f \n");
    for obj_num in 1..total_objects {
        output.extend_from_slice(format!("{:010} 00000 n \n", offsets[&obj_num]).as_bytes());
    }
    output.extend_from_slice(
        format!(
            "trailer\n<< /Size {total_objects} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        )
        .as_bytes(),
    );
    output
}

struct PdfLayout {
    pages: Vec<Vec<String>>,
    y: f64,
}

impl PdfLayout {
    fn new() -> Self {
        Self {
            pages: vec![Vec::new()],
            y: PDF_PAGE_HEIGHT - PDF_MARGIN,
        }
    }

    fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.y = PDF_PAGE_HEIGHT - PDF_MARGIN;
    }

    fn write_lines(&mut self, lines: &[String], style: PdfStyle) {
        for line in lines {
            if line.is_empty() {
                self.y -= style.leading * 0.55;
                if self.y < PDF_MARGIN {
                    self.new_page();
                }
                continue;
            }
            if self.y - style.leading < PDF_MARGIN {
                self.new_page();
            }
            self.y -= style.leading;
            self.pages.last_mut().unwrap().push(format!(
                "BT /{} {} Tf {} {:.2} Td {} Tj ET",
                style.font,
                style.size,
                PDF_MARGIN,
                self.y,
                pdf_literal(line)
            ));
        }
        self.y -= style.space_after;
    }

    fn write_rule(&mut self) {
        if self.y - 14.0 < PDF_MARGIN {
            self.new_page();
        }
        self.y -= 6.0;
        self.pages.last_mut().unwrap().push(format!(
            "0.8 0.8 0.8 RG 0.75 w {PDF_MARGIN} {:.2} m {} {:.2} l S 0 0 0 RG",
            self.y,
            PDF_PAGE_WIDTH - PDF_MARGIN,
            self.y
        ));
        self.y -= 14.0;
    }
}

/// Render a single saved Entry as a readable, multi-page PDF 1.4 document.
pub fn render_entry_pdf(entry: &Entry, day_boundary_hour: u32) -> Vec<u8> {
    let day = journal_day_for(entry.created_at, day_boundary_hour);
    let valence_label = format_valence(entry.mood.valence());
    let mut layout = PdfLayout::new();

    let title_lines = wrap_pdf_paragraph(&entry.title, PDF_TITLE_STYLE, "", "");
    layout.write_lines(&title_lines, PDF_TITLE_STYLE);

    let mut meta_lines = vec![
        format!(
            "Journal Day: {}  |  Created: {}",
            day.format("%Y-%m-%d"),
            format_utc(entry.created_at)
        ),
        format!(
            "Mood: {} ({valence_label})  |  Tags: {}",
            entry.mood.as_str(),
            entry.tags.join(", ")
        ),
    ];
    if let Some(edited) = entry.edited_at {
        meta_lines.insert(1, format!("Edited: {}", format_utc(edited)));
    }
    let mut wrapped_meta = Vec::new();
    for line in &meta_lines {
        wrapped_meta.extend(wrap_pdf_paragraph(line, PDF_META_STYLE, "", ""));
    }
    layout.write_lines(&wrapped_meta, PDF_META_STYLE);
    layout.write_rule();

    if let Some(ref prompt) = entry.prompt {
        layout.write_lines(&["Prompt".to_string()], PDF_HEADING_STYLE);
        let prompt_lines = wrap_pdf_paragraph(prompt, PDF_BODY_STYLE, "", "");
        layout.write_lines(&prompt_lines, PDF_BODY_STYLE);
    }

    layout.write_lines(&["Summary".to_string()], PDF_HEADING_STYLE);
    let summary_lines = wrap_pdf_paragraph(&entry.summary, PDF_BODY_STYLE, "", "");
    layout.write_lines(&summary_lines, PDF_BODY_STYLE);

    if !entry.action_items.is_empty() {
        layout.write_lines(&["Action Items".to_string()], PDF_HEADING_STYLE);
        let mut item_lines = Vec::new();
        for item in &entry.action_items {
            item_lines.extend(wrap_pdf_paragraph(item, PDF_BODY_STYLE, "- ", "  "));
        }
        layout.write_lines(&item_lines, PDF_BODY_STYLE);
    }

    layout.write_lines(&["Transcript".to_string()], PDF_HEADING_STYLE);
    let transcript_lines =
        wrap_pdf_paragraph(&entry.raw_transcript, PDF_TRANSCRIPT_STYLE, "", "");
    layout.write_lines(&transcript_lines, PDF_TRANSCRIPT_STYLE);

    let streams: Vec<Vec<u8>> = layout
        .pages
        .into_iter()
        .map(|cmds| cmds.join("\n").into_bytes())
        .collect();
    build_pdf_document(&streams)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Mood;
    use chrono::NaiveDate;
    use std::io::Read;
    use uuid::Uuid;

    fn sample_entry() -> Entry {
        Entry {
            id: Uuid::parse_str("12345678-1234-4123-8123-123456789abc").unwrap(),
            created_at: DateTime::parse_from_rfc3339("2026-05-10T21:15:00Z")
                .unwrap()
                .with_timezone(&Utc),
            edited_at: None,
            title: "Evening Walk Home".to_string(),
            summary: "Walked home under clear skies and felt grounded.".to_string(),
            mood: Mood::Grateful,
            tags: vec!["walk".into(), "evening".into(), "calm".into()],
            action_items: vec!["Call Mom tomorrow".into()],
            raw_transcript: "I walked home tonight and felt really grateful.".to_string(),
            audio_duration_seconds: 18.2,
            prompt: Some("What went well today?".to_string()),
        }
    }

    fn sample_review() -> WeeklyReview {
        WeeklyReview {
            id: Uuid::parse_str("abcdef01-2345-4678-9abc-def012345678").unwrap(),
            week_start: NaiveDate::from_ymd_opt(2026, 5, 4).unwrap(),
            week_end: NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
            generated_at: DateTime::parse_from_rfc3339("2026-05-11T09:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            is_model_interpretation: true,
            interpretation_label: "Model interpretation".to_string(),
            title: "A Grounded Week".to_string(),
            overview: "You returned often to gratitude for small moments.".to_string(),
            themes: vec!["gratitude".into(), "rest".into()],
            highlights: vec!["The evening walk home".into()],
            open_threads: vec!["Calling Mom".into()],
            source_entry_ids: vec![
                Uuid::parse_str("12345678-1234-4123-8123-123456789abc").unwrap(),
            ],
            source_entry_count: 1,
            source_fingerprint: "f".repeat(64),
            outdated: false,
            outdated_at: None,
        }
    }

    #[test]
    fn json_export_includes_prompt_and_saved_weekly_reviews() {
        let entry = sample_entry();
        let review = sample_review();
        let bytes = render_json_export(
            std::slice::from_ref(&entry),
            std::slice::from_ref(&review),
            4,
            Utc::now(),
        );
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["schema_version"], 2);
        assert_eq!(parsed["entries"][0]["prompt"], "What went well today?");
        assert_eq!(parsed["weekly_review_count"], 1);
        let exported = &parsed["weekly_reviews"][0];
        assert_eq!(exported["week_start"], "2026-05-04");
        assert_eq!(exported["week_end"], "2026-05-10");
        assert_eq!(exported["title"], "A Grounded Week");
        assert_eq!(exported["is_model_interpretation"], true);
        assert_eq!(exported["interpretation_label"], "Model interpretation");
        assert_eq!(exported["themes"], serde_json::json!(["gratitude", "rest"]));
        assert_eq!(
            exported["source_entry_ids"],
            serde_json::json!(["12345678-1234-4123-8123-123456789abc"])
        );
    }

    #[test]
    fn json_export_orders_weekly_reviews_chronologically() {
        let mut later = sample_review();
        later.week_start = NaiveDate::from_ymd_opt(2026, 5, 11).unwrap();
        later.week_end = NaiveDate::from_ymd_opt(2026, 5, 17).unwrap();
        let earlier = sample_review();
        let bytes = render_json_export(&[], &[later, earlier], 4, Utc::now());
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["entry_count"], 0);
        assert_eq!(parsed["weekly_reviews"][0]["week_start"], "2026-05-04");
        assert_eq!(parsed["weekly_reviews"][1]["week_start"], "2026-05-11");
    }

    #[test]
    fn markdown_export_renders_prompt_apart_from_transcript_and_labels_weekly_reviews() {
        let entry = sample_entry();
        let review = sample_review();
        let md = String::from_utf8(render_markdown_export(
            std::slice::from_ref(&entry),
            std::slice::from_ref(&review),
            4,
        ))
        .unwrap();

        let prompt_at = md.find("## Prompt\n\nWhat went well today?").unwrap();
        let transcript_at = md
            .find("## Transcript\n\nI walked home tonight and felt really grateful.")
            .unwrap();
        assert!(prompt_at < transcript_at);

        let reviews_at = md.find("# Weekly Reviews").unwrap();
        assert!(reviews_at > transcript_at);
        assert!(md.contains("## A Grounded Week"));
        assert!(md.contains("**Week:** 2026-05-04 – 2026-05-10"));
        assert!(md.contains("> **Model interpretation** — generated from 1 Entry"));
        assert!(md.contains("### Overview\n\nYou returned often to gratitude for small moments."));
        assert!(md.contains("### Themes\n\n- gratitude\n- rest"));
        assert!(md.contains("### Highlights\n\n- The evening walk home"));
        assert!(md.contains("### Open Threads\n\n- Calling Mom"));
    }

    #[test]
    fn markdown_export_flags_outdated_weekly_reviews_and_handles_reviews_without_entries() {
        let mut review = sample_review();
        review.outdated = true;
        let md = String::from_utf8(render_markdown_export(&[], &[review], 4)).unwrap();
        assert!(md.contains("No saved Entries."));
        assert!(md.contains("# Weekly Reviews"));
        assert!(md.contains("Outdated: source Entries changed after this Weekly Review was generated."));
    }

    #[test]
    fn zip_export_bundles_entries_with_prompts_and_labelled_weekly_reviews() {
        let entry = sample_entry();
        let review = sample_review();
        let zip_bytes = render_markdown_zip_export(
            std::slice::from_ref(&entry),
            std::slice::from_ref(&review),
            4,
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
        assert_eq!(archive.len(), 2);

        let mut entry_text = String::new();
        archive
            .by_name("2026-05-10_evening-walk-home_12345678.md")
            .unwrap()
            .read_to_string(&mut entry_text)
            .unwrap();
        assert!(entry_text.contains("## Prompt\n\nWhat went well today?"));
        assert!(
            entry_text.contains("## Transcript\n\nI walked home tonight and felt really grateful.")
        );

        let mut review_text = String::new();
        archive
            .by_name("weekly-reviews/2026-05-04_weekly-review.md")
            .unwrap()
            .read_to_string(&mut review_text)
            .unwrap();
        assert!(
            review_text.starts_with(
                "---\nid: abcdef01-2345-4678-9abc-def012345678\ntype: weekly_review\n"
            )
        );
        assert!(review_text.contains("is_model_interpretation: true"));
        assert!(review_text.contains("interpretation_label: \"Model interpretation\""));
        assert!(
            review_text.contains("source_entry_ids:\n  - 12345678-1234-4123-8123-123456789abc")
        );
        assert!(review_text.contains("# A Grounded Week"));
        assert!(review_text.contains("> **Model interpretation** — generated from 1 Entry"));
        assert!(review_text.contains("## Themes\n\n- gratitude\n- rest"));
    }

    #[test]
    fn single_entry_text_and_pdf_include_prompt_before_verbatim_transcript() {
        let entry = sample_entry();

        let txt = render_entry_text(&entry, 4);
        let prompt_at = txt.find("Prompt\nWhat went well today?").unwrap();
        let transcript_at = txt
            .find("Transcript\nI walked home tonight and felt really grateful.\n")
            .unwrap();
        assert!(prompt_at < transcript_at);
        assert!(txt.ends_with("Transcript\nI walked home tonight and felt really grateful.\n"));

        let pdf = String::from_utf8_lossy(&render_entry_pdf(&entry, 4)).into_owned();
        let prompt_heading = pdf.find("(Prompt) Tj").unwrap();
        let prompt_body = pdf.find("(What went well today?) Tj").unwrap();
        let transcript_heading = pdf.find("(Transcript) Tj").unwrap();
        let transcript_body = pdf
            .find("(I walked home tonight and felt really grateful.) Tj")
            .unwrap();
        assert!(prompt_heading < prompt_body);
        assert!(prompt_body < transcript_heading);
        assert!(transcript_heading < transcript_body);
    }

    #[test]
    fn single_entry_exports_omit_prompt_section_when_entry_has_no_prompt() {
        let mut entry = sample_entry();
        entry.prompt = None;

        assert!(!render_entry_text(&entry, 4).contains("Prompt\n"));
        assert!(!render_entry_markdown(&entry, 4).contains("## Prompt"));
        let pdf = String::from_utf8_lossy(&render_entry_pdf(&entry, 4)).into_owned();
        assert!(!pdf.contains("(Prompt) Tj"));

        let json: serde_json::Value =
            serde_json::from_slice(&render_entry_json(&entry, 4)).unwrap();
        assert!(json["prompt"].is_null());
    }

    #[test]
    fn single_entry_markdown_and_json_include_prompt() {
        let entry = sample_entry();
        let md = render_entry_markdown(&entry, 4);
        let prompt_at = md.find("## Prompt\n\nWhat went well today?").unwrap();
        assert!(prompt_at < md.find("## Transcript").unwrap());
        let json: serde_json::Value =
            serde_json::from_slice(&render_entry_json(&entry, 4)).unwrap();
        assert_eq!(json["prompt"], "What went well today?");
        assert_eq!(json["raw_transcript"], "I walked home tonight and felt really grateful.");
    }

    #[test]
    fn renders_json_markdown_zip_text_and_pdf_exports() {
        let entry = sample_entry();
        let now = Utc::now();

        let json_bytes = render_json_export(std::slice::from_ref(&entry), &[], 4, now);
        let parsed: serde_json::Value = serde_json::from_slice(&json_bytes).unwrap();
        assert_eq!(parsed["schema_version"], 2);
        assert_eq!(parsed["entry_count"], 1);
        assert_eq!(parsed["entries"][0]["title"], "Evening Walk Home");

        let md = String::from_utf8(render_markdown_export(std::slice::from_ref(&entry), &[], 4))
            .unwrap();
        assert!(md.contains("# Evening Walk Home"));
        assert!(md.contains("## Transcript"));
        assert!(md.contains("I walked home tonight"));

        let zip_bytes = render_markdown_zip_export(std::slice::from_ref(&entry), &[], 4).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut zipped = archive.by_index(0).unwrap();
        assert!(zipped.name().ends_with("_evening-walk-home_12345678.md"));
        let mut zipped_text = String::new();
        zipped.read_to_string(&mut zipped_text).unwrap();
        assert!(zipped_text.contains("mood: grateful"));
        assert!(zipped_text.contains("# Evening Walk Home"));

        let txt = render_entry_text(&entry, 4);
        assert!(txt.contains("Evening Walk Home"));
        assert!(txt.contains("Action Items\n- Call Mom tomorrow"));

        let pdf = render_entry_pdf(&entry, 4);
        let pdf_str = String::from_utf8_lossy(&pdf);
        assert!(pdf_str.starts_with("%PDF-1.4\n"));
        assert!(pdf_str.contains("Evening Walk Home"));
        assert!(pdf_str.contains("%%EOF"));
    }
}
