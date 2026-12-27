//! Deterministic ruled-table grid extraction from OCR word geometry and grayscale rule pixels.
//! Shared by native and Tauri renderers; no file, network, UI or OS access.
use crate::ocr_layout::{safe_text, Recognition, Word, MAX_PIXELS, MAX_TEXT, MAX_WORDS};

const MAX_CELLS: usize = 4096;
const MAX_COLUMNS: usize = 32;
const MAX_ROWS: usize = 256;
const MIN_CELL: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub colspan: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub rows: usize,
    pub columns: usize,
    pub cells: Vec<Cell>,
}

impl Table {
    /// Tab-separated rows; covered span columns stay empty and formula-like text is prefixed.
    pub fn tsv(&self) -> String {
        let mut lines = Vec::with_capacity(self.rows);
        for row in 0..self.rows {
            let mut fields = vec![String::new(); self.columns];
            let mut next = 0;
            for cell in self.row_cells(row) {
                if cell.column < next || cell.column >= self.columns {
                    continue;
                }
                fields[cell.column] = guard_formula(&cell.text);
                next = cell.column.saturating_add(cell.colspan.max(1));
            }
            lines.push(fields.join("\t"));
        }
        lines.join("\n")
    }

    /// `<table>` fragment with escaped text, colspan attributes and formula-like text prefixed.
    pub fn html(&self) -> String {
        let mut html = String::from("<table>");
        for row in 0..self.rows {
            html.push_str("<tr>");
            let mut next = 0;
            for cell in self.row_cells(row) {
                if cell.column < next || cell.column >= self.columns {
                    continue;
                }
                while next < cell.column {
                    html.push_str("<td></td>");
                    next += 1;
                }
                let span = cell.colspan.max(1).min(self.columns - cell.column);
                if span > 1 {
                    html.push_str("<td colspan=\"");
                    html.push_str(&span.to_string());
                    html.push_str("\">");
                } else {
                    html.push_str("<td>");
                }
                html.push_str(&escape_html(&guard_formula(&cell.text)));
                html.push_str("</td>");
                next = cell.column + span;
            }
            while next < self.columns {
                html.push_str("<td></td>");
                next += 1;
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        html
    }

    fn row_cells(&self, row: usize) -> Vec<&Cell> {
        let mut cells: Vec<&Cell> = self.cells.iter().filter(|cell| cell.row == row).collect();
        cells.sort_by_key(|cell| cell.column);
        cells
    }
}

/// Neutralize control characters and spreadsheet formula prefixes in exported cell text.
fn guard_formula(text: &str) -> String {
    let cleaned: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    // Preserve signed amounts only when every character belongs to a decimal literal.
    if let Some(amount) = cleaned.strip_prefix('-') {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if digits(amount) || amount.split_once('.').is_some_and(|(a, b)| digits(a) && digits(b)) {
            return cleaned;
        }
    }
    let trimmed = cleaned.trim_start();
    if matches!(trimmed.as_bytes().first().copied(), Some(b'=' | b'+' | b'-' | b'@')) {
        let mut guarded = String::with_capacity(cleaned.len() + 1);
        guarded.push('\'');
        guarded.push_str(&cleaned);
        return guarded;
    }
    cleaned
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

#[derive(Clone, Copy)]
struct Band {
    start: usize,
    end: usize,
}

impl Band {
    fn center(self) -> f32 {
        (self.start + self.end) as f32 / 2.0
    }

    fn width(self) -> usize {
        self.end - self.start + 1
    }
}

fn valid_word(word: &Word, width: u32, height: u32) -> bool {
    !word.text.trim().is_empty()
        && [word.x, word.y, word.width, word.height].iter().all(|value| value.is_finite())
        && word.width > 0.0
        && word.height > 0.0
        && word.x >= 0.0
        && word.y >= 0.0
        && word.x + word.width <= width as f32
        && word.y + word.height <= height as f32
}

fn longest_run(dark: &impl Fn(usize, usize) -> bool, x: usize, y0: usize, y1: usize) -> usize {
    let (mut best, mut run) = (0usize, 0usize);
    for y in y0..y1 {
        if dark(x, y) {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// Extract a ruled table when the image has an unambiguous grid and every word fits its cells.
pub fn ruled_table(doc: &Recognition, gray: &[u8]) -> Option<Table> {
    let (width, height) = (doc.width as usize, doc.height as usize);
    if doc.width == 0
        || doc.height == 0
        || doc.width > 4096
        || doc.height > 4096
        || u64::from(doc.width) * u64::from(doc.height) > MAX_PIXELS
        || doc.words.is_empty()
        || doc.words.len() > MAX_WORDS
        || gray.len() != width.checked_mul(height)?
        || !safe_text(&doc.text)
    {
        return None;
    }

    let mut rendered = String::new();
    for word in &doc.words {
        if !valid_word(word, doc.width, doc.height) {
            return None;
        }
        if rendered.len().saturating_add(word.text.len()).saturating_add(1) > MAX_TEXT {
            return None;
        }
        rendered.push_str(&word.text);
        rendered.push(' ');
    }
    if !safe_text(&rendered) {
        return None;
    }

    let (mut min, mut max) = (255u8, 0u8);
    for &value in gray {
        min = min.min(value);
        max = max.max(value);
    }
    if max - min < 32 {
        return None;
    }
    let threshold = min as u16 + (max - min) as u16 * 55 / 100;
    let dark = |x: usize, y: usize| gray[y * width + x] as u16 <= threshold;

    let min_span = (width / 8).max(8);
    let mut row_span: Vec<Option<(usize, usize)>> = vec![None; height];
    for y in 0..height {
        let (mut best_len, mut best) = (0usize, (0usize, 0usize));
        let mut x = 0;
        while x < width {
            if !dark(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            let mut end = x;
            x += 1;
            while x < width {
                if dark(x, y) {
                    end = x;
                    x += 1;
                } else if x + 1 < width && dark(x + 1, y) {
                    x += 1;
                } else {
                    break;
                }
            }
            let len = end - start + 1;
            if len > best_len {
                best_len = len;
                best = (start, end);
            }
        }
        if best_len >= min_span {
            row_span[y] = Some(best);
        }
    }

    let mut h_bands: Vec<Band> = Vec::new();
    let mut h_ranges: Vec<(usize, usize)> = Vec::new();
    let mut y = 0;
    while y < height {
        let Some((mut x0, mut x1)) = row_span[y] else {
            y += 1;
            continue;
        };
        let start = y;
        let mut end = y;
        y += 1;
        while y < height {
            let Some((a, b)) = row_span[y] else {
                break;
            };
            end = y;
            x0 = x0.min(a);
            x1 = x1.max(b);
            y += 1;
        }
        h_bands.push(Band { start, end });
        h_ranges.push((x0, x1));
    }

    if h_bands.len() < 2 {
        return None;
    }
    let rows = h_bands.len() - 1;
    if rows > MAX_ROWS {
        return None;
    }
    let max_line = (width.min(height) / 50).max(5).min(16);
    if h_bands.iter().any(|band| band.width() > max_line) {
        return None;
    }
    let tol_x = (width / 20).max(4);
    let (rx0, rx1) = h_ranges[0];
    if h_ranges.iter().any(|&(a, b)| a.abs_diff(rx0) > tol_x || b.abs_diff(rx1) > tol_x) {
        return None;
    }
    for i in 0..rows {
        let y0 = h_bands[i].end + 1;
        let y1 = h_bands[i + 1].start;
        if y1 <= y0 || y1 - y0 < MIN_CELL {
            return None;
        }
    }

    let min_x = rx0.saturating_sub(2);
    let max_x = rx1.min(width - 1);
    let mut candidate = vec![false; width];
    for x in min_x..=max_x {
        for i in 0..rows {
            let y0 = h_bands[i].end + 1;
            let y1 = h_bands[i + 1].start;
            if longest_run(&dark, x, y0, y1) * 4 >= (y1 - y0) * 3 {
                candidate[x] = true;
                break;
            }
        }
    }

    let mut v_bands: Vec<Band> = Vec::new();
    let mut x = min_x;
    while x <= max_x {
        if !candidate[x] {
            x += 1;
            continue;
        }
        let start = x;
        let mut end = x;
        x += 1;
        while x <= max_x && candidate[x] {
            end = x;
            x += 1;
        }
        v_bands.push(Band { start, end });
    }
    if v_bands.len() < 3 {
        return None;
    }
    let columns = v_bands.len() - 1;
    if columns > MAX_COLUMNS || rows.saturating_mul(columns) > MAX_CELLS {
        return None;
    }
    if v_bands.iter().any(|band| band.width() > max_line) {
        return None;
    }
    for pair in v_bands.windows(2) {
        if pair[1].start.saturating_sub(pair[0].end) < MIN_CELL {
            return None;
        }
    }
    if (v_bands[0].center() - rx0 as f32).abs() > tol_x as f32
        || (v_bands[columns].center() - rx1 as f32).abs() > tol_x as f32
    {
        return None;
    }

    let centers: Vec<f32> = v_bands.iter().map(|band| band.center()).collect();
    let mut presence: Vec<Vec<bool>> = Vec::with_capacity(rows);
    for i in 0..rows {
        let y0 = h_bands[i].end + 1;
        let y1 = h_bands[i + 1].start;
        let len = y1 - y0;
        let mut present = Vec::with_capacity(columns + 1);
        for band in &v_bands {
            let mut best = 0usize;
            for x in band.start..=band.end {
                best = best.max(longest_run(&dark, x, y0, y1));
            }
            present.push(best * 4 >= len * 3);
        }
        if !present[0] || !present[columns] {
            return None;
        }
        presence.push(present);
    }

    let mut row_groups: Vec<Vec<(usize, usize)>> = Vec::with_capacity(rows);
    for present in &presence {
        let mut groups = Vec::new();
        let mut start = 0;
        for j in 1..=columns {
            if present[j] {
                groups.push((start, j - start));
                start = j;
            }
        }
        row_groups.push(groups);
    }

    let mut collected: Vec<Vec<Vec<(f32, String)>>> =
        row_groups.iter().map(|groups| vec![Vec::new(); groups.len()]).collect();
    let mut used_words = 0usize;
    for word in &doc.words {
        let cx = word.x + word.width / 2.0;
        let cy = word.y + word.height / 2.0;
        if cx < centers[0] || cx > centers[columns] || cy < h_bands[0].center() || cy > h_bands[rows].center() {
            continue;
        }
        let row = (0..rows).find(|&i| cy > h_bands[i].center() && cy < h_bands[i + 1].center())?;
        for band in &h_bands {
            if word.y < band.end as f32 + 0.01 && word.y + word.height > band.start as f32 - 0.01 {
                return None;
            }
        }
        let present = &presence[row];
        for (j, band) in v_bands.iter().enumerate() {
            if present[j] && word.x < band.center() && word.x + word.width > band.center() {
                return None;
            }
        }
        let column = (0..columns).find(|&k| cx > centers[k] && cx < centers[k + 1])?;
        let group = row_groups[row]
            .iter()
            .position(|&(start, span)| column >= start && column < start + span)?;
        let text = word.text.replace(['\t', '\r', '\n'], " ");
        collected[row][group].push((word.x, text.trim().to_string()));
        used_words += 1;
    }
    if used_words == 0 {
        return None;
    }

    let mut cells = Vec::with_capacity(rows * columns);
    let mut total = 0usize;
    for row in 0..rows {
        for (index, &(column, colspan)) in row_groups[row].iter().enumerate() {
            let mut entries = std::mem::take(&mut collected[row][index]);
            entries.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut text = String::new();
            for (i, (_, part)) in entries.into_iter().enumerate() {
                if i > 0 {
                    text.push(' ');
                }
                text.push_str(&part);
            }
            total = total.checked_add(text.len())?;
            if total > MAX_TEXT {
                return None;
            }
            cells.push(Cell { row, column, colspan, text });
        }
    }

    Some(Table { rows, columns, cells })
}
