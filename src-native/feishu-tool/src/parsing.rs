//! Feishu URL/token parsing, filename sanitization, and Markdown link helpers.
use regex::Regex;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

pub const REMOTE_MINDNOTE_HINT: &str = " - 远程脑图，未本地导出";

static WIKI_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/wiki/([A-Za-z0-9_-]+)").expect("wiki regex"));
static DOCX_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/docx/([A-Za-z0-9_-]+)").expect("docx regex"));
static BASE_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/base/([A-Za-z0-9_-]+)").expect("base regex"));
static SHEET_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/sheets/([A-Za-z0-9_-]+)").expect("sheet regex"));
static INVALID_FILENAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[\\/:*?"<>|\r\n\t]+"#).expect("filename regex"));
static REMOTE_MINDNOTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\[([^\]]+)\]\((https://[^/\s)]+\.(?:feishu\.cn|larksuite\.com)/mindnotes/[^)\s]+)\)",
    )
    .expect("mindnote regex")
});
pub static MARKDOWN_FEISHU_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[([^\]]+)\]\((https://[^/\s)]+\.(?:feishu\.cn|larksuite\.com)/(wiki|docx|sheets|base)/[^)\s]+)\)")
        .expect("markdown feishu link regex")
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedSource {
    Docx {
        token: String,
    },
    Base {
        app_token: String,
        table_id: Option<String>,
        view_id: Option<String>,
    },
    Sheet {
        spreadsheet_token: String,
        sheet_id: Option<String>,
    },
    Wiki {
        wiki_token: String,
        table_id: Option<String>,
        view_id: Option<String>,
        sheet_id: Option<String>,
    },
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decode_feishu_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http%3A")
        || trimmed.starts_with("https%3A")
        || trimmed.starts_with("http%3a")
        || trimmed.starts_with("https%3a")
    {
        percent_decode(trimmed)
    } else {
        trimmed.to_owned()
    }
}

pub fn parse_query_params(url: &str) -> HashMap<String, String> {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let Some((_, query)) = without_fragment.split_once('?') else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(k);
        let val = percent_decode(&v.replace('+', " "));
        if !key.is_empty() && !val.is_empty() {
            map.entry(key).or_insert(val);
        }
    }
    map
}

pub fn has_url_fragment(url: &str) -> bool {
    url.split_once('#')
        .is_some_and(|(_, frag)| !frag.is_empty())
}

pub fn extract_last_path_segment(url: &str) -> String {
    let without_frag = url.split('#').next().unwrap_or(url);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    without_query
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

pub fn extract_host(url: &str) -> String {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let host = after_scheme.split('/').next().unwrap_or("");
    if host.is_empty() {
        "feishu.cn".to_owned()
    } else {
        host.to_owned()
    }
}

pub fn parse_source(raw: &str) -> Result<ParsedSource, String> {
    let source = decode_feishu_url(raw);
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("请输入飞书文档链接或 token".into());
    }
    let query = parse_query_params(trimmed);
    let table_id = query.get("table").cloned();
    let view_id = query.get("view").cloned();
    let sheet_id = query.get("sheet").cloned();

    if let Some(caps) = DOCX_TOKEN_RE.captures(trimmed) {
        return Ok(ParsedSource::Docx {
            token: caps[1].to_owned(),
        });
    }
    if let Some(caps) = BASE_TOKEN_RE.captures(trimmed) {
        return Ok(ParsedSource::Base {
            app_token: caps[1].to_owned(),
            table_id,
            view_id,
        });
    }
    if let Some(caps) = SHEET_TOKEN_RE.captures(trimmed) {
        return Ok(ParsedSource::Sheet {
            spreadsheet_token: caps[1].to_owned(),
            sheet_id,
        });
    }
    if let Some(caps) = WIKI_TOKEN_RE.captures(trimmed) {
        return Ok(ParsedSource::Wiki {
            wiki_token: caps[1].to_owned(),
            table_id,
            view_id,
            sheet_id,
        });
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Err(format!(
            "不支持的飞书链接格式（支持 wiki / docx / sheets / base）：{trimmed}"
        ));
    }

    // Bare token defaults to wiki token (compatible with feishu_to_markdown_v2)
    let token = trimmed.split(['?', '#']).next().unwrap_or(trimmed).trim();
    if !token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("无效的飞书文档 token：{trimmed}"));
    }
    Ok(ParsedSource::Wiki {
        wiki_token: token.to_owned(),
        table_id,
        view_id,
        sheet_id,
    })
}

/// Parse multi-line user input into deduplicated Feishu source links/tokens.
static URL_EXTRACT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https?(?:://|%3[Aa]%2[Ff]%2[Ff])[^\s\u{3000},，、;；)"'<>\]】》]+"#)
        .expect("url extract regex")
});

pub fn parse_source_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push_clean = |candidate: &str| {
        let cleaned = candidate
            .trim()
            .trim_start_matches([
                '-', '*', '•', '·', '(', '[', '<', '"', '\'', '《', '【', ' ',
            ])
            .trim_end_matches([
                ',', '，', '、', ';', '；', '。', ')', ']', '>', '"', '\'', '》', '】', ' ',
            ])
            .trim();
        if cleaned.is_empty() {
            return;
        }
        let decoded = decode_feishu_url(cleaned);
        if seen.insert(decoded.clone()) {
            out.push(decoded);
        }
    };

    // Split on newlines, whitespace (incl. full-width spaces), English/Chinese commas,
    // Chinese enumeration commas (、), and English/Chinese semicolons.
    for token in
        raw.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、' | ';' | '；'))
    {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut matched_url = false;
        for m in URL_EXTRACT_RE.find_iter(trimmed) {
            matched_url = true;
            push_clean(m.as_str());
        }
        if !matched_url {
            push_clean(trimmed);
        }
    }
    out
}

pub fn sanitize_filename(value: &str) -> String {
    let replaced = INVALID_FILENAME_RE.replace_all(value, "_");
    let trimmed = replaced.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "exported_doc".to_owned()
    } else {
        // Avoid overly long Windows path components while respecting UTF-8 char boundaries.
        let mut s = String::new();
        for ch in trimmed.chars() {
            if s.chars().count() >= 100 {
                break;
            }
            s.push(ch);
        }
        let final_str = s.trim().trim_end_matches('.').trim();
        if final_str.is_empty() {
            "exported_doc".to_owned()
        } else {
            final_str.to_owned()
        }
    }
}

pub fn resolve_unique_output_path(
    output_dir: &Path,
    title: &str,
    source_token: &str,
    assigned_paths: &HashMap<PathBuf, String>,
    suffix: &str,
) -> PathBuf {
    let base_stem = sanitize_filename(if title.trim().is_empty() {
        source_token
    } else {
        title
    });
    let mut stem = base_stem.clone();
    let mut index = 2usize;
    loop {
        let candidate = output_dir.join(&stem).join(format!("{stem}{suffix}"));
        match assigned_paths.get(&candidate) {
            None => return candidate,
            Some(owner) if owner == source_token => return candidate,
            Some(_) => {
                stem = format!("{base_stem}_{index}");
                index += 1;
            }
        }
    }
}

pub fn escape_markdown_link_label(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

pub fn encode_markdown_link_destination(destination: &str) -> String {
    destination
        .replace('\\', "/")
        .split('/')
        .map(|part| encode_uri_component_safe(&percent_decode(part)))
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_uri_component_safe(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for ch in part.chars() {
        // ASCII `(` and `)` MUST be percent-encoded (`%28` / `%29`) so filenames like
        // `report(1).zip` never prematurely close Markdown `[label](destination)` syntax.
        let safe = ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '（' | '）');
        if safe {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).as_bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

pub fn build_markdown_link(label: &str, destination: &str) -> String {
    format!(
        "[{}]({})",
        escape_markdown_link_label(label),
        encode_markdown_link_destination(destination)
    )
}

pub fn relative_path_posix(target: &Path, from_dir: &Path) -> String {
    let target_comps: Vec<Component<'_>> = target.components().collect();
    let base_comps: Vec<Component<'_>> = from_dir.components().collect();

    let mut common = 0;
    while common < target_comps.len()
        && common < base_comps.len()
        && target_comps[common] == base_comps[common]
    {
        common += 1;
    }

    if common == 0 {
        return target.to_string_lossy().replace('\\', "/");
    }

    let mut parts: Vec<String> = Vec::new();
    for _ in common..base_comps.len() {
        parts.push("..".to_owned());
    }
    for comp in &target_comps[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

pub fn annotate_remote_mindnote_links(markdown: &str) -> String {
    REMOTE_MINDNOTE_RE
        .replace_all(markdown, |caps: &regex::Captures<'_>| {
            let label = &caps[1];
            let url = &caps[2];
            if label.ends_with(REMOTE_MINDNOTE_HINT) {
                caps[0].to_owned()
            } else {
                format!("[{label}{REMOTE_MINDNOTE_HINT}]({url})")
            }
        })
        .into_owned()
}

pub fn column_letter(mut col_index_1based: usize) -> String {
    if col_index_1based == 0 {
        return "A".to_owned();
    }
    let mut out = String::new();
    while col_index_1based > 0 {
        let rem = (col_index_1based - 1) % 26;
        out.insert(0, (b'A' + rem as u8) as char);
        col_index_1based = (col_index_1based - 1) / 26;
    }
    out
}

pub fn guess_extension_from_content_type(content_type: &str) -> &'static str {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => ".png",
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/bmp" | "image/x-ms-bmp" => ".bmp",
        "image/svg+xml" => ".svg",
        "image/avif" => ".avif",
        "application/pdf" => ".pdf",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => ".xlsx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => ".docx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => ".pptx",
        "text/html" => ".html",
        "text/csv" => ".csv",
        "text/plain" => ".txt",
        "application/json" => ".json",
        "application/zip" | "application/x-zip-compressed" => ".zip",
        "application/x-7z-compressed" => ".7z",
        "application/vnd.rar" | "application/x-rar-compressed" => ".rar",
        "video/mp4" => ".mp4",
        "video/quicktime" => ".mov",
        "video/webm" => ".webm",
        _ => ".bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_feishu_url_kinds() {
        assert_eq!(
            parse_source(
                "https://example.feishu.cn/wiki/Oj1Tw5Y0ni4J16kKRQyc55n0nhg?from=from_copylink"
            )
            .unwrap(),
            ParsedSource::Wiki {
                wiki_token: "Oj1Tw5Y0ni4J16kKRQyc55n0nhg".into(),
                table_id: None,
                view_id: None,
                sheet_id: None,
            }
        );
        assert_eq!(
            parse_source("https://example.feishu.cn/base/RaRIbSif?table=tbl1&view=vew2").unwrap(),
            ParsedSource::Base {
                app_token: "RaRIbSif".into(),
                table_id: Some("tbl1".into()),
                view_id: Some("vew2".into()),
            }
        );
        assert_eq!(
            parse_source("https://example.feishu.cn/sheets/ShtTok123?sheet=abc123").unwrap(),
            ParsedSource::Sheet {
                spreadsheet_token: "ShtTok123".into(),
                sheet_id: Some("abc123".into()),
            }
        );
        assert_eq!(
            parse_source("https%3A%2F%2Fexample.feishu.cn%2Fdocx%2FDocTok999").unwrap(),
            ParsedSource::Docx {
                token: "DocTok999".into(),
            }
        );
    }

    #[test]
    fn column_letter_matches_excel() {
        assert_eq!(column_letter(1), "A");
        assert_eq!(column_letter(26), "Z");
        assert_eq!(column_letter(27), "AA");
        assert_eq!(column_letter(47), "AU");
    }

    #[test]
    fn relative_path_and_encoding_work() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\out" } else { "/out" });
        let from = root.join("根文档");
        let target = root.join("子文档").join("子文档.md");
        let rel = relative_path_posix(&target, &from);
        assert_eq!(rel, "../子文档/子文档.md");
        let encoded = encode_markdown_link_destination(&rel);
        assert!(encoded.starts_with("../"));
        assert!(encoded.ends_with(".md"));
        assert_eq!(
            encode_markdown_link_destination("files/demo(1).zip"),
            "files/demo%281%29.zip"
        );
    }

    #[test]
    fn parse_source_list_supports_spaces_commas_dunhao_semicolons_and_markdown() {
        let raw = "https://a.feishu.cn/wiki/Tok1, https://a.feishu.cn/docx/Tok2，https://a.feishu.cn/sheets/Tok3、https://a.feishu.cn/base/Tok4；[标题](https://a.feishu.cn/wiki/Tok5)\nhttps://a.feishu.cn/wiki/Tok1";
        assert_eq!(
            parse_source_list(raw),
            vec![
                "https://a.feishu.cn/wiki/Tok1",
                "https://a.feishu.cn/docx/Tok2",
                "https://a.feishu.cn/sheets/Tok3",
                "https://a.feishu.cn/base/Tok4",
                "https://a.feishu.cn/wiki/Tok5",
            ]
        );
    }
}
