//! 输出表格化（design：对结构化输出如 Format-Table 文本做轻量解析渲染，
//! 解析失败退回等宽文本）。
//!
//! 解析目标：Format-Table 风格的表格块——表头行 + 分隔行（连续 `-`）+
//! 数据行，列区间取自分隔行的 `-` 段；其余行保持等宽文本。

/// 解析出的表格数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableData {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// 输出区一行渲染内容：普通文本行或表格块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputRow {
    Text(String),
    Table(TableData),
}

/// 把执行输出行解析为渲染行：连续的「表头 + 分隔行 + 数据行」块转表格，
/// 其余行保持文本；空白行不进渲染行（完成态重排无信息损失）。
pub fn parse_rows(lines: &[String]) -> Vec<OutputRow> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        match try_parse_table(&lines[i..]) {
            Some((table, consumed)) => {
                out.push(OutputRow::Table(table));
                i += consumed;
            }
            None => {
                out.push(OutputRow::Text(lines[i].clone()));
                i += 1;
            }
        }
    }
    out
}

/// 尝试从行序列开头解析一个表格块，返回表格与消耗的行数；不像表格则返回 None。
fn try_parse_table(lines: &[String]) -> Option<(TableData, usize)> {
    if lines.len() < 3 {
        return None;
    }
    let header = &lines[0];
    let sep = &lines[1];
    if !is_separator_line(sep) {
        return None;
    }
    let columns = column_ranges(sep)?;
    if columns.len() < 2 {
        return None;
    }
    // 表头按列切分，列名必须非空（避免把普通虚线文本误判为表格）
    let headers = split_cells(header, &columns);
    if headers.iter().any(|h| h.is_empty()) {
        return None;
    }
    let mut rows = Vec::new();
    let mut consumed = 2;
    for line in &lines[2..] {
        if line.trim().is_empty() {
            break; // 空行结束表格块
        }
        let cells = split_cells(line, &columns);
        // 数据行至少有一个非首列单元格非空（防把表格后的散行吞进表格）
        if !cells.iter().skip(1).any(|c| !c.is_empty()) {
            break;
        }
        rows.push(cells);
        consumed += 1;
    }
    if rows.is_empty() {
        return None;
    }
    Some((TableData { headers, rows }, consumed))
}

/// 分隔行判定：非空、仅含空格与 `-`。
fn is_separator_line(line: &str) -> bool {
    !line.trim().is_empty() && line.chars().all(|c| c == '-' || c == ' ')
}

/// 从分隔行提取列区间（连续 `-` 段的字符区间）；无 `-` 段返回 None。
fn column_ranges(sep: &str) -> Option<Vec<(usize, usize)>> {
    let chars: Vec<char> = sep.chars().collect();
    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in chars.iter().enumerate() {
        if *c == '-' {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            ranges.push((s, i));
        }
    }
    if let Some(s) = start {
        ranges.push((s, chars.len()));
    }
    if ranges.is_empty() { None } else { Some(ranges) }
}

/// 按列区间切一行：中间列用分隔段区间，末列延伸到行尾（容忍末列内容
/// 超出列宽与截断样式）；结果裁首尾空白。
fn split_cells(line: &str, columns: &[(usize, usize)]) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    columns
        .iter()
        .enumerate()
        .map(|(i, (start, sep_end))| {
            if *start >= len {
                return String::new();
            }
            let end = if i + 1 == columns.len() {
                len
            } else {
                (*sep_end).min(len)
            };
            chars[*start..end.max(*start)]
                .iter()
                .collect::<String>()
                .trim()
                .to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_format_table_block() {
        let rows = parse_rows(&lines(&[
            "Name      Id",
            "--------  --",
            "notepad   123",
            "explorer  456",
        ]));
        assert_eq!(rows.len(), 1, "整个块应解析为一个表格：{rows:?}");
        match &rows[0] {
            OutputRow::Table(table) => {
                assert_eq!(table.headers, vec!["Name", "Id"]);
                assert_eq!(table.rows, vec![vec!["notepad", "123"], vec!["explorer", "456"]]);
            }
            other => panic!("应为表格行：{other:?}"),
        }
    }

    #[test]
    fn keeps_non_table_lines_as_text() {
        let rows = parse_rows(&lines(&["普通输出行", "第二行"]));
        assert_eq!(
            rows,
            vec![OutputRow::Text("普通输出行".into()), OutputRow::Text("第二行".into())]
        );
    }

    #[test]
    fn falls_back_to_text_when_no_separator() {
        // 有表头样但缺分隔行：不判表格
        let rows = parse_rows(&lines(&["Name     Id", "notepad  123"]));
        assert!(rows.iter().all(|r| matches!(r, OutputRow::Text(_))));
    }

    #[test]
    fn falls_back_to_text_for_single_column() {
        // 只有一个 `-` 段（如普通分隔线）：不判表格
        let rows = parse_rows(&lines(&["标题", "----------", "内容行"]));
        assert!(rows.iter().all(|r| matches!(r, OutputRow::Text(_))));
    }

    #[test]
    fn table_block_ends_at_blank_line() {
        let rows = parse_rows(&lines(&[
            "A   B",
            "--  --",
            "1   2",
            "",
            "表格之后的文本",
        ]));
        assert_eq!(rows.len(), 2, "表格块 + 后续文本：{rows:?}");
        match &rows[0] {
            OutputRow::Table(table) => assert_eq!(table.rows.len(), 1),
            other => panic!("应为表格：{other:?}"),
        }
        assert_eq!(rows[1], OutputRow::Text("表格之后的文本".into()));
    }

    #[test]
    fn last_column_extends_to_line_end() {
        let rows = parse_rows(&lines(&[
            "Name  Description",
            "----  -----------",
            "abc   一个很长很长的说明文字超出列宽",
        ]));
        match &rows[0] {
            OutputRow::Table(table) => {
                assert_eq!(
                    table.rows[0][1],
                    "一个很长很长的说明文字超出列宽",
                    "末列应取到行尾"
                );
            }
            other => panic!("应为表格：{other:?}"),
        }
    }
}
