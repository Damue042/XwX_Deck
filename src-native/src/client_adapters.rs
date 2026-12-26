//! Versioned consumer contracts, using the existing ownership/rollback ledger.
use super::*;
use serde_yaml_ng::Value as Yaml;

fn yaml(source: &str) -> Result<Yaml> {
    serde_yaml_ng::from_str(source).map_err(|_| "YAML 配置无法识别，原文件已保留".into())
}
fn encoded(value: &Value) -> Result<Yaml> {
    serde_yaml_ng::to_value(value).map_err(err)
}
fn output(value: &Yaml) -> Result<String> {
    serde_yaml_ng::to_string(value).map_err(err)
}

fn toml_at<'a>(item: &'a toml_edit::Item, path: &[&str]) -> Option<&'a toml_edit::Item> {
    let mut item = item;
    for key in path {
        item = item.get(key)?;
    }
    if item.is_none() {
        None
    } else {
        Some(item)
    }
}
fn toml_set(item: &mut toml_edit::Item, path: &[&str], value: toml_edit::Item) -> Result<()> {
    if path.is_empty() {
        return Err("TOML 配置字段为空".into());
    }
    let mut item = item;
    for key in &path[..path.len() - 1] {
        if item.is_none() {
            *item = toml_edit::Item::Table(toml_edit::Table::new());
        }
        if !item.is_table_like() {
            return Err("TOML 配置字段类型不匹配，原文件已保留".into());
        }
        item = &mut item[*key];
    }
    if item.is_none() {
        *item = toml_edit::Item::Table(toml_edit::Table::new());
    }
    if !item.is_table_like() {
        return Err("TOML 配置字段类型不匹配，原文件已保留".into());
    }
    item[path[path.len() - 1]] = value;
    Ok(())
}
fn toml_plan(path: &Path, edits: Vec<(Vec<&str>, toml_edit::Item)>) -> Result<Value> {
    let before = read(path)?.unwrap_or_default();
    let mut doc = before
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "TOML 配置无法识别，原文件已保留")?;
    let mut keys = vec![];
    for (path, value) in edits {
        toml_set(doc.as_item_mut(), &path, value)?;
        keys.push(path);
    }
    Ok(
        json!({"file":path,"before":before,"beforeExisted":path.exists(),"content":doc.to_string(),"toml":true,"keys":keys}),
    )
}
pub(super) fn restore_toml(current: &str, plan: &Value) -> Result<String> {
    let mut doc = current.parse::<toml_edit::DocumentMut>().map_err(err)?;
    let before = text(plan, "before")
        .parse::<toml_edit::DocumentMut>()
        .map_err(err)?;
    for key in plan["keys"].as_array().ok_or("TOML 恢复证据损坏")? {
        let path: Vec<_> = key
            .as_array()
            .ok_or("TOML 恢复字段损坏")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let old = toml_at(before.as_item(), &path);
        toml_set(
            doc.as_item_mut(),
            &path,
            old.cloned().unwrap_or(toml_edit::Item::None),
        )?;
    }
    for key in plan["keys"].as_array().ok_or("TOML 恢复证据损坏")? {
        let path: Vec<_> = key
            .as_array()
            .ok_or("TOML 恢复字段损坏")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for depth in (1..path.len()).rev() {
            let prefix = &path[..depth];
            if toml_at(before.as_item(), prefix).is_none()
                && toml_at(doc.as_item(), prefix)
                    .and_then(toml_edit::Item::as_table_like)
                    .is_some_and(|table| table.is_empty())
            {
                toml_set(doc.as_item_mut(), prefix, toml_edit::Item::None)?;
            }
        }
    }
    Ok(doc.to_string())
}

fn model_group(source: &str, name: &str, replacement: Option<&Value>) -> Result<String> {
    let document_value = parsed(source)?;
    let rows = document_value.as_array().ok_or("模型配置必须是列表")?;
    let bytes = clean(source)?;
    let mut ranges = vec![];
    let mut at = ws(&bytes, ws(&bytes, 0) + 1);
    for _ in rows {
        let finish = end(&bytes, at)?;
        ranges.push((at, finish));
        at = ws(&bytes, finish);
        if bytes.get(at) == Some(&b',') {
            at = ws(&bytes, at + 1);
        }
    }
    let matches: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row["name"] == name)
        .map(|(i, _)| i)
        .collect();
    if matches.len() > 1 {
        let mut restored: Vec<_> = rows
            .iter()
            .filter(|row| row["name"] != name)
            .cloned()
            .collect();
        if let Some(value) = replacement {
            restored.push(value.clone());
        }
        return serde_json::to_string_pretty(&restored).map_err(err);
    }
    if let Some(&i) = matches.first() {
        let (mut start, mut finish) = ranges[i];
        let value = replacement.map(Value::to_string).unwrap_or_default();
        if replacement.is_none() {
            if i + 1 < ranges.len() {
                finish = ws(&bytes, finish) + 1;
            } else if i > 0 {
                start = ws(&bytes, ranges[i - 1].1);
            }
        }
        return Ok(format!(
            "{}{}{}",
            &source[..start],
            value,
            &source[finish..]
        ));
    }
    let Some(replacement) = replacement else {
        return Ok(source.into());
    };
    let close = bytes
        .iter()
        .rposition(|b| *b == b']')
        .ok_or("模型列表未结束")?;
    let mut content = source.to_owned();
    // clean() masks a trailing comma. Insert before the final item so either
    // existing comma style remains valid and comments keep their exact bytes.
    if let Some((start, _)) = ranges.last() {
        content.insert_str(*start, &format!("{},\n", replacement));
    } else {
        content.insert_str(close, &replacement.to_string());
    }
    parsed(&content)?;
    Ok(content)
}
fn group_plan(path: &Path, mut group: Value) -> Result<Value> {
    let source = read(path)?.unwrap_or("[]".into());
    let value = parsed(&source)?;
    let before = value
        .as_array()
        .ok_or("模型配置必须是列表")?
        .iter()
        .find(|row| row["name"] == "XwX Deck")
        .cloned();
    if let Some(settings) = before.as_ref().and_then(|row| row.get("settings")) {
        group["settings"] = settings.clone();
    }
    let content = model_group(&source, "XwX Deck", Some(&group))?;
    Ok(
        json!({"file":path,"before":source,"beforeExisted":path.exists(),"content":content,"jsonGroup":true,"beforeGroup":before,"managedGroup":group}),
    )
}
pub(super) fn restore_group(current: &str, plan: &Value) -> Result<String> {
    let value = parsed(current)?;
    let rows = value.as_array().ok_or("模型配置必须是列表")?;
    let group = rows.iter().find(|row| row["name"] == "XwX Deck");
    let before = if plan["beforeGroup"].is_null() {
        None
    } else {
        Some(&plan["beforeGroup"])
    };
    let mut restored = before.cloned();
    if let Some(group) = group {
        if let Some(settings) = group.get("settings").filter(|value| !value.is_null()) {
            // Copilot owns picker preferences. Keep them in an inactive group
            // when Trace stops so the next start can restore the same choices.
            let restored = restored.get_or_insert_with(
                || json!({"name":"XwX Deck","vendor":"customendpoint","models":[]}),
            );
            restored["settings"] = settings.clone();
        } else if let Some(object) = restored.as_mut().and_then(Value::as_object_mut) {
            object.remove("settings");
        }
    }
    model_group(current, "XwX Deck", restored.as_ref())
}

pub(super) fn paths(pilot: &Pilot, id: &str) -> Result<Option<Vec<PathBuf>>> {
    let home = pilot.client_home();
    Ok(Some(match id {
        "kimi-code" => {
            let modern = pilot.wiring_directory("KIMI_CODE_HOME", home.join(".kimi-code"));
            let legacy = pilot.wiring_directory("KIMI_SHARE_DIR", home.join(".kimi"));
            vec![if modern.is_dir() || !legacy.is_dir() {
                modern.join("config.toml")
            } else {
                legacy.join("config.toml")
            }]
        }
        "grok-build" => vec![pilot
            .wiring_directory("GROK_HOME", home.join(".grok"))
            .join("config.toml")],
        // 2.30+ reads config.json; 2.29 and earlier read settings.json.
        "antigravity-cli" => vec![
            home.join(".gemini/config/config.json"),
            home.join(".antigravity/settings.json"),
        ],
        "minimax-code" => vec![minimax_directory(pilot, &home).join("config.yaml")],
        "zcode" => {
            let dir = zcode_data(pilot, &home).join(".zcode/v2");
            vec![dir.join("provider_config.json"), dir.join("config.json")]
        }
        "openchamber" => {
            let mut files = pilot.wiring_paths("opencode")?;
            let dir =
                pilot.wiring_directory("OPENCHAMBER_DATA_DIR", home.join(".config/openchamber"));
            files.push(dir.join("preferences.json"));
            files.push(dir.join("settings.json"));
            files
        }
        "deepseek-harness" => {
            let dir = pilot.wiring_directory("DSH_HOME", home.join(".dsh"));
            let mut files = vec![];
            if let Ok(entries) = fs::read_dir(dir.join("profiles")) {
                for entry in entries.take(128).flatten() {
                    let path = entry.path().join("cordis.patch.yml");
                    if path.is_file() {
                        files.push(path);
                    }
                }
            }
            if files.is_empty() {
                if dir.join("config.yaml").exists() {
                    return Err("请更新 DeepSeek Harness 后重试；原配置已保留".into());
                }
                files.push(dir.join("profiles/desktop/cordis.patch.yml"));
            }
            files.sort();
            files.push(dir.join(".credentials.yaml"));
            files
        }
        "cline" => {
            let dir = pilot.wiring_directory("CLINE_DIR", home.join(".cline"));
            let data = pilot.wiring_directory("CLINE_DATA_DIR", dir.join("data"));
            vec![
                data.join("settings/providers.json"),
                data.join("settings/models.json"),
                data.join("globalState.json"),
                data.join("secrets.json"),
            ]
        }
        "vscode" => {
            let portable = pilot
                .settings
                .other
                .get("clientInstallationLocations")
                .and_then(|locations| locations.get("vscode"))
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .map(|root| root.join("data"));
            let dir = if cfg!(windows) && portable.as_ref().is_some_and(|path| path.is_dir()) {
                let data = portable.unwrap();
                if pilot.isolated
                    && !data.canonicalize().is_ok_and(|path| {
                        path.starts_with(pilot.root.canonicalize().unwrap_or_default())
                    })
                {
                    return Err("便携版配置不在本次隔离目录中".into());
                }
                data.join("user-data/User")
            } else if cfg!(windows) {
                pilot
                    .wiring_directory("APPDATA", home.join("AppData/Roaming"))
                    .join("Code/User")
            } else if cfg!(target_os = "macos") {
                home.join("Library/Application Support/Code/User")
            } else {
                pilot
                    .wiring_directory("XDG_CONFIG_HOME", home.join(".config"))
                    .join("Code/User")
            };
            let mut files = vec![
                dir.join("chatLanguageModels.json"),
                dir.join("settings.json"),
            ];
            // Only profiles registered by VS Code, including explicit default inheritance.
            if let Some(source) = read(&dir.join("globalStorage/storage.json"))? {
                let storage = parsed(&source)?;
                for profile in storage["userDataProfiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(128)
                {
                    let location = profile["location"]
                        .as_str()
                        .or_else(|| profile["location"]["fsPath"].as_str())
                        .unwrap_or("");
                    if location.is_empty() {
                        continue;
                    }
                    let candidate = PathBuf::from(location);
                    let path = if candidate.is_absolute() {
                        candidate
                    } else {
                        dir.join("profiles").join(candidate)
                    };
                    if path.parent() != Some(dir.join("profiles").as_path()) {
                        continue;
                    }
                    if path.is_dir() {
                        if profile["useDefaultFlags"]["languageModels"] != true {
                            files.push(path.join("chatLanguageModels.json"));
                        }
                        if profile["useDefaultFlags"]["settings"] != true {
                            files.push(path.join("settings.json"));
                        }
                    }
                }
            }
            files
        }
        _ => return Ok(None),
    }))
}

// MiniMax Code: $MINIMAX_DATA_DIR, $MAVIS_DATA_DIR, the desktop app's moved
// data folder (<parent>/.minimax), then ~/.minimax.
fn minimax_directory(pilot: &Pilot, home: &Path) -> PathBuf {
    let fallback = home.join(".minimax");
    if pilot.isolated {
        return fallback;
    }
    for variable in ["MINIMAX_DATA_DIR", "MAVIS_DATA_DIR"] {
        let path = pilot.wiring_directory(variable, PathBuf::new());
        if path.is_absolute() {
            return path;
        }
    }
    let stores = if cfg!(windows) {
        let base = pilot.wiring_directory("APPDATA", home.join("AppData/Roaming"));
        vec![
            base.join("MiniMax/minimax-agent-cn-config.json"),
            base.join("MiniMax Agent/minimax-agent-config.json"),
        ]
    } else if cfg!(target_os = "macos") {
        let base = home.join("Library/Application Support");
        vec![
            base.join("MiniMax/minimax-agent-cn-config.json"),
            base.join("MiniMax Agent/minimax-agent-config.json"),
        ]
    } else {
        vec![]
    };
    for store in stores {
        let parent = read(&store)
            .ok()
            .flatten()
            .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            .and_then(|value| {
                value["config"]["localRuntimeDataParentDir"]
                    .as_str()
                    .map(|s| PathBuf::from(s.trim()))
            })
            .filter(|path| path.is_absolute());
        if let Some(parent) = parent {
            return parent.join(".minimax");
        }
    }
    fallback
}

// ZCode reads HOME first on Windows too, then an absolute dataBaseDir.
fn zcode_data(pilot: &Pilot, home: &Path) -> PathBuf {
    let mut base = home.to_path_buf();
    if !pilot.isolated && cfg!(windows) {
        let candidate = pilot.wiring_directory("HOME", PathBuf::new());
        if candidate.is_absolute() {
            base = candidate;
        }
    }
    read(&base.join(".zcode/v2/setting.json"))
        .ok()
        .flatten()
        .and_then(|source| serde_json::from_str::<Value>(&source).ok())
        .and_then(|value| {
            value["dataBaseDir"]
                .as_str()
                .map(|s| PathBuf::from(s.trim()))
        })
        .filter(|path| path.is_absolute())
        .unwrap_or(base)
}

// Preserve the original YAML bytes (including !!js entries and comments).
// DSH applies the last config row for each id. Append our merged overrides.
fn dsh_plan(path: &Path, base: &str, model: &str, api: &str, metadata: &Value) -> Result<Value> {
    let before = read(path)?.unwrap_or_default();
    let rows = yaml(if before.trim().is_empty() {
        "[]"
    } else {
        &before
    })?;
    let rows = rows
        .as_sequence()
        .ok_or("Harness 配置必须是 patch 列表，原文件已保留")?;
    let mut provider =
        encoded(&json!({"id":"llm-pi-ai","name":"@deepseek-ai/dsh-llm-pi-ai","config":{}}))?;
    let mut selection = encoded(&json!({"id":"agent-default-model","config":{}}))?;
    for row in rows {
        if row["id"].as_str() == Some("llm-pi-ai") {
            provider = row.clone();
        }
        if row["id"].as_str() == Some("agent-default-model") {
            selection = row.clone();
        }
    }
    if !provider.is_mapping()
        || !selection.is_mapping()
        || (!provider["config"].is_null() && !provider["config"].is_mapping())
        || (!selection["config"].is_null() && !selection["config"].is_mapping())
        || (!provider["config"]["providers"].is_null()
            && !provider["config"]["providers"].is_mapping())
    {
        return Err("Harness 模型配置格式无法识别，原文件已保留".into());
    }
    if provider["config"].is_null() {
        provider["config"] = encoded(&json!({}))?;
    }
    if provider["config"]["providers"].is_null() {
        provider["config"]["providers"] = encoded(&json!({}))?;
    }
    let mut spec = json!({"id":DSH_DEFAULT_MODEL,"name":model});
    if let Some(context) = metadata
        .get("contextWindow")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        spec["contextWindow"] = json!(context);
    }
    if let Some(max) = metadata
        .get("maxOutputTokens")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        spec["maxTokens"] = json!(max);
    }
    let input: Vec<_> = metadata["inputModalities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| *value == "text" || *value == "image")
        .cloned()
        .collect();
    spec["input"] = if input.is_empty() {
        json!(["text"])
    } else {
        json!(input)
    };
    provider["config"]["providers"]["xwx-deck"] = encoded(
        &json!({"displayName":"XwX Deck","apiKeyEnv":"XWX_DECK_GATEWAY_KEY","api":api,"baseURL":base,"models":[spec]}),
    )?;
    if selection["config"].is_null() {
        selection["config"] = encoded(&json!({}))?;
    }
    selection["config"]["provider"] = Yaml::String("xwx-deck".into());
    selection["config"]["model"] = Yaml::String(DSH_DEFAULT_MODEL.into());
    // Effort belongs to the old model. Do not carry it into a different one.
    if let Some(config) = selection["config"].as_mapping_mut() {
        config.remove(Yaml::String("reasoningEffort".into()));
    }
    let block = format!(
        "# XwX Deck managed models begin\n{}# XwX Deck managed models end\n",
        output(&Yaml::Sequence(vec![provider, selection]))?
    );
    // Remove the empty-list placeholder only; preserve the header and comments.
    let mut content = if rows.is_empty() {
        before
            .lines()
            .filter(|line| line.trim() != "[]")
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    } else {
        before.clone()
    };
    while let Some(start) = content.find("# XwX Deck managed models begin") {
        let end = content[start..]
            .find("# XwX Deck managed models end")
            .map(|end| start + end + "# XwX Deck managed models end".len())
            .unwrap_or(content.len());
        content.replace_range(start..end, "");
    }
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&block);
    yaml(&content)?;
    Ok(
        json!({"file":path,"before":before,"beforeExisted":path.exists(),"content":content,"yamlBlock":true,"block":block}),
    )
}
pub(super) fn restore_yaml_block(current: &str, plan: &Value) -> Result<String> {
    let block = text(plan, "block");
    if current == text(plan, "before") {
        return Ok(current.into());
    }
    if block.is_empty() {
        return Err("Harness 恢复证据损坏".into());
    }
    let expected = yaml(block)?;
    let mut starts = vec![];
    let mut offset = 0;
    for line in current.split_inclusive('\n') {
        if line.starts_with("- ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    let mut ranges = vec![];
    for (i, start) in starts.iter().enumerate() {
        let finish = starts.get(i + 1).copied().unwrap_or(current.len());
        let row = yaml(&current[*start..finish])?;
        let row = row
            .as_sequence()
            .and_then(|rows| rows.first())
            .ok_or("Harness 恢复配置不是条目列表")?
            .clone();
        ranges.push((*start, finish, row));
    }
    let mut removals = vec![];
    for row in expected.as_sequence().ok_or("Harness 恢复证据损坏")? {
        let candidate = ranges
            .iter()
            .rfind(|(_, _, actual)| actual["id"] == row["id"]);
        let Some(candidate) = candidate else {
            continue;
        };
        removals.push((candidate.0, candidate.1));
    }
    removals.sort();
    let mut restored = current.to_owned();
    for (start, finish) in removals.into_iter().rev() {
        let comments = current[start..finish]
            .split_inclusive('\n')
            .filter(|line| {
                line.trim_start().starts_with('#') && !line.contains("XwX Deck managed models")
            })
            .collect::<String>();
        restored.replace_range(start..finish, &comments);
    }
    restored = restored
        .replace("# XwX Deck managed models begin\n", "")
        .replace("# XwX Deck managed models end\n", "");
    if restored
        .lines()
        .all(|line| line.trim().is_empty() || line.trim().starts_with('#'))
    {
        restored.push_str("[]\n");
    }
    Ok(restored)
}

// DSH's desktop credentials are a versioned YAML map, not the CLI's .env.
// Edit just the dedicated non-secret loopback key; all other bytes survive.
fn credential_plan(path: &Path) -> Result<Value> {
    let before = read(path)?.unwrap_or_default();
    let value = yaml(if before.trim().is_empty() {
        "{}"
    } else {
        &before
    })?;
    if !value.is_mapping()
        || (!value.is_null() && value["version"].as_i64().is_some_and(|v| v != 1))
    {
        return Err("Harness 凭据格式无法识别，原文件已保留".into());
    }
    if !before.trim().is_empty() && value["version"].as_i64() != Some(1) {
        return Err("Harness 凭据版本无法识别，原文件已保留".into());
    }
    let key = "XWX_DECK_GATEWAY_KEY";
    let old = value["refs"][key].as_str();
    let mut content = before.clone();
    if before.trim().is_empty() {
        content = "version: 1\nrefs:\n".into();
    }
    if old.is_some() {
        // Require an ordinary block scalar so unrelated secrets and comments are retained.
        let re = regex::Regex::new(r"(?m)^([ \t]+)XWX_DECK_GATEWAY_KEY:[^\r\n]*").unwrap();
        if re.find_iter(&content).count() != 1 {
            return Err("Harness 凭据字段无法安全编辑，原文件已保留".into());
        }
        content = re
            .replace(&content, "${1}XWX_DECK_GATEWAY_KEY: xwx-deck")
            .into_owned();
    } else {
        let re = regex::Regex::new(r"(?m)^refs:[ \t]*(?:#[^\r\n]*)?\r?$").unwrap();
        if let Some(found) = re.find(&content) {
            content.insert_str(found.end(), "\n  XWX_DECK_GATEWAY_KEY: xwx-deck");
        } else if value["refs"]
            .as_mapping()
            .is_some_and(|refs| refs.is_empty())
        {
            // Harness serializes an empty store as `refs: {}` after writing
            // its browser grant. Expand only this empty map, retaining records.
            let empty =
                regex::Regex::new(r"(?m)^(refs:[ \t]*)\{\}([ \t]*(?:#[^\r\n]*)?)(\r?)$").unwrap();
            if empty.find_iter(&content).count() != 1 {
                return Err("Harness refs 格式无法安全编辑，原文件已保留".into());
            }
            content = empty
                .replace(
                    &content,
                    "${1}${2}${3}\n  XWX_DECK_GATEWAY_KEY: xwx-deck${3}",
                )
                .into_owned();
        } else if value["refs"].is_null() {
            if !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str("refs:\n  XWX_DECK_GATEWAY_KEY: xwx-deck\n");
        } else {
            return Err("Harness refs 格式无法安全编辑，原文件已保留".into());
        }
    }
    if yaml(&content)?["refs"][key].as_str() != Some("xwx-deck") {
        return Err("Harness 凭据未能写入，原文件已保留".into());
    }
    Ok(
        json!({"file":path,"before":before,"beforeExisted":path.exists(),"content":content,"yamlMapping":true,"beforeKey":old}),
    )
}
pub(super) fn restore_yaml_mapping(current: &str, plan: &Value) -> Result<String> {
    let value = yaml(current)?;
    let key = value["refs"]["XWX_DECK_GATEWAY_KEY"].as_str();
    if key == plan["beforeKey"].as_str() {
        return Ok(current.into());
    }
    let re = regex::Regex::new(r"(?m)^([ \t]+)XWX_DECK_GATEWAY_KEY:[^\r\n]*(?:\r?\n|$)").unwrap();
    if re.find_iter(current).count() != 1 {
        return Err("Harness 凭据恢复字段无法识别".into());
    }
    let replacement = plan["beforeKey"]
        .as_str()
        .map(|v| format!("${{1}}XWX_DECK_GATEWAY_KEY: {}\n", json!(v)))
        .unwrap_or_default();
    let mut restored = re.replace(current, replacement.as_str()).into_owned();
    if yaml(&restored)?["refs"].is_null() {
        let header = regex::Regex::new(r"(?m)^refs:[ \t]*(#[^\r\n]*)?\r?$").unwrap();
        restored = header.replace(&restored, "refs: {} $1").into_owned();
    }
    Ok(restored)
}

fn vscode_token_limits(model: &mut Value, entry: &Value) {
    let positive = |value: &Value| value.as_u64().filter(|value| *value > 0);
    let context = positive(&entry["contextWindow"]);
    let recommended = positive(&entry["recommendedContextWindow"]);
    let budget = match (context, recommended) {
        (Some(context), Some(recommended)) => Some(context.min(recommended)),
        (context, recommended) => context.or(recommended),
    };
    if let Some(context) = context {
        model["contextWindow"] = json!(context);
    }
    let output = positive(&entry["maxOutputTokens"])
        .map(|output| budget.map_or(output, |budget| output.min(budget)));
    if let Some(output) = output {
        model["maxOutputTokens"] = json!(output);
    }
    let input = positive(&entry["maxInputTokens"]);
    let input = match (budget, output) {
        (Some(budget), Some(output)) => {
            let remaining = budget.saturating_sub(output);
            Some(input.map_or(remaining, |input| input.min(remaining)))
        }
        _ => input,
    };
    if let Some(input) = input {
        model["maxInputTokens"] = json!(input);
    }
}

fn vscode_reasoning(model: &mut Value, entry: &Value, api_type: &str) {
    if let Some(thinking) = entry["reasoning"].as_bool() {
        model["thinking"] = json!(thinking);
    }
    if let Some(streaming) = entry["streaming"].as_bool() {
        model["streaming"] = json!(streaming);
    }
    if entry["reasoning"] != true {
        return;
    }
    if let Some(levels) = entry["reasoningLevels"].as_array() {
        let mut efforts = vec![];
        for level in levels.iter().filter_map(Value::as_str) {
            let level = level.trim().to_ascii_lowercase();
            if !level.is_empty() && !efforts.contains(&level) {
                efforts.push(level);
            }
        }
        model["supportsReasoningEffort"] = json!(efforts);
        if !efforts.is_empty() {
            model["reasoningEffortFormat"] = json!(api_type);
            if let Some(default) = entry["defaultReasoningLevel"]
                .as_str()
                .filter(|default| efforts.iter().any(|effort| effort == *default))
            {
                model["defaultReasoningEffort"] = json!(default);
            }
        }
    }
    if api_type == "messages" {
        if let Some(adaptive) = entry["adaptiveThinking"].as_bool() {
            model["adaptiveThinking"] = json!(adaptive);
        }
        if let (Some(minimum), Some(maximum)) = (
            entry["minThinkingBudget"].as_u64(),
            entry["maxThinkingBudget"].as_u64(),
        ) {
            let maximum = model["maxOutputTokens"]
                .as_u64()
                .map_or(maximum, |output| maximum.min(output.saturating_sub(1)));
            if minimum > 0 && minimum <= maximum {
                model["minThinkingBudget"] = json!(minimum);
                model["maxThinkingBudget"] = json!(maximum);
            }
        }
    }
}

fn vscode_model_group(
    entries: &Value,
    selected: &str,
    base: &str,
    fallback_api: &str,
) -> Result<Value> {
    let mut rows = entries.as_array().cloned().unwrap_or_default();
    if !selected.is_empty() && !rows.iter().any(|entry| entry["id"] == selected) {
        rows.insert(0, json!({"id": selected}));
    }
    let mut seen = std::collections::HashSet::new();
    let mut models = vec![];
    for entry in rows {
        let id = text(&entry, "id");
        if super::checked_model("vscode", id).is_err()
            || catalog::metadata::unavailable(&entry)
            || catalog::metadata::non_conversational(&entry)
            || !seen.insert(id.to_owned())
        {
            continue;
        }
        let wire = catalog::preferred_wire(&entry["protocols"], "anthropic-messages")
            .unwrap_or(fallback_api);
        let (api_type, endpoint) = match wire {
            "responses" | "openai-responses" => ("responses", "responses"),
            "anthropic" | "messages" | "anthropic-messages" => ("messages", "messages"),
            _ => ("chat-completions", "chat/completions"),
        };
        let mut model = json!({
            "id": id, "name": id, "url": format!("{base}/{endpoint}"),
            "apiType": api_type,
            "toolCalling": entry["toolCalling"].as_bool().unwrap_or(true),
            "requestHeaders": {"Authorization": "Bearer xwx-deck"}
        });
        vscode_token_limits(&mut model, &entry);
        vscode_reasoning(&mut model, &entry, api_type);
        if let Some(vision) = entry["vision"].as_bool() {
            model["vision"] = json!(vision);
        }
        models.push(model);
    }
    if !selected.is_empty() && !models.iter().any(|entry| entry["id"] == selected) {
        return Err("所选模型不可用于 Copilot Chat，请选择可用的对话模型".into());
    }
    Ok(json!({"name": "XwX Deck", "vendor": "customendpoint", "models": models}))
}

pub(super) fn vscode_direct_plans(pilot: &Pilot, provider: &Provider) -> Result<Vec<Value>> {
    let entries = pilot.local_catalog(provider)?;
    let fallback = catalog::wire(&pilot.root, provider, None, "anthropic-messages");
    let mut group = vscode_model_group(&entries, "", "", &fallback)?;
    if !provider.subscription_account_id.is_empty() || provider.oauth {
        group["models"] = json!([]);
    } else {
        for model in group["models"].as_array_mut().unwrap() {
            let wire = text(model, "apiType").to_owned();
            let base = extension::endpoint(
                provider,
                if wire == "messages" {
                    "anthropic-messages"
                } else {
                    &wire
                },
            )
            .unwrap_or_else(|| Pilot::api_root(&provider.base_url));
            model["url"] = json!(format!(
                "{}/{}",
                base.trim_end_matches('/'),
                if wire == "chat-completions" {
                    "chat/completions"
                } else {
                    &wire
                }
            ));
            model["requestHeaders"] =
                json!({"Authorization": format!("Bearer {}", provider.bearer_token)});
        }
    }
    pilot
        .wiring_paths("vscode")?
        .iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name == "chatLanguageModels.json")
        })
        .map(|path| group_plan(path, group.clone()))
        .collect()
}

pub(super) fn plan(
    pilot: &Pilot,
    id: &str,
    port: u16,
    route: &Value,
) -> Result<Option<Vec<Value>>> {
    if ![
        "deepseek-harness",
        "cline",
        "vscode",
        "kimi-code",
        "grok-build",
        "antigravity-cli",
        "minimax-code",
        "zcode",
        "openchamber",
    ]
    .contains(&id)
    {
        return Ok(None);
    }
    if matches!(
        id,
        "antigravity-cli" | "minimax-code" | "zcode" | "openchamber"
    ) {
        return community_plan(pilot, id, port, route).map(Some);
    }
    let paths = pilot.wiring_paths(id)?;
    let model = text(route, "model");
    let base = format!("http://127.0.0.1:{port}/clients/{id}/v1");
    let provider = pilot
        .settings
        .connections
        .iter()
        .find(|p| p.id == text(route, "providerId"))
        .ok_or("模型服务不存在")?;
    let metadata = read(&provider_cache_for_adapter(&pilot.root, provider))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<Value>(&v).ok())
        .and_then(|v| {
            v["entries"]
                .as_array()
                .and_then(|rows| rows.iter().find(|m| m["id"] == model).cloned())
        })
        .unwrap_or(json!({}));
    let wire = catalog::wire(&pilot.root, provider, Some(model), "anthropic-messages");
    let api = match wire.as_str() {
        "responses" | "openai-responses" => "openai-responses",
        "anthropic" | "messages" | "anthropic-messages" => "anthropic-messages",
        _ => "openai-completions",
    };
    let mut plans = vec![];
    if id == "kimi-code" || id == "grok-build" {
        // Native sessions retain this catalog alias across route/model changes.
        // The model field below remains the precise selected upstream model.
        let key = if id == "grok-build" {
            "xwx_deck_default"
        } else {
            "xwx_deck/default"
        }
        .to_owned();
        let string = |s: &str| toml_edit::value(s);
        let mut edits = if id == "kimi-code" {
            vec![
                (vec!["providers", "xwx_deck", "type"], string("kimi")),
                (vec!["providers", "xwx_deck", "base_url"], string(&base)),
                (vec!["providers", "xwx_deck", "api_key"], string("xwx-deck")),
                (vec!["models", &key, "provider"], string("xwx_deck")),
                (vec!["models", &key, "model"], string(model)),
                (
                    vec!["models", &key, "max_context_size"],
                    toml_edit::value(metadata["contextWindow"].as_i64().unwrap_or(128000)),
                ),
                (vec!["default_model"], string(&key)),
            ]
        } else {
            vec![
                (vec!["model", &key, "model"], string(model)),
                (vec!["model", &key, "name"], string(model)),
                (vec!["model", &key, "base_url"], string(&base)),
                (vec!["model", &key, "api_key"], string("xwx-deck")),
                (
                    vec!["model", &key, "api_backend"],
                    string("chat_completions"),
                ),
                (vec!["models", "default"], string(&key)),
            ]
        };
        if id == "grok-build" {
            edits.push((vec!["features", "campaigns"], toml_edit::value(false)));
        }
        if id == "kimi-code"
            && paths[0]
                != pilot
                    .wiring_directory("KIMI_SHARE_DIR", pilot.client_home().join(".kimi"))
                    .join("config.toml")
        {
            let mut caps = toml_edit::Array::new();
            caps.push("tool_use");
            edits.push((vec!["models", &key, "capabilities"], toml_edit::value(caps)));
        }
        plans.push(toml_plan(&paths[0], edits)?);
    } else if id == "deepseek-harness" {
        let dsh_base = if api == "anthropic-messages" {
            base.trim_end_matches("/v1")
        } else {
            &base
        };
        for path in &paths[..paths.len() - 1] {
            plans.push(dsh_plan(path, dsh_base, model, api, &metadata)?);
        }
        plans.push(credential_plan(paths.last().unwrap())?);
    } else if id == "cline" {
        if !pilot.client_discovery().management_supported(id) {
            return Err("当前 Cline 版本不支持此配置方式，请更新后重试".into());
        }
        plans.push(json_plan(
            &paths[0],
            vec![
                (vec!["version"], json!(1)),
                (vec!["lastUsedProvider"], json!("openai-compatible")),
                (
                    vec!["providers", "openai-compatible", "settings", "provider"],
                    json!("openai-compatible"),
                ),
                (
                    vec!["providers", "openai-compatible", "settings", "model"],
                    json!(model),
                ),
                (
                    vec!["providers", "openai-compatible", "settings", "baseUrl"],
                    json!(base),
                ),
                (
                    vec!["providers", "openai-compatible", "settings", "apiKey"],
                    json!("xwx-deck"),
                ),
            ],
        )?);
        // Cline refreshes model capabilities and tokenSource at startup. Own
        // only the route and selection, so those refreshes remain untouched.
        plans.push(json_plan(
            &paths[1],
            vec![
                (
                    vec!["providers", "openai-compatible", "provider", "name"],
                    json!("OpenAI Compatible"),
                ),
                (
                    vec!["providers", "openai-compatible", "provider", "baseUrl"],
                    json!(base),
                ),
                (
                    vec![
                        "providers",
                        "openai-compatible",
                        "provider",
                        "defaultModelId",
                    ],
                    json!(model),
                ),
                (
                    vec!["providers", "openai-compatible", "models", model, "id"],
                    json!(model),
                ),
                (
                    vec!["providers", "openai-compatible", "models", model, "name"],
                    json!(model),
                ),
            ],
        )?);
        plans.push(json_plan(
            &paths[2],
            vec![
                (vec!["actModeApiProvider"], json!("openai")),
                (vec!["planModeApiProvider"], json!("openai")),
                (vec!["actModeOpenAiModelId"], json!(model)),
                (vec!["planModeOpenAiModelId"], json!(model)),
                (vec!["openAiBaseUrl"], json!(base)),
                (vec!["actModeOpenAiModelInfo"], Value::Null),
                (vec!["planModeOpenAiModelInfo"], Value::Null),
            ],
        )?);
        plans.push(json_plan(
            &paths[3],
            vec![(vec!["openAiApiKey"], json!("xwx-deck"))],
        )?);
    } else {
        if !pilot.client_discovery().management_supported(id) {
            return Err("未检测到支持当前模型配置格式的 VS Code。请更新至 1.122 或更新版本，并更新 Copilot Chat、重载窗口后重试。".into());
        }
        let group = vscode_model_group(&pilot.local_catalog(provider)?, model, &base, api)?;
        for path in &paths {
            if path
                .file_name()
                .is_some_and(|name| name == "chatLanguageModels.json")
            {
                plans.push(group_plan(path, group.clone())?);
            } else {
                plans.push(json_plan(
                    path,
                    vec![(vec!["chat.defaultModel"], json!(model))],
                )?);
            }
        }
    }
    Ok(Some(plans))
}
fn provider_cache_for_adapter(root: &Path, provider: &Provider) -> PathBuf {
    root.join(format!(
        "provider-{}-models.json",
        &storage::digest(provider.id.as_bytes())[..24]
    ))
}

// Antigravity, MiniMax Code, ZCode and OpenChamber, as their current releases
// read them. Each writes only Deck-owned entries and the selected model.
fn community_plan(pilot: &Pilot, id: &str, port: u16, route: &Value) -> Result<Vec<Value>> {
    let paths = pilot.wiring_paths(id)?;
    let model = text(route, "model");
    let base = format!("http://127.0.0.1:{port}/clients/{id}");
    let provider = pilot
        .settings
        .connections
        .iter()
        .find(|p| p.id == text(route, "providerId"))
        .ok_or("模型服务不存在")?;
    let entry = pilot
        .local_catalog(provider)
        .ok()
        .and_then(|rows| {
            rows.as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == model).cloned())
        })
        .unwrap_or(json!({}));
    let positive = |key: &str| entry[key].as_u64().filter(|n| *n > 0);
    let context = positive("contextWindow");
    let output = positive("maxOutputTokens").map(|n| n.min(128_000));
    let image = entry["vision"] == true
        || entry["inputModalities"]
            .as_array()
            .is_some_and(|input| input.iter().any(|v| v == "image"));
    let levels: Vec<String> = if entry["reasoning"] == true {
        entry["reasoningLevels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|level| level.trim().to_ascii_lowercase())
            .filter(|level| !level.is_empty() && level != "none")
            .fold(vec![], |mut out, level| {
                if !out.contains(&level) {
                    out.push(level);
                }
                out
            })
    } else {
        vec![]
    };
    let mut plans = vec![];
    match id {
        "antigravity-cli" => {
            // Write the file each installed version reads. A missing legacy
            // directory means only 2.30+ is present.
            let legacy = paths[1].parent().is_some_and(Path::exists);
            let modern = paths[0].parent().is_some_and(Path::exists) || !legacy;
            for (path, wanted) in [(&paths[0], modern), (&paths[1], legacy)] {
                if !wanted {
                    continue;
                }
                // The picker reads <url>/v1/models and the chat endpoint below it.
                // An inline list or remote catalog would hide the Gateway models.
                plans.push(json_plan_removing(
                    path,
                    vec![
                        (
                            vec!["gateway"],
                            json!({"enabled":true,"url":base,"apiKey":"xwx-deck","wireProtocol":"openai"}),
                        ),
                        (vec!["models", "defaultModelId"], json!(model)),
                    ],
                    vec![vec!["models", "list"], vec!["models", "listSource"]],
                )?);
            }
        }
        "minimax-code" => {
            let key = minimax_model_key(model);
            let mut spec = json!({"name":model,"reasoning":!levels.is_empty(),"compat":{"allowEmptySignature":true}});
            if context.is_some() || output.is_some() {
                let mut limit = json!({});
                if let Some(context) = context {
                    limit["context"] = json!(context);
                }
                if let Some(output) = output {
                    limit["output"] = json!(output);
                }
                spec["limit"] = limit;
            }
            if !levels.is_empty() {
                spec["thinking"] = json!({"effortOptions":levels});
                if levels.iter().any(|level| level == "high") {
                    spec["thinking"]["defaultEffort"] = json!("high");
                }
            }
            if image {
                spec["capabilities"] = json!({"support_image":true});
            }
            let entry = json!({"name":"XwX Deck","kind":"custom","enabled":true,"api":"anthropic-messages","options":{"apiKey":"xwx-deck","baseURL":base,"authMode":"api-key","headers":{"User-Agent":"minimax-code"}},"models":{key.clone():spec}});
            plans.push(minimax_plan(
                &paths[0],
                &entry,
                &format!("custom_provider:xwx_deck/{key}"),
            )?);
        }
        "zcode" => {
            let mut properties = json!({"inputFormat":{"supportsImage":image}});
            if let Some(context) = context {
                properties["contextWindow"] = json!(context);
            }
            let mut config = json!({"properties":properties});
            let mut specs = serde_json::Map::new();
            if let Some(output) = output {
                specs.insert("maxOutputTokens".into(), json!({"max":output}));
            }
            if !levels.is_empty() {
                specs.insert("reasoningLevel".into(), json!({"values":levels}));
            }
            if !specs.is_empty() {
                config["optionSpecs"] = Value::Object(specs);
            }
            let provider_rule = json!({"providerId":"xwx_deck","providerName":"XwX Deck","enabled":true,"config":{"group":"standard-personal","access":{"type":"api-key","apiKey":"xwx-deck"},"api":{"type":"anthropic-messages","baseUrl":base},"personalModelIds":[model],"modelOrder":[model]}});
            let model_rule = json!({"providerId":"xwx_deck","modelId":model,"config":config});
            plans.push(rows_plan(
                &paths[0],
                vec![
                    (
                        vec!["config", "providerConfigRules", "providerRules"],
                        provider_rule,
                    ),
                    (
                        vec!["config", "modelConfigRules", "providerModelRules"],
                        model_rule,
                    ),
                ],
            )?);
            // ZCode before 3.14 reads config.json. Later releases only import
            // it once, so an absent file is not created.
            if paths[1].exists() {
                let mut limit = json!({});
                if let Some(context) = context {
                    limit["context"] = json!(context);
                }
                if let Some(output) = output {
                    limit["output"] = json!(output);
                }
                let input = if image {
                    json!(["text", "image"])
                } else {
                    json!(["text"])
                };
                plans.push(json_plan(
                    &paths[1],
                    vec![(
                        vec!["provider", "xwx_deck"],
                        json!({"name":"XwX Deck","kind":"anthropic","enabled":true,"source":"custom","options":{"apiKey":"xwx-deck","baseURL":base},"models":{model:{"name":model,"limit":limit,"modalities":{"input":input,"output":["text"]}}}}),
                    )],
                )?);
            }
        }
        _ => {
            // OpenChamber's bundled OpenCode reads the OpenCode config. Use a
            // separate provider so OpenCode's own route stays independent.
            let original = read(&paths[0])?.unwrap_or("{}".into());
            let (section, opencode, key) = opencode_provider(&original, &base, model)?;
            plans.push(json_plan(
                &paths[0],
                vec![(vec![section, "xwx_deck_openchamber"], opencode)],
            )?);
            let selected = json!(format!("xwx_deck_openchamber/{key}"));
            let preferences = &paths[paths.len() - 2];
            let settings = &paths[paths.len() - 1];
            let has_preferences = match read(preferences)? {
                None => false,
                Some(source) => {
                    let value = parsed(&source)?;
                    if value["version"] != 1 || !value["fields"].is_object() {
                        return Err("OpenChamber 偏好文件格式无法识别，原文件已保留".into());
                    }
                    true
                }
            };
            if has_preferences {
                plans.push(json_plan_removing(
                    preferences,
                    vec![(
                        vec!["fields", "defaultModel"],
                        json!({"value":selected,"updatedAt":millis() as u64}),
                    )],
                    vec![vec!["fields", "defaultVariant"]],
                )?);
            }
            // Older builds read settings.json alone; newer ones keep a copy.
            if !has_preferences || settings.exists() {
                plans.push(json_plan_removing(
                    settings,
                    vec![(vec!["defaultModel"], selected)],
                    vec![vec!["defaultVariant"]],
                )?);
            }
        }
    }
    Ok(plans)
}

// Arrays whose rows are owned by providerId. Restoring removes only those rows.
fn rows_plan(path: &Path, rows: Vec<(Vec<&str>, Value)>) -> Result<Value> {
    let source = read(path)?.unwrap_or("{}".into());
    let value = parsed(&source)?;
    let mut content = source.clone();
    if value.get("schemaVersion").is_none() {
        content = patch(&content, &["schemaVersion"], Some(&json!(1)))?;
    }
    let mut ledger = vec![];
    let empty = vec![];
    for (keys, row) in rows {
        let current = value_at(&value, &keys);
        let list = match current {
            Some(list) => list
                .as_array()
                .ok_or("ZCode 规则必须是列表，原文件已保留")?,
            None => &empty,
        };
        let owned: Vec<_> = list
            .iter()
            .filter(|item| item["providerId"] == "xwx_deck")
            .cloned()
            .collect();
        let mut next: Vec<_> = list
            .iter()
            .filter(|item| item["providerId"] != "xwx_deck")
            .cloned()
            .collect();
        next.push(row);
        content = patch(&content, &keys, Some(&json!(next)))?;
        ledger.push(json!({"path":keys,"existed":current.is_some(),"before":owned}));
    }
    Ok(
        json!({"file":path,"before":source,"beforeExisted":path.exists(),"content":content,"jsonRows":true,"rows":ledger}),
    )
}
pub(super) fn restore_rows(current: &str, plan: &Value) -> Result<String> {
    let mut restored = current.to_owned();
    for spec in plan["rows"].as_array().ok_or("ZCode 恢复证据损坏")? {
        let keys: Vec<_> = spec["path"]
            .as_array()
            .ok_or("ZCode 恢复字段损坏")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let value = parsed(&restored)?;
        let Some(list) = value_at(&value, &keys).and_then(Value::as_array) else {
            continue;
        };
        let mut next: Vec<_> = list
            .iter()
            .filter(|item| item["providerId"] != "xwx_deck")
            .cloned()
            .collect();
        next.extend(spec["before"].as_array().into_iter().flatten().cloned());
        let replacement = if next.is_empty() && spec["existed"] != true {
            None
        } else {
            Some(json!(next))
        };
        restored = patch(&restored, &keys, replacement.as_ref())?;
    }
    Ok(restored)
}

// Byte ranges of YAML lines, without their line endings.
fn yaml_lines(source: &str) -> Vec<(usize, usize, &str)> {
    let mut offset = 0;
    source
        .split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            (start, offset, line.trim_end_matches(['\n', '\r']))
        })
        .collect()
}
// A top-level key and its indented body, ending before trailing blank lines.
fn yaml_top(source: &str, key: &str) -> Option<(usize, usize, String)> {
    let lines = yaml_lines(source);
    let header = lines.iter().position(|(_, _, line)| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'))
    })?;
    let mut end = lines[header].1;
    for (_, finish, line) in &lines[header + 1..] {
        if line.is_empty() || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            break;
        }
        end = *finish;
    }
    let tail = lines[header].2[key.len() + 1..].trim().to_owned();
    Some((lines[header].0, end, tail))
}
fn yaml_scalar(source: &str, key: &str, value: Option<&str>) -> String {
    let line = value.map(|v| format!("{key}: {}\n", json!(v)));
    let mut content = source.to_owned();
    if let Some((start, end, _)) = yaml_top(source, key) {
        content.replace_range(start..end, line.as_deref().unwrap_or(""));
    } else if let Some(line) = line {
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&line);
    }
    content
}
// Replace or remove custom_provider.xwx_deck, keeping the other providers' bytes.
fn yaml_owned_entry(source: &str, entry: Option<&Value>) -> Result<String> {
    let block = |indent: &str| -> Result<String> {
        let Some(entry) = entry else {
            return Ok(String::new());
        };
        let text = output(&encoded(&json!({"xwx_deck": entry}))?)?;
        Ok(text
            .lines()
            .map(|line| format!("{indent}{line}\n"))
            .collect())
    };
    let mut content = source.to_owned();
    let Some((start, end, tail)) = yaml_top(source, "custom_provider") else {
        if entry.is_none() {
            return Ok(content);
        }
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!("custom_provider:\n{}", block("  ")?));
        return Ok(content);
    };
    if tail == "{}" {
        let replacement = if entry.is_some() {
            format!("custom_provider:\n{}", block("  ")?)
        } else {
            "custom_provider: {}\n".into()
        };
        let finish = source[start..]
            .find('\n')
            .map(|n| start + n + 1)
            .unwrap_or(source.len());
        content.replace_range(start..finish, &replacement);
        return Ok(content);
    }
    if !tail.is_empty() && !tail.starts_with('#') {
        return Err("MiniMax Code 的 custom_provider 格式无法安全编辑，原文件已保留".into());
    }
    let body: Vec<_> = yaml_lines(&source[..end])
        .into_iter()
        .filter(|(at, _, line)| {
            *at > start && !line.trim().is_empty() && !line.trim_start().starts_with('#')
        })
        .collect();
    let indent = body
        .first()
        .map(|(_, _, line)| line[..line.len() - line.trim_start().len()].to_owned())
        .unwrap_or_else(|| "  ".into());
    let own = body.iter().position(|(_, _, line)| {
        line.starts_with(&indent)
            && line[indent.len()..].starts_with("xwx_deck:")
            && !line[indent.len()..].starts_with([' ', '\t'])
    });
    let replacement = block(&indent)?;
    if let Some(own) = own {
        let from = body[own].0;
        let mut to = body[own].1;
        for (_, finish, line) in &body[own + 1..] {
            let depth = line.len() - line.trim_start().len();
            if depth <= indent.len() {
                break;
            }
            to = *finish;
        }
        content.replace_range(from..to, &replacement);
    } else if entry.is_some() {
        let insert = if source[..end].ends_with('\n') {
            end
        } else {
            content.insert(end, '\n');
            end + 1
        };
        content.insert_str(insert, &replacement);
    }
    if entry.is_none()
        && yaml(&content)?["custom_provider"]
            .as_mapping()
            .is_none_or(|m| m.is_empty())
    {
        if let Some((start, end, _)) = yaml_top(&content, "custom_provider") {
            content.replace_range(start..end, "custom_provider: {}\n");
        }
    }
    Ok(content)
}
fn minimax_plan(path: &Path, entry: &Value, selected: &str) -> Result<Value> {
    let before = read(path)?.unwrap_or_default();
    let value = yaml(if before.trim().is_empty() {
        "{}"
    } else {
        &before
    })?;
    if !value.is_mapping() {
        return Err("MiniMax Code 配置格式无法识别，原文件已保留".into());
    }
    let previous_entry: Value =
        serde_json::to_value(&value["custom_provider"]["xwx_deck"]).map_err(err)?;
    let previous_default = value["defaultModel"].as_str().map(String::from);
    let previous_variant = value["defaultModelVariant"].as_str().map(String::from);
    let mut content = yaml_owned_entry(&before, Some(entry))?;
    content = yaml_scalar(&content, "defaultModel", Some(selected));
    // The previous model's variant does not apply to the newly selected model.
    content = yaml_scalar(&content, "defaultModelVariant", None);
    let written = yaml(&content)?;
    if serde_json::to_value(&written["custom_provider"]["xwx_deck"]).map_err(err)? != *entry
        || written["defaultModel"].as_str() != Some(selected)
    {
        return Err("MiniMax Code 配置无法安全编辑，原文件已保留".into());
    }
    Ok(
        json!({"file":path,"before":before,"beforeExisted":path.exists(),"content":content,"yamlFields":true,"beforeEntry":previous_entry,"providersExisted":!value["custom_provider"].is_null(),"beforeDefault":previous_default,"beforeVariant":previous_variant,"managedDefault":selected}),
    )
}
pub(super) fn restore_yaml_fields(current: &str, plan: &Value) -> Result<String> {
    let value = yaml(if current.trim().is_empty() {
        "{}"
    } else {
        current
    })?;
    let previous = Some(&plan["beforeEntry"]).filter(|v| !v.is_null());
    let mut restored = yaml_owned_entry(current, previous)?;
    if plan["providersExisted"] == false
        && yaml(if restored.trim().is_empty() {
            "{}"
        } else {
            &restored
        })?["custom_provider"]
            .as_mapping()
            .is_some_and(|m| m.is_empty())
    {
        if let Some((start, end, _)) = yaml_top(&restored, "custom_provider") {
            restored.replace_range(start..end, "");
        }
    }
    // A model the user picked afterwards in MiniMax Code stays selected.
    if value["defaultModel"].as_str() == plan["managedDefault"].as_str() {
        restored = yaml_scalar(&restored, "defaultModel", plan["beforeDefault"].as_str());
        if value["defaultModelVariant"].is_null() {
            restored = yaml_scalar(
                &restored,
                "defaultModelVariant",
                plan["beforeVariant"].as_str(),
            );
        }
    }
    yaml(if restored.trim().is_empty() {
        "{}"
    } else {
        &restored
    })?;
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vscode_publishes_large_catalog_without_truncation_and_keeps_manual_selection() {
        let entries: Vec<Value> = (0..3000)
            .map(|index| json!({"id": format!("model-{index}"), "protocols": ["openai-responses"]}))
            .collect();
        let group = vscode_model_group(
            &json!(entries),
            "manual-model",
            "http://localhost/v1",
            "responses",
        )
        .unwrap();
        assert_eq!(group["models"].as_array().unwrap().len(), 3001);
        assert_eq!(group["models"][3000]["id"], "model-2999");
        assert_eq!(group["models"][0]["id"], "manual-model");
    }

    #[test]
    fn vscode_retains_per_model_protocols_and_declared_capabilities() {
        let group = vscode_model_group(&json!([
            {"id":"responses-model","protocols":["openai-responses"],"contextWindow":200000,"maxOutputTokens":16000,"vision":true},
            {"id":"messages-model","protocols":["anthropic-messages"],"toolCalling":false,"vision":false},
            {"id":"chat-model","protocols":["chat-completions"]}
        ]), "responses-model", "http://localhost/v1", "responses").unwrap();
        let models = &group["models"];
        assert_eq!(models[0]["apiType"], "responses");
        assert_eq!(models[0]["contextWindow"], 200000);
        assert_eq!(models[0]["maxOutputTokens"], 16000);
        assert_eq!(models[0]["vision"], true);
        assert_eq!(models[1]["apiType"], "messages");
        assert_eq!(models[1]["toolCalling"], false);
        assert_eq!(models[1]["vision"], false);
        assert_eq!(models[2]["url"], "http://localhost/v1/chat/completions");
    }

    #[test]
    fn vscode_publishes_declared_reasoning_with_protocol_and_default() {
        for (protocol, api) in [
            ("openai-responses", "responses"),
            ("chat-completions", "chat-completions"),
            ("anthropic-messages", "messages"),
        ] {
            let group = vscode_model_group(
                &json!([{
                    "id":"reasoning-model", "protocols":[protocol], "reasoning":true,
                    "reasoningLevels":["low","high","max"], "defaultReasoningLevel":"high",
                    "adaptiveThinking":true,"minThinkingBudget":1024,"maxThinkingBudget":20000,
                    "maxOutputTokens":16000,"streaming":false
                }]),
                "reasoning-model",
                "http://localhost/v1",
                "responses",
            )
            .unwrap();
            let model = &group["models"][0];
            assert_eq!(model["thinking"], true);
            assert_eq!(
                model["supportsReasoningEffort"],
                json!(["low", "high", "max"])
            );
            assert_eq!(model["defaultReasoningEffort"], "high");
            assert_eq!(model["reasoningEffortFormat"], api);
            assert_eq!(model["streaming"], false);
            if api == "messages" {
                assert_eq!(model["adaptiveThinking"], true);
                assert_eq!(model["minThinkingBudget"], 1024);
                assert_eq!(model["maxThinkingBudget"], 15999);
            } else {
                assert!(model.get("adaptiveThinking").is_none());
                assert!(model.get("maxThinkingBudget").is_none());
            }
        }
    }

    #[test]
    fn vscode_does_not_invent_reasoning_levels_or_adaptive_thinking() {
        let group = vscode_model_group(&json!([
            {"id":"no-reasoning","reasoning":false,"reasoningLevels":["high"]},
            {"id":"empty-levels","reasoning":true,"reasoningLevels":[],"defaultReasoningLevel":"high"},
            {"id":"invalid-default","reasoning":true,"reasoningLevels":["low"],"defaultReasoningLevel":"max"},
            {"id":"unknown"}
        ]), "unknown", "http://localhost/v1", "responses").unwrap();
        let models = group["models"].as_array().unwrap();
        assert_eq!(models[0]["thinking"], false);
        assert!(models[0].get("supportsReasoningEffort").is_none());
        assert_eq!(models[1]["supportsReasoningEffort"], json!([]));
        assert!(models[1].get("defaultReasoningEffort").is_none());
        assert!(models[2].get("defaultReasoningEffort").is_none());
        assert!(models[3].get("thinking").is_none());
        assert!(models
            .iter()
            .all(|model| model.get("adaptiveThinking").is_none()));
    }

    #[test]
    fn vscode_uses_service_recommendation_without_changing_capacity_or_using_codex_default() {
        let group = vscode_model_group(&json!([
            {"id":"recommended","contextWindow":1000000,"maxInputTokens":1000000,"maxOutputTokens":32000,
             "codexContextWindow":262144,"recommendedContextWindow":200000},
            {"id":"native-limit","contextWindow":128000,"maxInputTokens":80000,"maxOutputTokens":16000},
            {"id":"no-recommendation","contextWindow":500000,"maxOutputTokens":32000,"codexContextWindow":262144},
            {"id":"small-window","contextWindow":1000,"maxOutputTokens":4000}
        ]), "recommended", "http://localhost/v1", "responses").unwrap();
        let models = &group["models"];
        assert_eq!(models[0]["contextWindow"], 1000000);
        assert_eq!(models[0]["maxInputTokens"], 168000);
        assert_eq!(models[1]["maxInputTokens"], 80000);
        assert_eq!(models[2]["maxInputTokens"], 468000);
        assert_eq!(models[3]["maxOutputTokens"], 1000);
        assert_eq!(models[3]["maxInputTokens"], 0);
        for model in models.as_array().unwrap() {
            assert!(
                model["maxInputTokens"].as_u64().unwrap()
                    + model["maxOutputTokens"].as_u64().unwrap()
                    <= model["contextWindow"].as_u64().unwrap()
            );
        }
    }

    #[test]
    fn vscode_restore_overwrites_conflicting_routes_and_preserves_picker_preferences() {
        let managed = json!({"name":"XwX Deck","vendor":"customendpoint","models":[{"id":"model","url":"http://localhost/v1/responses"}]});
        let plan = json!({"beforeGroup":null,"managedGroup":managed});
        let settings = json!({"model":{"reasoningEffort":"high","contextSize":100000}});
        let mut current = json!([managed]);
        current[0]["settings"] = settings.clone();
        let restored = restore_group(&current.to_string(), &plan).unwrap();
        let restored = parsed(&restored).unwrap();
        assert_eq!(restored[0]["models"], json!([]));
        assert_eq!(restored[0]["settings"], settings);
        current[0]["models"][0]["url"] = json!("https://external.invalid/v1/responses");
        let restored = parsed(&restore_group(&current.to_string(), &plan).unwrap()).unwrap();
        assert_eq!(restored[0]["models"], json!([]));
        assert_eq!(restored[0]["settings"], settings);
    }

    #[test]
    fn vscode_filters_unavailable_non_chat_duplicate_and_invalid_models() {
        let entries = json!([
            {"id":"chat-model"}, {"id":"chat-model"},
            {"id":"old-model","lifecycleStatus":"retired"},
            {"id":"image-model","outputModalities":["image"]},
            {"id":"text-embedding-3-small"}, {"id":"bad\nmodel"}, {"id":""}
        ]);
        let group =
            vscode_model_group(&entries, "chat-model", "http://localhost/v1", "responses").unwrap();
        assert_eq!(group["models"].as_array().unwrap().len(), 1);
        assert!(
            vscode_model_group(&entries, "old-model", "http://localhost/v1", "responses").is_err()
        );
        assert!(
            vscode_model_group(&entries, "image-model", "http://localhost/v1", "responses")
                .is_err()
        );
    }

    #[test]
    fn toml_restore_keeps_external_preferences_and_removes_new_empty_tables() {
        let root = std::env::temp_dir().join(format!(
            "xwx-toml-adapter-{}-{}",
            std::process::id(),
            millis()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("config.toml");
        fs::write(
            &path,
            "# personal\ndefault_model = 'old'\n[ui]\ntheme='day'\n",
        )
        .unwrap();
        let plan = toml_plan(
            &path,
            vec![
                (vec!["default_model"], toml_edit::value("new")),
                (
                    vec!["providers", "xwx_deck", "api_key"],
                    toml_edit::value("xwx-deck"),
                ),
            ],
        )
        .unwrap();
        let current = text(&plan, "content").replace("theme='day'", "theme='night'");
        let restored = restore_toml(&current, &plan).unwrap();
        assert!(restored.contains("# personal"));
        assert!(restored.contains("theme='night'"));
        assert!(!restored.contains("xwx_deck"));
        let forced = restore_toml(&current.replace("\"new\"", "\"external\""), &plan).unwrap();
        assert!(forced.contains("theme='night'"));
        assert!(!forced.contains("external"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn json_group_preserves_comments_trailing_commas_and_other_groups() {
        for source in [
            "// header\n[\n// personal\n{\"name\":\"mine\"},\n]\n",
            "[/*empty*/]",
        ] {
            let written = model_group(
                source,
                "XwX Deck",
                Some(&json!({"name":"XwX Deck","models":[]})),
            )
            .unwrap();
            assert!(written.contains(if source.contains("personal") {
                "// personal"
            } else {
                "/*empty*/"
            }));
            assert_eq!(
                parsed(&written).unwrap().as_array().unwrap().len(),
                parsed(source).unwrap().as_array().unwrap().len() + 1
            );
            let restored = model_group(&written, "XwX Deck", None).unwrap();
            assert_eq!(parsed(&restored).unwrap(), parsed(source).unwrap());
        }
    }
    #[test]
    fn dsh_preserves_other_plugins_and_detects_owned_changes() {
        let root =
            std::env::temp_dir().join(format!("xwx-dsh-plan-{}-{}", std::process::id(), millis()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("cordis.patch.yml");
        let source="# personal\n- id: tools\n  config:\n    cwd: !!js process.cwd()\n- id: llm-pi-ai\n  config:\n    providers:\n      personal:\n        baseURL: https://example.invalid\n- id: agent-default-model\n  config:\n    provider: personal\n    model: old\n";
        fs::write(&path, source).unwrap();
        let plan = dsh_plan(
            &path,
            "http://127.0.0.1:1234/clients/deepseek-harness/v1",
            "new",
            "openai-responses",
            &json!({"contextWindow":500000,"inputModalities":["text","image","pdf"]}),
        )
        .unwrap();
        assert!(text(&plan, "content").starts_with(source));
        let value = yaml(text(&plan, "content")).unwrap();
        let rows = value.as_sequence().unwrap();
        assert_eq!(
            rows.last().unwrap()["config"]["model"].as_str(),
            Some(DSH_DEFAULT_MODEL)
        );
        let catalog = &rows[rows.len() - 2]["config"]["providers"]["xwx-deck"]["models"][0];
        assert_eq!(catalog["id"].as_str(), Some(DSH_DEFAULT_MODEL));
        assert_eq!(catalog["name"].as_str(), Some("new"));
        let next = dsh_plan(
            &path,
            "http://127.0.0.1:1234/clients/deepseek-harness/v1",
            "other",
            "openai-responses",
            &json!({}),
        )
        .unwrap();
        let next = yaml(text(&next, "content")).unwrap();
        let next = next.as_sequence().unwrap();
        assert_eq!(
            next.last().unwrap()["config"]["model"].as_str(),
            Some(DSH_DEFAULT_MODEL)
        );
        assert_eq!(
            next[next.len() - 2]["config"]["providers"]["xwx-deck"]["models"][0]["id"].as_str(),
            Some(DSH_DEFAULT_MODEL)
        );
        assert_eq!(
            next[next.len() - 2]["config"]["providers"]["xwx-deck"]["models"][0]["name"].as_str(),
            Some("other")
        );
        assert_eq!(
            rows[rows.len() - 2]["config"]["providers"]["personal"]["baseURL"].as_str(),
            Some("https://example.invalid")
        );
        let input = &rows[rows.len() - 2]["config"]["providers"]["xwx-deck"]["models"][0]["input"];
        assert_eq!(input.as_sequence().unwrap().len(), 2);
        let inserted=text(&plan,"content").replace("# XwX Deck managed models end", "- id: ui-settings-general\n  config:\n    welcomeNoticeVersion: accepted\n# XwX Deck managed models end");
        assert!(restore_yaml_block(&inserted, &plan)
            .unwrap()
            .contains("welcomeNoticeVersion: accepted"));
        let changed = format!("{}# external preference\n", text(&plan, "content"));
        assert!(restore_yaml_block(&changed, &plan)
            .unwrap()
            .contains("# external preference"));
        let forced = restore_yaml_block(
            &changed.replace(&format!("model: {DSH_DEFAULT_MODEL}"), "model: external"),
            &plan,
        )
        .unwrap();
        assert!(!forced.contains("model: external"));
        assert!(forced.contains("# external preference"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn empty_harness_refs_survive_browser_grants_and_repeated_enrollment() {
        let root = std::env::temp_dir().join(format!(
            "xwx-dsh-empty-refs-{}-{}",
            std::process::id(),
            millis()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".credentials.yaml");
        for newline in ["\n", "\r\n"] {
            let source = "version: 1\n# retained preference\nrefs: {} # retained refs comment\nrecords:\n  browser:\n    secret: synthetic-grant\n".replace('\n', newline);
            fs::write(&path, &source).unwrap();
            let plan = credential_plan(&path).unwrap();
            assert_eq!(
                yaml(text(&plan, "content")).unwrap()["refs"]["XWX_DECK_GATEWAY_KEY"].as_str(),
                Some("xwx-deck")
            );
            let changed = text(&plan, "content").replace("synthetic-grant", "external-grant");
            let restored = restore_yaml_mapping(&changed, &plan).unwrap();
            assert!(restored.contains("# retained preference"));
            assert!(restored.contains("# retained refs comment"));
            assert!(!restored.contains("XWX_DECK_GATEWAY_KEY"));
            assert_eq!(
                yaml(&restored).unwrap()["records"]["browser"]["secret"].as_str(),
                Some("external-grant")
            );
            fs::write(&path, restored).unwrap();
            assert!(credential_plan(&path).is_ok());
        }
        let unknown = "version: 1\nrefs: { PERSONAL_KEY: synthetic }\nrecords: {}\n";
        fs::write(&path, unknown).unwrap();
        assert!(credential_plan(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), unknown);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn credential_edit_preserves_other_credentials_comments_and_external_changes() {
        let root =
            std::env::temp_dir().join(format!("xwx-dsh-key-{}-{}", std::process::id(), millis()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".credentials.yaml");
        let source = "version: 1\n# personal\nrefs:\n  PERSONAL_KEY: synthetic\nrecords: {}\n";
        fs::write(&path, source).unwrap();
        let plan = credential_plan(&path).unwrap();
        assert!(text(&plan, "content").contains("# personal"));
        let changed = text(&plan, "content").replace("synthetic", "external");
        let restored = restore_yaml_mapping(&changed, &plan).unwrap();
        assert!(restored.contains("PERSONAL_KEY: external"));
        assert!(!restored.contains("XWX_DECK_GATEWAY_KEY"));
        let forced = restore_yaml_mapping(&changed.replace("xwx-deck", "external"), &plan).unwrap();
        assert!(!forced.contains("XWX_DECK_GATEWAY_KEY"));
        assert!(forced.contains("PERSONAL_KEY: external"));
        assert!(forced.contains("# personal"));
        fs::remove_file(&path).unwrap();
        let fresh = credential_plan(&path).unwrap();
        let with_grant = format!(
            "{}records: {{browser: {{kind: grant}}}}\n",
            text(&fresh, "content")
        );
        let restored = restore_yaml_mapping(&with_grant, &fresh).unwrap();
        assert!(yaml(&restored).unwrap()["refs"].is_mapping());
        assert_eq!(
            yaml(&restored).unwrap()["records"]["browser"]["kind"].as_str(),
            Some("grant")
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!(
            "xwx-community-{name}-{}-{}",
            std::process::id(),
            millis()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn minimax_entry_replaces_only_its_provider_and_restores_selection() {
        let root = scratch("minimax");
        let path = root.join("config.yaml");
        let original = "# personal settings\ndefaultModel: minimax/MiniMax-M3\ndefaultModelVariant: thinking\ncustom_provider:\n  personal:\n    # keep this comment\n    name: Personal\n    options:\n      baseURL: https://personal.invalid\nmemory:\n  captureModel: minimax/MiniMax-M3\n";
        fs::write(&path, original).unwrap();
        let entry = json!({"name":"XwX Deck","kind":"custom","enabled":true,"api":"anthropic-messages","options":{"apiKey":"xwx-deck","baseURL":"http://127.0.0.1:1/clients/minimax-code"},"models":{"owner~model":{"name":"owner/model"}}});
        let plan = minimax_plan(&path, &entry, "custom_provider:xwx_deck/owner~model").unwrap();
        let content = text(&plan, "content");
        let written = yaml(content).unwrap();
        assert_eq!(
            written["defaultModel"].as_str(),
            Some("custom_provider:xwx_deck/owner~model")
        );
        assert!(written["defaultModelVariant"].is_null());
        assert_eq!(
            written["custom_provider"]["personal"]["name"].as_str(),
            Some("Personal")
        );
        assert!(content.contains("# keep this comment") && content.contains("# personal settings"));
        assert_eq!(
            written["memory"]["captureModel"].as_str(),
            Some("minimax/MiniMax-M3")
        );
        // A second selection replaces the owned entry instead of appending one.
        fs::write(&path, content).unwrap();
        let again = minimax_plan(&path, &entry, "custom_provider:xwx_deck/owner~model").unwrap();
        assert_eq!(text(&again, "content").matches("xwx_deck:").count(), 1);
        let restored = restore_yaml_fields(content, &plan).unwrap();
        assert_eq!(yaml(&restored).unwrap(), yaml(original).unwrap());
        assert!(restored.contains("# keep this comment"));
        // A model picked later in MiniMax Code remains the user's choice.
        let picked = content.replace(
            "defaultModel: \"custom_provider:xwx_deck/owner~model\"",
            "defaultModel: minimax/MiniMax-M3-Flash",
        );
        assert_ne!(picked, content);
        let kept = yaml(&restore_yaml_fields(&picked, &plan).unwrap()).unwrap();
        assert_eq!(
            kept["defaultModel"].as_str(),
            Some("minimax/MiniMax-M3-Flash")
        );
        assert!(kept["custom_provider"]["xwx_deck"].is_null());
        // An empty file gains a provider section and loses it again on restore.
        let empty = root.join("empty.yaml");
        let plan = minimax_plan(&empty, &entry, "custom_provider:xwx_deck/owner~model").unwrap();
        let restored = restore_yaml_fields(text(&plan, "content"), &plan).unwrap();
        assert!(yaml(if restored.trim().is_empty() {
            "{}"
        } else {
            &restored
        })
        .unwrap()["custom_provider"]
            .is_null());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zcode_rules_own_rows_by_provider_and_keep_others() {
        let root = scratch("zcode");
        let path = root.join("provider_config.json");
        let original = r#"{"schemaVersion":1,"config":{"providerConfigRules":{"providerRules":[{"providerId":"zhipu","enabled":true}]},"modelConfigRules":{"providerModelRules":[{"providerId":"zhipu","modelId":"glm-5"}],"manualProviderModelRules":[{"providerId":"xwx_deck","modelId":"kept"}]}}}"#;
        fs::write(&path, original).unwrap();
        let rule = json!({"providerId":"xwx_deck","providerName":"XwX Deck","enabled":true});
        let model = json!({"providerId":"xwx_deck","modelId":"model-a"});
        let rows = |rule: &Value, model: &Value| {
            vec![
                (
                    vec!["config", "providerConfigRules", "providerRules"],
                    rule.clone(),
                ),
                (
                    vec!["config", "modelConfigRules", "providerModelRules"],
                    model.clone(),
                ),
            ]
        };
        let plan = rows_plan(&path, rows(&rule, &model)).unwrap();
        let written = parsed(text(&plan, "content")).unwrap();
        let providers = written["config"]["providerConfigRules"]["providerRules"]
            .as_array()
            .unwrap();
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[1]["providerId"], "xwx_deck");
        assert_eq!(
            written["config"]["modelConfigRules"]["manualProviderModelRules"][0]["modelId"],
            "kept"
        );
        fs::write(&path, text(&plan, "content")).unwrap();
        let switched = rows_plan(
            &path,
            rows(&rule, &json!({"providerId":"xwx_deck","modelId":"model-b"})),
        )
        .unwrap();
        let switched = parsed(text(&switched, "content")).unwrap();
        let models = switched["config"]["modelConfigRules"]["providerModelRules"]
            .as_array()
            .unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[1]["modelId"], "model-b");
        // ZCode adds its own provider after Deck; restoring keeps it.
        let mut edited = parsed(text(&plan, "content")).unwrap();
        edited["config"]["providerConfigRules"]["providerRules"]
            .as_array_mut()
            .unwrap()
            .push(json!({"providerId":"later","enabled":true}));
        let restored = parsed(&restore_rows(&edited.to_string(), &plan).unwrap()).unwrap();
        let ids: Vec<_> = restored["config"]["providerConfigRules"]["providerRules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| text(row, "providerId").to_owned())
            .collect();
        assert_eq!(ids, ["zhipu", "later"]);
        assert_eq!(
            restored["config"]["modelConfigRules"]["providerModelRules"],
            json!([{"providerId":"zhipu","modelId":"glm-5"}])
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn antigravity_removes_catalog_overrides_and_restores_them() {
        let root = scratch("antigravity");
        let path = root.join("client-home/.gemini/config/config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = r#"{"userSettings":{"theme":"dark"},"models":{"defaultModelId":"gemini-3-pro","list":[{"modelId":"gemini-3-pro"}],"listSource":"https://catalog.invalid"}}"#;
        fs::write(&path, original).unwrap();
        let plan = json_plan_removing(
            &path,
            vec![
                (
                    vec!["gateway"],
                    json!({"enabled":true,"url":"http://127.0.0.1:1/clients/antigravity-cli","apiKey":"xwx-deck","wireProtocol":"openai"}),
                ),
                (vec!["models", "defaultModelId"], json!("model-a")),
            ],
            vec![vec!["models", "list"], vec!["models", "listSource"]],
        )
        .unwrap();
        let written = parsed(text(&plan, "content")).unwrap();
        assert!(
            written["models"].get("list").is_none()
                && written["models"].get("listSource").is_none()
        );
        assert_eq!(written["models"]["defaultModelId"], "model-a");
        assert_eq!(written["userSettings"]["theme"], "dark");
        // The app rewrites its own settings while Deck owns the gateway.
        let mut edited = written.clone();
        edited["userSettings"]["theme"] = json!("light");
        fs::write(&path, edited.to_string()).unwrap();
        let ledger_root = root.join("pilot");
        fs::create_dir_all(&ledger_root).unwrap();
        fs::write(
            ledger_root.join("client-wiring-antigravity-cli.json"),
            json!([plan]).to_string(),
        )
        .unwrap();
        restore_wiring_ledger(&ledger_root, Some("antigravity-cli"), |_| {
            Ok(vec![path.clone()])
        })
        .unwrap();
        let restored = parsed(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(restored.get("gateway").is_none());
        assert_eq!(restored["models"], parsed(original).unwrap()["models"]);
        assert_eq!(restored["userSettings"]["theme"], "light");
        fs::remove_dir_all(root).unwrap();
    }
}
