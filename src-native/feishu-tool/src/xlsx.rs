//! Standalone safe XLSX-to-Markdown converter for Feishu exported spreadsheets.
//! Never evaluates formulas, macros, or external links.
use calamine::{Data, Reader, Xlsx};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

#[derive(Default, Clone)]
struct Row {
    source: u32,
    cells: Vec<String>,
}

#[derive(Default, Clone)]
struct Image {
    id: String,
    extension: String,
    bytes: Vec<u8>,
    row: Option<u32>,
    col: Option<u32>,
}

#[derive(Default, Clone)]
struct Sheet {
    name: String,
    rows: Vec<Row>,
    images: Vec<Image>,
}

struct Workbook {
    name: String,
    sheets: Vec<Sheet>,
    warnings: Vec<String>,
}

pub fn convert_xlsx_to_markdown(
    xlsx_path: &Path,
    output_md: &Path,
) -> Result<(usize, usize, usize, Vec<String>), String> {
    let book = parse_xlsx(xlsx_path)?;
    let dir = output_md.parent().ok_or("无效 Markdown 输出路径")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let images: Vec<&Image> = book.sheets.iter().flat_map(|s| &s.images).collect();
    if !images.is_empty() {
        let assets = dir.join("assets");
        fs::create_dir_all(&assets).map_err(|e| e.to_string())?;
        for image in &images {
            fs::write(
                assets.join(format!("{}.{}", image.id, image.extension)),
                &image.bytes,
            )
            .map_err(|e| e.to_string())?;
        }
    }
    let markdown = render_workbook(&book);
    fs::write(output_md, markdown.as_bytes()).map_err(|e| e.to_string())?;
    let rows = book.sheets.iter().map(|s| s.rows.len()).sum::<usize>();
    Ok((book.sheets.len(), rows, images.len(), book.warnings))
}

fn parse_xlsx(path: &Path) -> Result<Workbook, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取 XLSX 失败：{e}"))?;
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sheet.xlsx")
        .to_owned();

    let mut archive =
        zip::ZipArchive::new(Cursor::new(&bytes)).map_err(|_| "工作簿不是有效 XLSX 文件")?;
    let mut expanded = 0u64;
    let cell_ref =
        regex::Regex::new(r#"<c\s[^>]*\br="([A-Z]+)([0-9]+)""#).map_err(|e| e.to_string())?;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|_| "工作簿压缩条目无效")?;
        expanded += file.size();
        if file.size() > 64 * 1024 * 1024 || expanded > 512 * 1024 * 1024 {
            return Err("工作簿解压后超过处理上限".into());
        }
        if file.name().starts_with("xl/worksheets/") && file.name().ends_with(".xml") {
            let mut xml = String::new();
            file.read_to_string(&mut xml)
                .map_err(|_| "工作表 XML 无效")?;
            let mut max_row = 0u64;
            let mut max_col = 0u64;
            for captures in cell_ref.captures_iter(&xml) {
                let row = captures[2].parse::<u64>().unwrap_or(u64::MAX);
                let col = captures[1].bytes().fold(0u64, |n, c| {
                    n.saturating_mul(26).saturating_add((c - b'A' + 1) as u64)
                });
                max_row = max_row.max(row);
                max_col = max_col.max(col);
            }
            if max_row > 200_000 || max_col > 1024 || max_row.saturating_mul(max_col) > 2_000_000 {
                return Err("工作表范围超过处理上限".into());
            }
        }
    }
    drop(archive);

    let mut reader = Xlsx::new(Cursor::new(bytes)).map_err(|_| "无法读取 XLSX 工作簿")?;
    let names = reader.sheet_names().to_vec();
    if names.len() > 256 {
        return Err("工作表数量超过 256 上限".into());
    }
    let mut sheets = Vec::new();
    let mut warnings = Vec::new();
    for name in names {
        let range = reader
            .worksheet_range(&name)
            .map_err(|_| "无法读取工作表单元格")?;
        let formulas = reader
            .worksheet_formula(&name)
            .map_err(|_| "无法读取工作表公式文本")?;
        let links = reader
            .hyperlinks_by_sheet_name(&name)
            .map_err(|_| "无法读取工作表超链接")?
            .into_iter()
            .map(|link| (link.range.start, link))
            .collect::<HashMap<_, _>>();
        let merges = match reader.merge_cells_by_sheet_name(&name) {
            Ok(m) => m,
            Err(_) => {
                warnings.push(format!("工作表 {name}：无法读取合并区域，保留单元格数据"));
                Vec::new()
            }
        };
        let end = range
            .end()
            .into_iter()
            .chain(formulas.end())
            .chain(merges.iter().map(|m| m.end))
            .fold((0, 0), |(row, col), (r, c)| (row.max(r), col.max(c)));
        if end.0 >= 200_000
            || end.1 >= 1024
            || u64::from(end.0 + 1).saturating_mul(u64::from(end.1 + 1)) > 2_000_000
        {
            return Err("工作表范围超过处理上限".into());
        }
        let width = end.1 as usize + 1;
        let mut slaves = vec![false; (end.0 as usize + 1) * width];
        let mut merged_cells = 0u64;
        for merge in &merges {
            if merge.start.0 > merge.end.0 || merge.start.1 > merge.end.1 {
                return Err("工作表合并范围无效".into());
            }
            merged_cells = merged_cells.saturating_add(
                u64::from(merge.end.0 - merge.start.0 + 1)
                    * u64::from(merge.end.1 - merge.start.1 + 1),
            );
            if merged_cells > 2_000_000 {
                return Err("工作表合并范围超过处理上限".into());
            }
            for row in merge.start.0..=merge.end.0 {
                for col in merge.start.1..=merge.end.1 {
                    if (row, col) != merge.start {
                        slaves[row as usize * width + col as usize] = true;
                    }
                }
            }
        }
        let mut rows = Vec::new();
        for ri in 0..=end.0 {
            let mut values = Vec::with_capacity(width);
            let mut has_slave = false;
            for ci in 0..=end.1 {
                if slaves[ri as usize * width + ci as usize] {
                    values.push(String::new());
                    has_slave = true;
                    continue;
                }
                let formula = formulas.get_value((ri, ci)).filter(|s| !s.is_empty());
                let value = range.get_value((ri, ci)).unwrap_or(&Data::Empty);
                let mut text = excel_cell_text(value, formula.map(String::as_str));
                if formula.is_none() {
                    if let Some(link) = links.get(&(ri, ci)) {
                        let target = hyperlink_text(
                            link.target
                                .as_deref()
                                .or(link.location.as_deref())
                                .unwrap_or(""),
                        )?;
                        if text.is_empty() {
                            text = match link.displayed_text.as_deref() {
                                Some(display) => hyperlink_text(display)?,
                                None => target.clone(),
                            };
                        }
                        if !target.is_empty() {
                            text = format!("[{text}]({target})");
                        }
                    }
                }
                values.push(text);
            }
            if values.iter().any(|s| !s.trim().is_empty()) || has_slave {
                rows.push(Row {
                    source: ri,
                    cells: values,
                });
            }
        }
        sheets.push(Sheet {
            name,
            rows,
            images: Vec::new(),
        });
    }

    let pictures = reader.pictures_with_metadata();
    if pictures.len() > 1000 {
        return Err("嵌入图片超过 1000 张上限".into());
    }
    let mut image_bytes = 0usize;
    for (index, picture) in pictures.into_iter().enumerate() {
        image_bytes += picture.data.len();
        if picture.data.len() > 20 * 1024 * 1024 || image_bytes > 128 * 1024 * 1024 {
            return Err("嵌入图片超过处理上限".into());
        }
        let extension = picture.extension.to_ascii_lowercase();
        if !["png", "jpg", "jpeg", "gif", "bmp", "webp"].contains(&extension.as_str()) {
            warnings.push(format!(
                "图片 {}：格式 {} 尚不支持导出",
                index + 1,
                extension
            ));
            continue;
        }
        let matched = sheets.iter().position(|s| s.name == picture.sheet_name);
        let index_sheet = matched.unwrap_or(0);
        if let Some(sheet) = sheets.get_mut(index_sheet) {
            sheet.images.push(Image {
                id: format!("sheet{}-img-{}", index_sheet + 1, sheet.images.len() + 1),
                extension,
                bytes: picture.data,
                row: matched.map(|_| picture.row),
                col: matched.map(|_| picture.col),
            });
        }
    }
    if sheets
        .iter()
        .all(|s| s.rows.is_empty() && s.images.is_empty())
    {
        return Err("表格中没有可转换的内容".into());
    }
    Ok(Workbook {
        name: filename,
        sheets,
        warnings,
    })
}

fn hyperlink_text(value: &str) -> Result<String, String> {
    quick_xml::escape::unescape(value)
        .map(|s| s.into_owned())
        .map_err(|_| "工作表超链接实体无效".into())
}

fn excel_number(number: f64) -> String {
    if number == 0.0 {
        return "0".into();
    }
    let absolute = number.abs();
    let source = if !(1e-6..1e21).contains(&absolute) {
        let value = format!("{number:e}");
        if let Some((head, exponent)) = value.split_once('e') {
            let exponent = exponent.parse::<i32>().unwrap_or(0);
            format!("{head}e{}{exponent}", if exponent >= 0 { "+" } else { "" })
        } else {
            value
        }
    } else {
        number.to_string()
    };
    if number.fract() != 0.0 && source.len() > 12 {
        format!("{number:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    } else {
        source
    }
}

fn excel_cell_text(value: &Data, formula: Option<&str>) -> String {
    match value {
        Data::DateTime(date) => date
            .as_datetime()
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or_else(|| value.to_string()),
        Data::Bool(value) if formula.is_none() => if *value { "TRUE" } else { "FALSE" }.into(),
        Data::Float(value) if formula.is_none() => excel_number(*value),
        Data::Empty => formula.map(|f| format!("={f}")).unwrap_or_default(),
        _ => value.to_string(),
    }
}

fn inline(value: &str) -> String {
    value
        .replace(['\r', '\n'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn table_cell(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "<br/>")
}

#[derive(Clone)]
struct Token {
    col: usize,
    cells: Vec<String>,
    note: String,
}

fn token(row: &Row) -> Option<Token> {
    let hits = row
        .cells
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(c, s)| (c, s.trim().to_owned()))
        .collect::<Vec<_>>();
    if hits.is_empty() {
        return None;
    }
    let mut note = String::new();
    let mut body = hits.as_slice();
    if hits.len() >= 2 && hits[0].0 == 0 && hits[1].0 >= 2 {
        note = hits[0].1.clone();
        body = &hits[1..];
    }
    if body.len() >= 2 && body.last()?.1.starts_with('>') {
        if !note.is_empty() {
            note.push('；');
        }
        note.push_str(body.last()?.1.trim_start_matches('>').trim());
        body = &body[..body.len() - 1];
    }
    Some(Token {
        col: body[0].0,
        cells: body.iter().map(|(_, s)| s.clone()).collect(),
        note,
    })
}

fn image_block(image: &Image) -> String {
    let mut out = format!("\n**图片 {}**", image.id);
    if let (Some(row), Some(col)) = (image.row, image.col) {
        let mut n = col + 1;
        let mut label = String::new();
        while n > 0 {
            n -= 1;
            label.insert(0, (b'A' + (n % 26) as u8) as char);
            n /= 26;
        }
        out.push_str(&format!("（{label}{}）", row + 1));
    }
    out.push_str(&format!(
        "\n\n![{}](./assets/{}.{})\n\n",
        image.id, image.id, image.extension
    ));
    out
}

fn render_workbook(book: &Workbook) -> String {
    let mut out = format!("# {}\n\n", inline(&book.name));
    if book.sheets.len() > 1 {
        out.push_str("## 目录\n\n");
        let mut seen = HashMap::<String, usize>::new();
        for s in &book.sheets {
            let base = s
                .name
                .trim()
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-')
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("-");
            let count = seen.entry(base.clone()).or_default();
            let slug = if *count == 0 {
                base
            } else {
                format!("{base}-{}", *count)
            };
            *count += 1;
            out.push_str(&format!("- [{}](#{slug})\n", inline(&s.name)));
        }
        out.push('\n');
    }
    for sheet in &book.sheets {
        out.push_str(&format!("## {}\n\n", inline(sheet.name.trim())));
        let mut images = sheet.images.iter().collect::<Vec<_>>();
        images.sort_by_key(|i| i.row.unwrap_or(u32::MAX));
        let mut cursor = 0;
        let mut take = |row: u32| {
            let mut block = String::new();
            while cursor < images.len() && images[cursor].row.is_some_and(|r| r <= row) {
                block.push_str(&image_block(images[cursor]));
                cursor += 1;
            }
            block
        };
        let tokens = sheet.rows.iter().map(token).collect::<Vec<_>>();
        let same = |a: usize, b: usize| {
            tokens[a]
                .as_ref()
                .zip(tokens[b].as_ref())
                .is_some_and(|(a, b)| a.col.abs_diff(b.col) <= 1)
        };
        let tabular = |i: usize| tokens[i].as_ref().is_some_and(|t| t.cells.len() >= 3);
        let starts_table =
            |i: usize| i + 1 < tokens.len() && tabular(i) && tabular(i + 1) && same(i, i + 1);
        let mut i = 0;
        while i < sheet.rows.len() {
            let mut end = i + 1;
            if starts_table(i) {
                while end < sheet.rows.len() && tabular(end) && same(i, end) {
                    end += 1;
                }
                if sheet.rows[i].source > 0 {
                    out.push_str(&take(sheet.rows[i].source - 1));
                }
                let rows = &sheet.rows[i..end];
                let cols = (0..rows.iter().map(|r| r.cells.len()).max().unwrap_or(0))
                    .filter(|c| {
                        rows.iter()
                            .any(|r| r.cells.get(*c).is_some_and(|s| !s.trim().is_empty()))
                    })
                    .collect::<Vec<_>>();
                for (j, row) in rows.iter().enumerate() {
                    out.push_str(&format!(
                        "| {} |\n",
                        cols.iter()
                            .map(|c| row.cells.get(*c).map(|s| table_cell(s)).unwrap_or_default())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ));
                    if j == 0 {
                        out.push_str(&format!(
                            "| {} |\n",
                            cols.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")
                        ));
                    }
                }
                out.push('\n');
                out.push_str(&take(rows.last().unwrap().source));
            } else {
                while end < sheet.rows.len() && !starts_table(end) {
                    end += 1;
                }
                let cols = tokens[i..end]
                    .iter()
                    .flatten()
                    .map(|t| t.col)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                let mut section_images = String::new();
                for (index, token) in tokens.iter().enumerate().take(end).skip(i) {
                    let Some(t) = token else {
                        continue;
                    };
                    let depth = cols.iter().position(|c| *c == t.col).unwrap_or(0);
                    if depth == 0 && index > i {
                        out.push('\n');
                        out.push_str(&section_images);
                        section_images.clear();
                    }
                    let pure = t.cells.first().is_some_and(|s| {
                        [
                            "·", "•", "*", "※", "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩",
                        ]
                        .contains(&s.as_str())
                    });
                    let mut text = t.cells[usize::from(pure && t.cells.len() > 1)..]
                        .iter()
                        .map(|s| inline(s))
                        .collect::<Vec<_>>()
                        .join("：");
                    if !t.note.is_empty() {
                        text.push_str(&format!("（{}）", inline(&t.note)));
                    }
                    if depth == 0 {
                        out.push_str(&format!("### {text}\n"));
                    } else {
                        out.push_str(&format!("{}- {text}\n", "  ".repeat(depth - 1)));
                    }
                    section_images.push_str(&take(sheet.rows[index].source));
                }
                out.push('\n');
                out.push_str(&section_images);
            }
            i = end;
        }
        while cursor < images.len() {
            out.push_str(&image_block(images[cursor]));
            cursor += 1;
        }
    }
    out
}
