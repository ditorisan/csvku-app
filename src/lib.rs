use csv::{ByteRecord, ReaderBuilder, WriterBuilder};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const NUMERIC_SAMPLE_LIMIT: usize = 256;

#[derive(Deserialize)]
pub struct FilterRule {
    pub col_index: usize,
    pub operator: String,
    pub value: String,
}

#[derive(Serialize)]
struct MetadataResponse<'a> {
    total_rows: usize,
    total_columns: usize,
    delimiter: &'a str,
    delimiter_label: &'a str,
    headers: &'a [String],
}

#[derive(Serialize)]
struct PageResponse<'a> {
    page: usize,
    page_size: usize,
    total_filtered: usize,
    total_pages: usize,
    start_index: usize,
    end_index: usize,
    rows: Vec<&'a [String]>,
}

enum PreparedText {
    Ascii(Vec<u8>),
    Unicode(String),
}

enum CompiledOp {
    Contains(PreparedText),
    NotContains(PreparedText),
    Equals(PreparedText),
    StartsWith(PreparedText),
    Gt(f64),
    Lt(f64),
    Gte(f64),
    Lte(f64),
    AlwaysFalse,
}

struct CompiledRule {
    col_index: usize,
    op: CompiledOp,
}

#[wasm_bindgen]
pub struct CsvEngine {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    filtered_indices: Vec<usize>,
    delimiter: u8,
}

#[wasm_bindgen]
impl CsvEngine {
    /// Parses raw CSV bytes into Wasm memory.
    /// Automatically strips UTF-8 BOM and detects delimiter (`,` or `;`) from the first line.
    #[wasm_bindgen(constructor)]
    pub fn new(raw_bytes: &[u8]) -> Result<CsvEngine, JsValue> {
        let data = strip_utf8_bom(raw_bytes);
        if data.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(JsValue::from_str(
                "File CSV kosong atau tidak memiliki data header.",
            ));
        }

        let delimiter = detect_delimiter(data);
        let mut reader = ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(true)
            .flexible(true)
            .from_reader(data);

        let header_record = reader
            .byte_headers()
            .map_err(|e| JsValue::from_str(&format!("Gagal membaca header CSV: {}", e)))?;

        if header_record.is_empty() {
            return Err(JsValue::from_str("Header CSV tidak ditemukan."));
        }

        let headers: Vec<String> = header_record
            .iter()
            .map(|field| String::from_utf8_lossy(field).into_owned())
            .collect();
        let col_count = headers.len();

        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut record = ByteRecord::new();

        while reader
            .read_byte_record(&mut record)
            .map_err(|e| JsValue::from_str(&format!("Gagal mem-parsing baris CSV: {}", e)))?
        {
            let mut row = Vec::with_capacity(col_count);
            for field in record.iter() {
                row.push(String::from_utf8_lossy(field).into_owned());
            }
            // Pad ragged rows so every cell index up to col_count is predictable.
            while row.len() < col_count {
                row.push(String::new());
            }
            rows.push(row);
        }

        let filtered_indices: Vec<usize> = (0..rows.len()).collect();

        Ok(CsvEngine {
            headers,
            rows,
            filtered_indices,
            delimiter,
        })
    }

    /// Returns dataset metadata as a JSON string wrapped in JsValue.
    pub fn get_metadata(&self) -> JsValue {
        let (delimiter_str, delimiter_label) = if self.delimiter == b';' {
            (";", "Titik Koma (;)")
        } else {
            (",", "Koma (,)")
        };

        let meta = MetadataResponse {
            total_rows: self.rows.len(),
            total_columns: self.headers.len(),
            delimiter: delimiter_str,
            delimiter_label,
            headers: &self.headers,
        };

        serialize_to_js_value(&meta)
    }

    /// Filters `filtered_indices` case-insensitively across all columns.
    /// Passing an empty or whitespace-only query resets the filter to all rows.
    pub fn apply_search(&mut self, query: String) {
        let _ = self.apply_filters_impl(&query, "[]", "AND");
    }

    /// Applies a global case-insensitive keyword filter combined with multi-column rules.
    ///
    /// - `rules_json`: JSON array of `{ col_index, operator, value }`. Rules with empty `value` are ignored.
    /// - `logic_mode`: `"OR"` (at least one rule matches) or `"AND"` (default; all rules must match).
    /// - Non-empty `global_query` must always match at least one column in addition to the rule group.
    pub fn apply_filters(
        &mut self,
        global_query: String,
        rules_json: String,
        logic_mode: String,
    ) -> Result<(), JsValue> {
        self.apply_filters_impl(&global_query, &rules_json, &logic_mode)
            .map_err(|msg| JsValue::from_str(&msg))
    }

    /// Sorts `filtered_indices` by the given column index.
    /// Automatically detects numeric vs text columns from non-empty sampled values.
    /// Empty cells always sort to the end regardless of direction.
    pub fn sort_by_column(&mut self, col_index: usize, ascending: bool) {
        if col_index >= self.headers.len() || self.filtered_indices.len() <= 1 {
            return;
        }

        let is_numeric = self.is_column_numeric(col_index);

        if is_numeric {
            // Pre-compute numeric keys once to avoid re-parsing strings during O(n log n) comparisons.
            let mut keyed: Vec<(usize, Option<f64>)> = self
                .filtered_indices
                .iter()
                .map(|&idx| {
                    let val = self.rows[idx]
                        .get(col_index)
                        .and_then(|s| parse_finite_f64(s));
                    (idx, val)
                })
                .collect();

            keyed.sort_by(|a, b| match (a.1, b.1) {
                (Some(x), Some(y)) => {
                    let ord = x.total_cmp(&y);
                    if ascending { ord } else { ord.reverse() }
                }
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            });

            self.filtered_indices.clear();
            self.filtered_indices
                .extend(keyed.into_iter().map(|(idx, _)| idx));
        } else {
            let rows = &self.rows;
            self.filtered_indices.sort_by(|&a_idx, &b_idx| {
                let a = rows[a_idx]
                    .get(col_index)
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();
                let b = rows[b_idx]
                    .get(col_index)
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();

                match (a.is_empty(), b.is_empty()) {
                    (false, true) => std::cmp::Ordering::Less,
                    (true, false) => std::cmp::Ordering::Greater,
                    (true, true) => std::cmp::Ordering::Equal,
                    (false, false) => {
                        let ord = cmp_ignore_case(a, b);
                        if ascending { ord } else { ord.reverse() }
                    }
                }
            });
        }
    }

    /// Returns a JSON string containing only the rows for the active 1-indexed page
    /// along with pagination metadata and total filtered row count.
    pub fn get_page(&self, page: usize, page_size: usize) -> JsValue {
        let size = if page_size == 0 { 25 } else { page_size };
        let total_filtered = self.filtered_indices.len();
        let total_pages = if total_filtered == 0 {
            1
        } else {
            (total_filtered + size - 1) / size
        };

        let safe_page = page.max(1).min(total_pages);
        let start_index = if total_filtered == 0 {
            0
        } else {
            (safe_page - 1) * size
        };
        let end_index = (start_index + size).min(total_filtered);

        let page_rows: Vec<&[String]> = self.filtered_indices[start_index..end_index]
            .iter()
            .map(|&row_idx| self.rows[row_idx].as_slice())
            .collect();

        let response = PageResponse {
            page: safe_page,
            page_size: size,
            total_filtered,
            total_pages,
            start_index,
            end_index,
            rows: page_rows,
        };

        serialize_to_js_value(&response)
    }

    /// Exports only the currently filtered rows (with header) back to a valid CSV string
    /// using the detected delimiter.
    pub fn export_filtered_csv(&self) -> String {
        let estimated_capacity = (self.filtered_indices.len() + 1) * self.headers.len().max(1) * 12;
        let mut writer = WriterBuilder::new()
            .delimiter(self.delimiter)
            .from_writer(Vec::with_capacity(estimated_capacity));

        let _ = writer.write_record(&self.headers);
        for &row_idx in &self.filtered_indices {
            if let Some(row) = self.rows.get(row_idx) {
                let _ = writer.write_record(row);
            }
        }

        let _ = writer.flush();
        match writer.into_inner() {
            Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
            Err(_) => String::new(),
        }
    }
}

impl CsvEngine {
    fn apply_filters_impl(
        &mut self,
        global_query: &str,
        rules_json: &str,
        logic_mode: &str,
    ) -> Result<(), String> {
        let trimmed_global = global_query.trim();
        let compiled_global = if trimmed_global.is_empty() {
            None
        } else {
            Some(PreparedText::new(trimmed_global))
        };

        let parsed_rules: Vec<FilterRule> = if rules_json.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(rules_json)
                .map_err(|err| format!("Format rules_json filter tidak valid: {}", err))?
        };

        let compiled_rules: Vec<CompiledRule> = parsed_rules
            .into_iter()
            .filter_map(|rule| compile_rule(rule, self.headers.len()))
            .collect();

        self.filtered_indices.clear();

        if compiled_global.is_none() && compiled_rules.is_empty() {
            self.filtered_indices.extend(0..self.rows.len());
            return Ok(());
        }

        let is_or = logic_mode.trim().eq_ignore_ascii_case("OR");

        for (idx, row) in self.rows.iter().enumerate() {
            if let Some(ref global_needle) = compiled_global {
                let global_match = row
                    .iter()
                    .any(|cell| global_needle.is_contained_in(cell));
                if !global_match {
                    continue;
                }
            }

            if !compiled_rules.is_empty() {
                let rules_match = if is_or {
                    compiled_rules.iter().any(|rule| eval_rule(row, rule))
                } else {
                    compiled_rules.iter().all(|rule| eval_rule(row, rule))
                };
                if !rules_match {
                    continue;
                }
            }

            self.filtered_indices.push(idx);
        }

        Ok(())
    }

    fn is_column_numeric(&self, col_index: usize) -> bool {
        let mut sampled = 0usize;
        for &idx in &self.filtered_indices {
            let cell = self.rows[idx]
                .get(col_index)
                .map(String::as_str)
                .unwrap_or("")
                .trim();
            if cell.is_empty() {
                continue;
            }
            if parse_finite_f64(cell).is_none() {
                return false;
            }
            sampled += 1;
            if sampled >= NUMERIC_SAMPLE_LIMIT {
                break;
            }
        }
        sampled > 0
    }
}

impl PreparedText {
    fn new(raw: &str) -> Self {
        if raw.is_ascii() {
            PreparedText::Ascii(raw.bytes().map(|b| b.to_ascii_lowercase()).collect())
        } else {
            PreparedText::Unicode(raw.to_lowercase())
        }
    }

    fn is_contained_in(&self, cell: &str) -> bool {
        match self {
            PreparedText::Ascii(needle) => contains_ascii_ignore_case(cell.as_bytes(), needle),
            PreparedText::Unicode(needle) => cell.to_lowercase().contains(needle.as_str()),
        }
    }

    fn equals_trimmed(&self, cell: &str) -> bool {
        let trimmed = cell.trim();
        match self {
            PreparedText::Ascii(needle) => eq_ascii_ignore_case(trimmed.as_bytes(), needle),
            PreparedText::Unicode(needle) => trimmed.to_lowercase() == *needle,
        }
    }

    fn starts_trimmed(&self, cell: &str) -> bool {
        let trimmed = cell.trim();
        match self {
            PreparedText::Ascii(needle) => starts_with_ascii_ignore_case(trimmed.as_bytes(), needle),
            PreparedText::Unicode(needle) => trimmed.to_lowercase().starts_with(needle.as_str()),
        }
    }
}

fn compile_rule(rule: FilterRule, col_count: usize) -> Option<CompiledRule> {
    let trimmed_val = rule.value.trim();
    if trimmed_val.is_empty() {
        return None;
    }

    if rule.col_index >= col_count {
        return Some(CompiledRule {
            col_index: rule.col_index,
            op: CompiledOp::AlwaysFalse,
        });
    }

    let op = match rule.operator.trim() {
        "contains" => CompiledOp::Contains(PreparedText::new(trimmed_val)),
        "not_contains" => CompiledOp::NotContains(PreparedText::new(trimmed_val)),
        "equals" => CompiledOp::Equals(PreparedText::new(trimmed_val)),
        "starts_with" => CompiledOp::StartsWith(PreparedText::new(trimmed_val)),
        "gt" => parse_filter_f64(trimmed_val)
            .map(CompiledOp::Gt)
            .unwrap_or(CompiledOp::AlwaysFalse),
        "lt" => parse_filter_f64(trimmed_val)
            .map(CompiledOp::Lt)
            .unwrap_or(CompiledOp::AlwaysFalse),
        "gte" => parse_filter_f64(trimmed_val)
            .map(CompiledOp::Gte)
            .unwrap_or(CompiledOp::AlwaysFalse),
        "lte" => parse_filter_f64(trimmed_val)
            .map(CompiledOp::Lte)
            .unwrap_or(CompiledOp::AlwaysFalse),
        _ => CompiledOp::AlwaysFalse,
    };

    Some(CompiledRule {
        col_index: rule.col_index,
        op,
    })
}

fn eval_rule(row: &[String], rule: &CompiledRule) -> bool {
    let cell = row.get(rule.col_index).map(String::as_str).unwrap_or("");
    match &rule.op {
        CompiledOp::Contains(needle) => needle.is_contained_in(cell),
        CompiledOp::NotContains(needle) => !needle.is_contained_in(cell),
        CompiledOp::Equals(needle) => needle.equals_trimmed(cell),
        CompiledOp::StartsWith(needle) => needle.starts_trimmed(cell),
        CompiledOp::Gt(target) => parse_filter_f64(cell).map_or(false, |v| v > *target),
        CompiledOp::Lt(target) => parse_filter_f64(cell).map_or(false, |v| v < *target),
        CompiledOp::Gte(target) => parse_filter_f64(cell).map_or(false, |v| v >= *target),
        CompiledOp::Lte(target) => parse_filter_f64(cell).map_or(false, |v| v <= *target),
        CompiledOp::AlwaysFalse => false,
    }
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(UTF8_BOM) {
        &bytes[UTF8_BOM.len()..]
    } else {
        bytes
    }
}

/// Counts unquoted `,` and `;` in the first line to determine the delimiter.
fn detect_delimiter(bytes: &[u8]) -> u8 {
    let mut commas = 0usize;
    let mut semicolons = 0usize;
    let mut in_quotes = false;

    for &b in bytes {
        match b {
            b'"' => in_quotes = !in_quotes,
            b',' if !in_quotes => commas += 1,
            b';' if !in_quotes => semicolons += 1,
            b'\n' | b'\r' if !in_quotes => break,
            _ => {}
        }
    }

    if semicolons > commas {
        b';'
    } else {
        b','
    }
}

fn parse_finite_f64(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

/// Parses numeric strings for filter comparisons.
/// Safely handles whitespace, currency symbols/prefixes/suffixes (e.g. `Rp`, `$`, `IDR`, `USD`, `€`),
/// accounting negatives (`($1,200.50)`), US/ID thousand & decimal separators, and rejects `NaN`/`inf`.
fn parse_filter_f64(s: &str) -> Option<f64> {
    let mut trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut is_negative = false;
    if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.len() >= 2 {
        is_negative = true;
        trimmed = trimmed[1..trimmed.len() - 1].trim();
        if trimmed.is_empty() {
            return None;
        }
    }

    if let Some((sign, rest)) = strip_leading_sign(trimmed) {
        if sign < 0 {
            is_negative = !is_negative;
        }
        trimmed = rest.trim_start();
    }

    let (had_prefix_currency, is_idr, after_prefix) = strip_currency_prefix(trimmed);
    trimmed = after_prefix.trim_start();

    if let Some((sign, rest)) = strip_leading_sign(trimmed) {
        if sign < 0 {
            is_negative = !is_negative;
        }
        trimmed = rest.trim_start();
    }

    let (had_suffix_currency, is_idr_suffix, after_suffix) = strip_currency_suffix(trimmed);
    let is_idr_currency = is_idr || is_idr_suffix;
    let _has_currency = had_prefix_currency || had_suffix_currency;
    trimmed = after_suffix.trim();

    if trimmed.is_empty() {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower == "nan" || lower == "inf" || lower == "infinity" {
        return None;
    }

    let normalized = normalize_numeric_str(trimmed, is_idr_currency)?;
    let parsed = normalized.parse::<f64>().ok()?;
    if !parsed.is_finite() {
        return None;
    }

    let value = if is_negative { -parsed } else { parsed };
    if value.is_finite() {
        Some(value)
    } else {
        None
    }
}

fn strip_leading_sign(s: &str) -> Option<(i8, &str)> {
    if let Some(rest) = s.strip_prefix('-') {
        Some((-1, rest))
    } else if let Some(rest) = s.strip_prefix('\u{2212}') {
        Some((-1, rest))
    } else if let Some(rest) = s.strip_prefix('+') {
        Some((1, rest))
    } else {
        None
    }
}

const CURRENCY_SYMBOLS: &[&str] = &["$", "€", "£", "¥", "₹", "₩", "₱", "฿"];
const CURRENCY_CODES: &[&str] = &[
    "idr", "usd", "eur", "gbp", "sgd", "myr", "jpy", "aud", "cad", "cny", "rp",
];

fn strip_currency_prefix(s: &str) -> (bool, bool, &str) {
    for sym in CURRENCY_SYMBOLS {
        if let Some(rest) = s.strip_prefix(sym) {
            return (true, false, rest);
        }
    }

    for code in CURRENCY_CODES {
        let len = code.len();
        if s.len() >= len
            && s.is_char_boundary(len)
            && s[..len].eq_ignore_ascii_case(code)
        {
            let rest = &s[len..];
            let next = rest.chars().next();
            let valid_boundary = match next {
                Some(c) => c.is_ascii_digit() || c.is_whitespace() || c == '.' || c == '-' || c == '+',
                None => false,
            };
            if valid_boundary {
                let is_idr = *code == "rp" || *code == "idr";
                let rest = if *code == "rp" {
                    rest.strip_prefix('.').unwrap_or(rest)
                } else {
                    rest
                };
                return (true, is_idr, rest);
            }
        }
    }

    (false, false, s)
}

fn strip_currency_suffix(s: &str) -> (bool, bool, &str) {
    for sym in CURRENCY_SYMBOLS {
        if let Some(rest) = s.strip_suffix(sym) {
            return (true, false, rest);
        }
    }

    for code in CURRENCY_CODES {
        let len = code.len();
        if s.len() >= len && s.is_char_boundary(s.len() - len) {
            let start = s.len() - len;
            if s[start..].eq_ignore_ascii_case(code) {
                let rest = &s[..start];
                let valid_boundary = match rest.chars().last() {
                    Some(c) => c.is_ascii_digit() || c.is_whitespace(),
                    None => false,
                };
                if valid_boundary {
                    let is_idr = *code == "rp" || *code == "idr";
                    return (true, is_idr, rest);
                }
            }
        }
    }

    (false, false, s)
}

fn is_valid_grouped_int(s: &str, sep: char) -> bool {
    let mut parts = s.split(sep);
    let first = match parts.next() {
        Some(p) if !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) => p,
        _ => return false,
    };
    let mut has_more = false;
    for part in parts {
        has_more = true;
        if part.len() != 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    has_more && !first.is_empty()
}

fn is_all_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn normalize_numeric_str(s: &str, is_idr_currency: bool) -> Option<String> {
    // Reject internal whitespace or unexpected characters early.
    if s.chars().any(|c| c.is_whitespace()) {
        return None;
    }

    let comma_pos = s.rfind(',');
    let dot_pos = s.rfind('.');

    match (comma_pos, dot_pos) {
        (Some(c_idx), Some(d_idx)) => {
            if c_idx > d_idx {
                // European/Indonesian format: e.g. "1.500,50"
                let (int_part, frac_part) = s.split_once(',')?;
                if !is_valid_grouped_int(int_part, '.') || !is_all_ascii_digits(frac_part) {
                    return None;
                }
                let mut out = String::with_capacity(s.len());
                for ch in int_part.chars() {
                    if ch != '.' {
                        out.push(ch);
                    }
                }
                out.push('.');
                out.push_str(frac_part);
                Some(out)
            } else {
                // US/UK format: e.g. "1,500.50"
                let (int_part, frac_part) = s.split_once('.')?;
                if !is_valid_grouped_int(int_part, ',') || !is_all_ascii_digits(frac_part) {
                    return None;
                }
                let mut out = String::with_capacity(s.len());
                for ch in int_part.chars() {
                    if ch != ',' {
                        out.push(ch);
                    }
                }
                out.push('.');
                out.push_str(frac_part);
                Some(out)
            }
        }
        (Some(_), None) => {
            let comma_count = s.chars().filter(|&c| c == ',').count();
            if comma_count > 1 {
                if !is_valid_grouped_int(s, ',') {
                    return None;
                }
                Some(s.chars().filter(|&c| c != ',').collect())
            } else {
                let (int_part, frac_part) = s.split_once(',')?;
                if !is_all_ascii_digits(int_part) || !is_all_ascii_digits(frac_part) {
                    return None;
                }
                if frac_part.len() == 3 && int_part.len() <= 3 && int_part != "0" {
                    // Thousands comma: e.g. "1,500"
                    let mut out = String::with_capacity(int_part.len() + frac_part.len());
                    out.push_str(int_part);
                    out.push_str(frac_part);
                    Some(out)
                } else {
                    // Decimal comma: e.g. "1,5" or "12,50" or "0,500"
                    let mut out = String::with_capacity(s.len());
                    out.push_str(int_part);
                    out.push('.');
                    out.push_str(frac_part);
                    Some(out)
                }
            }
        }
        (None, Some(_)) => {
            let dot_count = s.chars().filter(|&c| c == '.').count();
            if dot_count > 1 {
                if !is_valid_grouped_int(s, '.') {
                    return None;
                }
                Some(s.chars().filter(|&c| c != '.').collect())
            } else if is_idr_currency {
                let (int_part, frac_part) = s.split_once('.')?;
                if !is_all_ascii_digits(int_part) || !is_all_ascii_digits(frac_part) {
                    return None;
                }
                if frac_part.len() == 3 && int_part.len() <= 3 && int_part != "0" {
                    // Indonesian currency thousands dot: e.g. "Rp 50.000"
                    let mut out = String::with_capacity(int_part.len() + frac_part.len());
                    out.push_str(int_part);
                    out.push_str(frac_part);
                    Some(out)
                } else {
                    Some(s.to_string())
                }
            } else {
                Some(s.to_string())
            }
        }
        (None, None) => Some(s.to_string()),
    }
}

fn contains_ascii_ignore_case(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let n_len = needle_lower.len();
    if n_len == 0 {
        return true;
    }
    if haystack.len() < n_len {
        return false;
    }
    haystack.windows(n_len).any(|window| {
        window
            .iter()
            .zip(needle_lower.iter())
            .all(|(&h, &n)| h.to_ascii_lowercase() == n)
    })
}

fn eq_ascii_ignore_case(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if haystack.len() != needle_lower.len() {
        return false;
    }
    haystack
        .iter()
        .zip(needle_lower.iter())
        .all(|(&h, &n)| h.to_ascii_lowercase() == n)
}

fn starts_with_ascii_ignore_case(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if haystack.len() < needle_lower.len() {
        return false;
    }
    haystack[..needle_lower.len()]
        .iter()
        .zip(needle_lower.iter())
        .all(|(&h, &n)| h.to_ascii_lowercase() == n)
}

fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        let iter_a = a.bytes().map(|c| c.to_ascii_lowercase());
        let iter_b = b.bytes().map(|c| c.to_ascii_lowercase());
        iter_a.cmp(iter_b)
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

fn serialize_to_js_value<T: Serialize>(value: &T) -> JsValue {
    match serde_json::to_string(value) {
        Ok(json) => JsValue::from_str(&json),
        Err(err) => JsValue::from_str(&format!("{{\"error\":\"{}\"}}", err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_comma_and_semicolon_delimiters() {
        assert_eq!(detect_delimiter(b"a,b,c\n1,2,3"), b',');
        assert_eq!(detect_delimiter(b"a;b;c\n1;2;3"), b';');
        assert_eq!(detect_delimiter(b"\"a;b;c\",d,e\n1,2,3"), b',');
    }

    #[test]
    fn strips_bom() {
        let raw = b"\xEF\xBB\xBFid,name\n1,Budi";
        assert_eq!(strip_utf8_bom(raw), b"id,name\n1,Budi");
    }

    #[test]
    fn search_and_sort_and_export() {
        let raw = b"id;name;score\n2;Budi;90.5\n10;Ani;100\n1;citra;80\n3;Dewi;\n";
        let mut engine = CsvEngine::new(raw).expect("should parse semicolon CSV");

        assert_eq!(engine.delimiter, b';');
        assert_eq!(engine.headers, vec!["id", "name", "score"]);
        assert_eq!(engine.rows.len(), 4);

        engine.sort_by_column(0, true);
        let first_col: Vec<&str> = engine
            .filtered_indices
            .iter()
            .map(|&i| engine.rows[i][0].as_str())
            .collect();
        assert_eq!(first_col, vec!["1", "2", "3", "10"]);

        engine.sort_by_column(2, false);
        let score_col: Vec<&str> = engine
            .filtered_indices
            .iter()
            .map(|&i| engine.rows[i][2].as_str())
            .collect();
        assert_eq!(score_col, vec!["100", "90.5", "80", ""]);

        engine.apply_search("ani".to_string());
        assert_eq!(engine.filtered_indices.len(), 1);
        let exported = engine.export_filtered_csv();
        assert_eq!(exported, "id;name;score\n10;Ani;100\n");

        engine.apply_search("   ".to_string());
        assert_eq!(engine.filtered_indices.len(), 4);
    }

    #[test]
    fn apply_filters_and_or_and_numeric_operators() {
        let raw = concat!(
            "id;city;name;amount;status\n",
            "1;Jakarta;Budi Santoso;\"1,500\";Paid\n",
            "2;Surabaya;Ani Wijaya;\"2,000.5\";Pending\n",
            "3;Bandung;Citra Lestari;800;Paid\n",
            "4;Jakarta;Dewi Anggraini;N/A;Cancelled\n",
            "5;Semarang;Eko Prasetyo;\"5,000\";Paid\n"
        )
        .as_bytes();
        let mut engine = CsvEngine::new(raw).expect("should parse CSV");

        // AND: city equals Jakarta AND amount gt 1000
        let rules = r#"[
            {"col_index": 1, "operator": "equals", "value": "jakarta"},
            {"col_index": 3, "operator": "gt", "value": "1,000"},
            {"col_index": 2, "operator": "contains", "value": "   "}
        ]"#;
        engine
            .apply_filters_impl("", rules, "AND")
            .expect("valid rules JSON");
        assert_eq!(engine.filtered_indices, vec![0]);

        // OR: city starts_with "su" OR amount lte 800
        let or_rules = r#"[
            {"col_index": 1, "operator": "starts_with", "value": "su"},
            {"col_index": 3, "operator": "lte", "value": "800"}
        ]"#;
        engine
            .apply_filters_impl("", or_rules, "OR")
            .expect("valid OR rules JSON");
        assert_eq!(engine.filtered_indices, vec![1, 2]);

        // Global query + rule combined (global query is mandatory even in OR mode)
        let paid_or_surabaya = r#"[
            {"col_index": 4, "operator": "equals", "value": "paid"},
            {"col_index": 1, "operator": "equals", "value": "surabaya"}
        ]"#;
        engine
            .apply_filters_impl("jakarta", paid_or_surabaya, "OR")
            .expect("valid combined filter");
        assert_eq!(engine.filtered_indices, vec![0]);

        // not_contains + gte + export only filtered rows
        let not_cancel_gte = r#"[
            {"col_index": 4, "operator": "not_contains", "value": "cancel"},
            {"col_index": 3, "operator": "gte", "value": "1500"}
        ]"#;
        engine
            .apply_filters_impl("", not_cancel_gte, "AND")
            .expect("valid not_contains + gte");
        assert_eq!(engine.filtered_indices, vec![0, 1, 4]);

        // Sort filtered indices ascending by id and verify export
        engine.sort_by_column(0, false);
        let exported = engine.export_filtered_csv();
        assert_eq!(
            exported,
            concat!(
                "id;city;name;amount;status\n",
                "5;Semarang;Eko Prasetyo;5,000;Paid\n",
                "2;Surabaya;Ani Wijaya;2,000.5;Pending\n",
                "1;Jakarta;Budi Santoso;1,500;Paid\n"
            )
        );

        // Numeric lt skips non-numeric "N/A" cleanly
        let lt_rules = r#"[{"col_index": 3, "operator": "lt", "value": "1000"}]"#;
        engine
            .apply_filters_impl("", lt_rules, "AND")
            .expect("valid lt rule");
        assert_eq!(engine.filtered_indices, vec![2]);

        // Reset all filters
        engine
            .apply_filters_impl("", "[]", "AND")
            .expect("valid empty rules");
        assert_eq!(engine.filtered_indices.len(), 5);
    }

    #[test]
    fn apply_filters_invalid_json_and_ragged_rows() {
        let raw = "id,name,price\n1,A,\"Rp 50.000\"\n2\n3,C,\"$1,250.50\"\n4,D,NaN\n5,E,   \n";
        let mut engine = CsvEngine::new(raw.as_bytes()).expect("should parse ragged CSV");

        // Invalid JSON returns Err instead of panicking/trapping
        assert!(engine.apply_filters_impl("", "{bad json", "AND").is_err());

        // Out-of-bounds col_index safely yields 0 rows
        let oob = r#"[{"col_index": 99, "operator": "contains", "value": "a"}]"#;
        engine
            .apply_filters_impl("", oob, "AND")
            .expect("out-of-bounds col_index must not fail");
        assert!(engine.filtered_indices.is_empty());

        // Numeric gt handles currency, thousands separators, empty/space, and NaN
        let gt_currency = r#"[{"col_index": 2, "operator": "gt", "value": "1,000"}]"#;
        engine
            .apply_filters_impl("", gt_currency, "AND")
            .expect("currency gt should work");
        assert_eq!(engine.filtered_indices, vec![0, 2]);

        // Empty/short row and NaN target do not panic or match falsely
        let nan_target = r#"[{"col_index": 2, "operator": "gt", "value": "NaN"}]"#;
        engine
            .apply_filters_impl("", nan_target, "AND")
            .expect("NaN target must not fail");
        assert!(engine.filtered_indices.is_empty());

        // Direct eval_rule on an empty row slice
        let rule = compile_rule(
            FilterRule {
                col_index: 2,
                operator: "gte".to_string(),
                value: "10".to_string(),
            },
            3,
        )
        .expect("should compile rule");
        assert!(!eval_rule(&[], &rule));
    }

    #[test]
    fn parse_filter_f64_edge_cases() {
        assert_eq!(parse_filter_f64(""), None);
        assert_eq!(parse_filter_f64("   \t\n "), None);
        assert_eq!(parse_filter_f64("NaN"), None);
        assert_eq!(parse_filter_f64("inf"), None);
        assert_eq!(parse_filter_f64("-infinity"), None);
        assert_eq!(parse_filter_f64("N/A"), None);
        assert_eq!(parse_filter_f64("192.168.1.1"), None);
        assert_eq!(parse_filter_f64("2026-12-26"), None);
        assert_eq!(parse_filter_f64("12 34"), None);
        assert_eq!(parse_filter_f64("1,500"), Some(1500.0));
        assert_eq!(parse_filter_f64("1,234,567.89"), Some(1234567.89));
        assert_eq!(parse_filter_f64("1.500.000"), Some(1500000.0));
        assert_eq!(parse_filter_f64("1.500,50"), Some(1500.5));
        assert_eq!(parse_filter_f64("0,500"), Some(0.5));
        assert_eq!(parse_filter_f64("1,5"), Some(1.5));
        assert_eq!(parse_filter_f64("Rp 1.500.000"), Some(1500000.0));
        assert_eq!(parse_filter_f64("Rp. 50.000"), Some(50000.0));
        assert_eq!(parse_filter_f64("IDR 250.000"), Some(250000.0));
        assert_eq!(parse_filter_f64("  $1,250.50  "), Some(1250.5));
        assert_eq!(parse_filter_f64("-$1,250.50"), Some(-1250.5));
        assert_eq!(parse_filter_f64("($1,200.00)"), Some(-1200.0));
        assert_eq!(parse_filter_f64("€ 1.250,75"), Some(1250.75));
        assert_eq!(parse_filter_f64("USD 2,000"), Some(2000.0));
        assert_eq!(parse_filter_f64("2,000 USD"), Some(2000.0));
        assert_eq!(parse_filter_f64("90.5"), Some(90.5));
        assert_eq!(parse_filter_f64("1.2e3"), Some(1200.0));
        assert_eq!(parse_filter_f64("0"), Some(0.0));
    }

    #[test]
    fn ascii_case_insensitive_search() {
        assert!(contains_ascii_ignore_case(b"Hello World", b"world"));
        assert!(!contains_ascii_ignore_case(b"Hi", b"hello"));
        assert!(eq_ascii_ignore_case(b"Jakarta", b"jakarta"));
        assert!(!eq_ascii_ignore_case(b"Jakarta Selatan", b"jakarta"));
        assert!(starts_with_ascii_ignore_case(b"Surabaya", b"sura"));
        assert!(!starts_with_ascii_ignore_case(b"Su", b"sura"));
    }
}
