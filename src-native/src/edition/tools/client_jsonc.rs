//! 修改 JSON 设置文件中的一个成员。文件可以带注释和尾随逗号（VS Code、Cursor 都允许）。
//! 编辑使用 `jsonc-parser` 的语法树，注释、换行和缩进保持原样。
//! 每次修改后再解析一遍：除目标成员外内容必须一致，否则拒绝写入。
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use jsonc_parser::ParseOptions;
use serde_json::Value;

const BOM: &str = "\u{feff}";

/// 只接受 JSON 和 JSONC 的写法：注释和尾随逗号。单引号、裸键名等宽松写法按无效处理。
fn options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        ..Default::default()
    }
}

/// 解析语法树。库不认识 BOM，先去掉，写回时再加上。
fn parse(src: &str) -> Result<(bool, CstRootNode), String> {
    let (bom, body) = match src.strip_prefix(BOM) {
        Some(body) => (true, body),
        None => (false, src),
    };
    let root = CstRootNode::parse(body, &options()).map_err(|e| {
        format!(
            "第 {} 行第 {} 列不是有效 JSON：{}",
            e.line_display(),
            e.column_display(),
            e.kind()
        )
    })?;
    if let Some(key) = root.object_value().as_ref().and_then(duplicate) {
        return Err(format!("\"{key}\" 出现了两次"));
    }
    Ok((bom, root))
}

/// 同一对象里重复的键名。客户端只认其中一个，改哪一个都不可靠。
fn duplicate(obj: &CstObject) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for prop in obj.properties() {
        let name = prop.name().and_then(|n| n.decoded_value().ok())?;
        if !seen.insert(name.clone()) {
            return Some(name);
        }
        if let Some(found) = prop.object_value().as_ref().and_then(duplicate) {
            return Some(found);
        }
    }
    None
}

fn output(bom: bool, root: &CstRootNode) -> String {
    let text = root.to_string();
    if bom {
        format!("{BOM}{text}")
    } else {
        text
    }
}

fn input(v: &Value) -> CstInputValue {
    match v {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(a) => CstInputValue::Array(a.iter().map(input).collect()),
        Value::Object(o) => {
            let mut fields: Vec<_> = o.iter().map(|(k, v)| (k.clone(), input(v))).collect();
            fields.sort_by_key(|(k, _)| rank(k));
            CstInputValue::Object(fields)
        }
    }
}
/// MCP 条目按客户端文档的习惯排序：先写类型和命令，再写参数和环境变量。
fn rank(key: &str) -> usize {
    ["type", "command", "args", "env", "tools"]
        .iter()
        .position(|k| *k == key)
        .unwrap_or(usize::MAX)
}

pub(super) fn lookup<'v>(mut v: &'v Value, keys: &[&str]) -> Option<&'v Value> {
    for key in keys {
        v = v.as_object()?.get(*key)?;
    }
    Some(v)
}

/// 去掉目标成员，以及为它新建的上级对象。
fn without(doc: &Value, path: &[&str], key: &str, orig: &Value) -> Value {
    let Some(map) = doc.as_object() else {
        return doc.clone();
    };
    let mut out = map.clone();
    match path.split_first() {
        None => {
            out.remove(key);
        }
        Some((first, rest)) => match (out.get(*first), orig.get(*first)) {
            (Some(_), None) => {
                out.remove(*first);
            }
            (Some(child), Some(orig_child)) => {
                let next = without(child, rest, key, orig_child);
                out.insert((*first).into(), next);
            }
            _ => {}
        },
    }
    Value::Object(out)
}

/// 读取文件；空文件读作 `null`。
pub(super) fn read(src: &str) -> Result<Value, String> {
    let (_, root) = parse(src)?;
    Ok(root
        .value()
        .and_then(|v| v.to_serde_value())
        .unwrap_or(Value::Null))
}

/// 把 `path` 所指对象的成员 `key` 设为 `value`，缺少的上级对象一并创建。
pub(super) fn set(src: &str, path: &[&str], key: &str, value: &Value) -> Result<String, String> {
    let (bom, root) = parse(src)?;
    let before = root
        .value()
        .and_then(|v| v.to_serde_value())
        .unwrap_or(Value::Null);
    let mut obj = match root.value() {
        None => root.object_value_or_set(),
        Some(_) => root.object_value().ok_or("文件不是 JSON 对象")?,
    };
    for name in path {
        obj = match obj.get(name) {
            Some(prop) => prop
                .object_value()
                .ok_or_else(|| format!("\"{name}\" 不是对象"))?,
            None => obj.object_value_or_set(name),
        };
    }
    match obj.get(key) {
        Some(prop) => prop.set_value(input(value)),
        None => {
            obj.append(key, input(value));
        }
    }
    let mut out = output(bom, &root);
    if src.trim().is_empty() || (!out.ends_with('\n') && before.is_null()) {
        out = format!("{}\n", out.trim_end());
    }
    let after = read(&out).map_err(|e| format!("修改会破坏文件：{e}"))?;
    let full: Vec<&str> = [path, &[key]].concat();
    if lookup(&after, &full) != Some(value) {
        return Err("修改后读不到新内容".into());
    }
    let empty = Value::Object(Default::default());
    let before = if before.is_null() { &empty } else { &before };
    if without(&after, path, key, before) != without(before, path, key, before) {
        return Err("修改会影响其他配置".into());
    }
    Ok(out)
}

/// 删除 `path` 所指对象的成员 `key`。没有该成员时返回 `None`。
pub(super) fn remove(src: &str, path: &[&str], key: &str) -> Result<Option<String>, String> {
    let (bom, root) = parse(src)?;
    let before = root
        .value()
        .and_then(|v| v.to_serde_value())
        .unwrap_or(Value::Null);
    let Some(mut obj) = root.object_value() else {
        return Ok(None);
    };
    for name in path {
        match obj.object_value(name) {
            Some(child) => obj = child,
            None => return Ok(None),
        }
    }
    let Some(prop) = obj.get(key) else {
        return Ok(None);
    };
    prop.remove();
    let out = output(bom, &root);
    let after = read(&out).map_err(|e| format!("修改会破坏文件：{e}"))?;
    if after != without(&before, path, key, &before) {
        return Err("修改会影响其他配置".into());
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PATH: &[&str] = &["mcpServers"];

    #[test]
    fn keeps_comments_trailing_commas_and_style() {
        let src = "// 用户的注释\n{\n\t\"a\": 1, // 行尾注释\n\t\"mcpServers\": {\n\t\t\"other\": {\"command\": \"o\"},\n\t},\n}\n";
        let entry = json!({"command": "/deck", "args": ["--device-mcp", "ios", "U1"]});
        let out = set(src, PATH, "xwx-phone", &entry).unwrap();
        assert!(out.starts_with("// 用户的注释\n{\n\t\"a\": 1, // 行尾注释\n"));
        assert!(out.contains("\t\t\"other\": {\"command\": \"o\"},\n\t\t\"xwx-phone\": {\n\t\t\t\"command\": \"/deck\",\n\t\t\t\"args\": [\"--device-mcp\", \"ios\", \"U1\"],\n\t\t},\n\t},"), "follows tabs and trailing commas: {out}");
        assert_eq!(
            read(&out).unwrap()["mcpServers"]["xwx-phone"]["args"][2],
            "U1"
        );
        let back = remove(&out, PATH, "xwx-phone").unwrap().unwrap();
        assert_eq!(back, src, "removing restores the user's file byte for byte");
        assert!(remove(&back, PATH, "xwx-phone").unwrap().is_none());
        let strict = "{\n  \"numStartups\": 3,\n  \"mcpServers\": {\n    \"other\": {\n      \"command\": \"o\"\n    }\n  },\n  \"tail\": true\n}\n";
        let linked = set(strict, PATH, "xwx-phone", &entry).unwrap();
        assert_eq!(
            remove(&linked, PATH, "xwx-phone").unwrap().unwrap(),
            strict,
            "strict JSON round-trips byte for byte"
        );
    }

    #[test]
    fn creates_missing_objects_and_files() {
        let entry = json!({"command": "c", "args": []});
        let out = set("", PATH, "xwx-phone", &entry).unwrap();
        assert_eq!(out, "{\n  \"mcpServers\": {\n    \"xwx-phone\": {\n      \"command\": \"c\",\n      \"args\": []\n    }\n  }\n}\n");
        let out = set("{\"theme\": \"dark\"}", PATH, "xwx-phone", &entry).unwrap();
        assert_eq!(
            read(&out).unwrap(),
            json!({"theme": "dark", "mcpServers": {"xwx-phone": entry}})
        );
        assert!(
            out.starts_with("{\n  \"theme\": \"dark\",\n  \"mcpServers\""),
            "a one-line file becomes readable: {out}"
        );
        let bom = set("\u{feff}{}\n", PATH, "xwx-phone", &entry).unwrap();
        assert!(
            bom.starts_with("\u{feff}{") && read(&bom).unwrap()["mcpServers"]["xwx-phone"] == entry,
            "keeps the BOM"
        );
        let out = set(
            "{\r\n  \"x\": {}\r\n}\r\n",
            &["servers"],
            "xwx-phone",
            &entry,
        )
        .unwrap();
        assert!(
            out.contains("\r\n  \"servers\": {\r\n    \"xwx-phone\""),
            "keeps CRLF: {out:?}"
        );
        let out = set("{\n  \"mcpServers\": {}\n}\n", PATH, "xwx-phone", &entry).unwrap();
        assert_eq!(
            read(&out).unwrap()["mcpServers"]["xwx-phone"]["command"],
            "c"
        );
    }

    #[test]
    fn replaces_in_place_and_refuses_unsafe_files() {
        let src = "{\n  \"mcpServers\": {\n    \"xwx-phone\": {\"command\": \"old\"}\n  },\n  \"tail\": [1, 2]\n}\n";
        let out = set(src, PATH, "xwx-phone", &json!({"command": "new"})).unwrap();
        assert!(out.contains(
            "\"xwx-phone\": {\n      \"command\": \"new\"\n    }\n  },\n  \"tail\": [1, 2]"
        ));
        assert!(set("{\"mcpServers\": [], }", PATH, "x", &json!(1))
            .unwrap_err()
            .contains("不是对象"));
        assert!(set("{\"a\": 1, \"a\": 2}", &[], "a", &json!(1))
            .unwrap_err()
            .contains("两次"));
        assert!(set("{\"a\": /* 没有结束", PATH, "x", &json!(1))
            .unwrap_err()
            .contains("第 1 行"));
        assert!(set("[1]", PATH, "x", &json!(1)).is_err());
        assert!(
            set("{'a': 1}", PATH, "x", &json!(1)).is_err(),
            "loose JSON5 syntax is not accepted"
        );
        assert!(
            set("{\"m\": {\"b\": 1, \"b\": 2}}", PATH, "x", &json!(1))
                .unwrap_err()
                .contains("两次"),
            "nested duplicates are refused"
        );
    }
}
