use csv::{ByteRecord, ReaderBuilder, WriterBuilder};
use serde::Serialize;
use wasm_bindgen::prelude::*;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const NUMERIC_SAMPLE_LIMIT: usize = 256;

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
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self.filtered_indices.clear();
            self.filtered_indices.extend(0..self.rows.len());
            return;
        }

        self.filtered_indices.clear();

        if trimmed.is_ascii() {
            let needle_lower: Vec<u8> = trimmed.bytes().map(|b| b.to_ascii_lowercase()).collect();
            for (idx, row) in self.rows.iter().enumerate() {
                if row
                    .iter()
                    .any(|cell| contains_ascii_ignore_case(cell.as_bytes(), &needle_lower))
                {
                    self.filtered_indices.push(idx);
                }
            }
        } else {
            let needle_lower = trimmed.to_lowercase();
            for (idx, row) in self.rows.iter().enumerate() {
                if row
                    .iter()
                    .any(|cell| cell.to_lowercase().contains(&needle_lower))
                {
                    self.filtered_indices.push(idx);
                }
            }
        }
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
                let a = rows[a_idx].get(col_index).map(String::as_str).unwrap_or("").trim();
                let b = rows[b_idx].get(col_index).map(String::as_str).unwrap_or("").trim();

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
    fn is_column_numeric(&self, col_index: usize) -> bool {
        let mut sampled = 0usize;
        for &idx in &self.filtered_indices {
            let cell = self.rows[idx].get(col_index).map(String::as_str).unwrap_or("").trim();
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

fn contains_ascii_ignore_case(haystack: &[u8], needle_lower: &[u8]) -> bool {
    let n_len = needle_lower.len();
    if n_len == 0 {
        return true;
    }
    if haystack.len() < n_len {
        return false;
    }
    haystack
        .windows(n_len)
        .any(|window| {
            window
                .iter()
                .zip(needle_lower.iter())
                .all(|(&h, &n)| h.to_ascii_lowercase() == n)
        })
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
    fn ascii_case_insensitive_search() {
        assert!(contains_ascii_ignore_case(b"Hello World", b"world"));
        assert!(!contains_ascii_ignore_case(b"Hi", b"hello"));
    }
}
