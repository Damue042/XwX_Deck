//! Small, reversible client configuration edits. Comments and unrelated fields survive.
use super::*;
use sha2::{Digest, Sha256};
#[path = "client_adapters.rs"]
mod adapters;
// MiniMax Code subagents require "<provider>/<model>" with one slash.
pub(super) fn minimax_model_key(model: &str) -> String {
    model.replace('/', "~")
}
// Harness sessions retain this catalog ID while the selected upstream changes.
pub(super) const DSH_DEFAULT_MODEL: &str = "xwx_deck/default";
pub(super) const CLIENTS: &[&str] = &[
    "opencode",
    "gemini-cli",
    "qwen-code",
    "pi",
    "mimo-code",
    "crush",
    "qoder",
    "droid",
    "codebuddy-code",
    "workbuddy",
    "deepseek-harness",
    "cline",
    "vscode",
    "kimi-code",
    "grok-build",
    "antigravity-cli",
    "minimax-code",
    "zcode",
    "openchamber",
];

pub(super) fn checked_model(id: &str, model: &str) -> Result<()> {
    // Crush expands environment variables and shell substitutions in config strings.
    if model.trim().is_empty()
        || model.len() > 256
        || model.chars().any(char::is_control)
        || (id == "crush" && model.contains(['$', '`']))
    {
        return Err("请设置有效模型".into());
    }
    Ok(())
}
pub(super) fn automatic_client(id: &str) -> bool {
    // Qoder's current BYOK catalog is configured through its /model wizard.
    // Keep the old adapter ID only for recovery of previously owned files.
    CLIENTS.contains(&id) && id != "qoder"
}

fn workbuddy_directory(
    home: &Path,
    isolated: bool,
    primary: Option<std::ffi::OsString>,
    secondary: Option<std::ffi::OsString>,
    cwd: Option<&Path>,
) -> Result<PathBuf> {
    let fallback = home.join(".workbuddy");
    if isolated {
        return Ok(fallback);
    }
    // The actual consumer trims each override, takes the first non-empty one,
    // then calls path.join. It does not expand a literal tilde.
    for value in [primary, secondary].into_iter().flatten() {
        let value = value
            .to_str()
            .ok_or("WorkBuddy 配置路径无法识别，请将 WORKBUDDY_CONFIG_DIR 设为有效绝对路径")?
            .trim();
        if value.is_empty() {
            continue;
        }
        let path = PathBuf::from(value);
        let absolute = if path.is_absolute() {
            path
        } else {
            let cwd = cwd.filter(|path| path.is_absolute()).ok_or("无法确定 WorkBuddy 相对配置路径，请将 WORKBUDDY_CONFIG_DIR 设为绝对路径后重试；原文件已保留")?;
            cwd.join(path)
        };
        let mut normalized = PathBuf::new();
        for component in absolute.components() {
            match component {
                std::path::Component::CurDir => (),
                std::path::Component::ParentDir => {
                    normalized.pop();
                }
                component => normalized.push(component.as_os_str()),
            }
        }
        if !normalized.is_absolute() {
            return Err("WorkBuddy 配置路径无法确定，请将 WORKBUDDY_CONFIG_DIR 设为绝对路径后重试；原文件已保留".into());
        }
        return Ok(normalized);
    }
    Ok(fallback)
}

fn qwen_directory(
    home: &Path,
    isolated: bool,
    value: Option<std::ffi::OsString>,
    cwd: &Path,
) -> PathBuf {
    let fallback = home.join(".qwen");
    if isolated {
        return fallback;
    }
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return fallback;
    };
    let value = value.to_string_lossy();
    let path = if value == "~" {
        home.to_path_buf()
    } else if value.starts_with("~/") || value.starts_with("~\\") {
        value[2..]
            .split(['/', '\\'])
            .fold(home.to_path_buf(), |path, component| path.join(component))
    } else {
        PathBuf::from(value.as_ref())
    };
    let absolute = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => (),
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}
fn clean(source: &str) -> Result<Vec<u8>> {
    let mut b = source.as_bytes().to_vec();
    let mut i = 0;
    let mut quoted = false;
    while i < b.len() {
        if quoted {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == b'"' {
                quoted = false;
            }
            i += 1;
            continue;
        }
        if b[i] == b'"' {
            quoted = true;
            i += 1;
            continue;
        }
        if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                b[i] = b' ';
                i += 1;
            }
            continue;
        }
        if i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'*' {
            b[i] = b' ';
            b[i + 1] = b' ';
            i += 2;
            let mut closed = false;
            while i + 1 < b.len() {
                if b[i] == b'*' && b[i + 1] == b'/' {
                    b[i] = b' ';
                    b[i + 1] = b' ';
                    i += 2;
                    closed = true;
                    break;
                }
                if !b[i].is_ascii_whitespace() {
                    b[i] = b' ';
                }
                i += 1;
            }
            if !closed {
                return Err("客户端 JSON 注释未结束，原文件已保留".into());
            }
            continue;
        }
        i += 1;
    }
    quoted = false;
    i = 0;
    while i < b.len() {
        if quoted {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == b'"' {
                quoted = false;
            }
        } else if b[i] == b'"' {
            quoted = true;
        } else if b[i] == b',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == b'}' || b[j] == b']') {
                b[i] = b' ';
            }
        }
        i += 1;
    }
    serde_json::from_slice::<Value>(&b)
        .map_err(|_| "客户端 JSON 无法解析，原文件已保留".to_string())?;
    Ok(b)
}
fn clean_unique(source: &str) -> Result<Vec<u8>> {
    let bytes = clean(source)?;
    unique_keys(&bytes, 0)?;
    Ok(bytes)
}
pub(super) fn parsed(source: &str) -> Result<Value> {
    serde_json::from_slice(&clean_unique(source)?).map_err(err)
}
fn ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}
fn end(b: &[u8], at: usize) -> Result<usize> {
    let mut stream = serde_json::Deserializer::from_slice(&b[at..]).into_iter::<Value>();
    stream.next().ok_or("配置字段缺失")?.map_err(err)?;
    Ok(at + stream.byte_offset())
}
fn unique_keys(b: &[u8], at: usize) -> Result<()> {
    let mut i = ws(b, at);
    if b.get(i) == Some(&b'{') {
        i += 1;
        let mut seen = std::collections::BTreeSet::new();
        loop {
            i = ws(b, i);
            if b.get(i) == Some(&b'}') {
                return Ok(());
            }
            let finish = end(b, i)?;
            let key: String = serde_json::from_slice(&b[i..finish]).map_err(err)?;
            if !seen.insert(key) {
                return Err("客户端 JSON 字段重复，原文件已保留".into());
            }
            i = ws(b, finish) + 1;
            i = ws(b, i);
            unique_keys(b, i)?;
            i = ws(b, end(b, i)?);
            if b.get(i) == Some(&b',') {
                i += 1;
            } else {
                return Ok(());
            }
        }
    }
    if b.get(i) == Some(&b'[') {
        i += 1;
        loop {
            i = ws(b, i);
            if b.get(i) == Some(&b']') {
                return Ok(());
            }
            unique_keys(b, i)?;
            i = ws(b, end(b, i)?);
            if b.get(i) == Some(&b',') {
                i += 1;
            } else {
                return Ok(());
            }
        }
    }
    Ok(())
}
struct ObjectField {
    key_start: usize,
    value_start: usize,
    value_end: usize,
    previous_comma: Option<usize>,
    next_comma: Option<usize>,
}
fn object(b: &[u8], at: usize, key: &str) -> Result<Option<ObjectField>> {
    let mut i = ws(b, at);
    if b.get(i) != Some(&b'{') {
        return Err("客户端配置字段不是对象".into());
    }
    i += 1;
    let mut previous = None;
    loop {
        i = ws(b, i);
        if b.get(i) == Some(&b'}') {
            return Ok(None);
        }
        let key_start = i;
        let key_end = end(b, i)?;
        let name: String = serde_json::from_slice(&b[i..key_end]).map_err(err)?;
        i = ws(b, key_end);
        if b.get(i) != Some(&b':') {
            return Err("配置字段缺少冒号".into());
        }
        let value_start = ws(b, i + 1);
        let value_end = end(b, value_start)?;
        i = ws(b, value_end);
        let next = if b.get(i) == Some(&b',') {
            Some(i)
        } else {
            None
        };
        if name == key {
            return Ok(Some(ObjectField {
                key_start,
                value_start,
                value_end,
                previous_comma: previous,
                next_comma: next,
            }));
        }
        if let Some(comma) = next {
            previous = Some(comma);
            i = comma + 1;
        } else {
            return Ok(None);
        }
    }
}
fn patch(source: &str, path: &[&str], value: Option<&Value>) -> Result<String> {
    if path.is_empty() {
        return Ok(value.map(Value::to_string).unwrap_or_else(|| "{}".into()));
    }
    let bytes = clean(source)?;
    let mut parent = 0;
    for (depth, key) in path[..path.len() - 1].iter().enumerate() {
        match object(&bytes, parent, key)? {
            Some(field) => parent = field.value_start,
            None => {
                if value.is_none() {
                    return Ok(source.into());
                }
                let mut out = patch(source, &path[..=depth], Some(&json!({})))?;
                out = patch(&out, path, value)?;
                return Ok(out);
            }
        }
    }
    let key = path.last().ok_or("空配置字段")?;
    if let Some(ObjectField {
        key_start,
        value_start: start,
        value_end: finish,
        previous_comma: previous,
        next_comma: next,
    }) = object(&bytes, parent, key)?
    {
        let (a, b, replacement) = if let Some(value) = value {
            (start, finish, value.to_string())
        } else if let Some(next) = next {
            (key_start, next + 1, String::new())
        } else {
            (previous.unwrap_or(key_start), finish, String::new())
        };
        return Ok(format!("{}{}{}", &source[..a], replacement, &source[b..]));
    }
    let Some(value) = value else {
        return Ok(source.into());
    };
    let finish = end(&bytes, parent)?;
    let mut close = finish - 1;
    while bytes[close].is_ascii_whitespace() {
        close -= 1;
    }
    let nonempty = parsed(&source[parent..finish])?
        .as_object()
        .is_some_and(|o| !o.is_empty());
    // A trailing comma already in the original must not receive another one.
    let mut meaningful = close;
    while meaningful > 0 && bytes[meaningful - 1].is_ascii_whitespace() {
        meaningful -= 1;
    }
    let trailing = source.as_bytes()[..close]
        .iter()
        .enumerate()
        .skip(meaningful)
        .any(|(i, b)| *b == b',' && bytes[i] == b' ');
    let separator = if nonempty && !trailing { "," } else { "" };
    Ok(format!(
        "{}{separator}\n  {}: {}\n{}",
        &source[..close],
        json!(key),
        value,
        &source[close..]
    ))
}
fn value_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut node = v;
    for key in path {
        node = node.get(*key)?;
    }
    Some(node)
}
fn env_value(source: &str, key: &str) -> Option<String> {
    source.lines().find_map(|line| {
        line.trim()
            .strip_prefix(&format!("{key}="))
            .map(String::from)
    })
}
fn checked_path(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        if fs::symlink_metadata(ancestor).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("客户端配置路径包含符号链接，原文件已保留".into());
        }
    }
    Ok(())
}
fn env_patch(source: &str, key: &str, value: Option<&str>) -> String {
    let mut found = false;
    let mut lines = vec![];
    for line in source.lines() {
        if line.trim().starts_with(&format!("{key}=")) {
            if !found {
                if let Some(value) = value {
                    lines.push(format!("{key}={value}"));
                }
            }
            found = true;
        } else {
            lines.push(line.into());
        }
    }
    if !found {
        if let Some(value) = value {
            lines.push(format!("{key}={value}"));
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}
fn json_plan(path: &Path, options: Vec<(Vec<&str>, Value)>) -> Result<Value> {
    json_plan_removing(path, options, vec![])
}
// Removed fields keep their original value in the ledger and return on restore.
fn json_plan_removing(
    path: &Path,
    options: Vec<(Vec<&str>, Value)>,
    removals: Vec<Vec<&str>>,
) -> Result<Value> {
    let source = read(path)?.unwrap_or("{}".into());
    let value = parsed(&source)?;
    let mut content = source.clone();
    let mut patches = vec![];
    for (keys, managed) in options {
        patches.push(json!({"path":keys,"before":value_at(&value,&keys),"existed":value_at(&value,&keys).is_some(),"managed":managed}));
        content = patch(&content, &keys, Some(&managed))?;
    }
    for keys in removals {
        let Some(before) = value_at(&value, &keys) else {
            continue;
        };
        patches.push(json!({"path":keys,"before":before,"existed":true,"removed":true}));
        content = patch(&content, &keys, None)?;
    }
    Ok(
        json!({"file":path,"before":source,"beforeExisted":path.exists(),"content":content,"patches":patches,"env":false}),
    )
}
// OpenCode's provider shape, shared by OpenCode and OpenChamber's bundled OpenCode.
// Returns the provider section, the provider value and the model key it lists.
fn opencode_provider(
    original: &str,
    base: &str,
    model: &str,
) -> Result<(&'static str, Value, String)> {
    let v = parsed(original)?;
    Ok(
        if v.get("providers").is_some()
            || v.get("$schema")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("v2"))
        {
            (
                "providers",
                json!({"name":"XwX Deck","package":"@opencode/ai/providers/openai-compatible","settings":{"baseURL":format!("{base}/v1"),"apiKey":"xwx-deck"},"models":{model:{"name":model}}}),
                model.to_owned(),
            )
        } else {
            (
                "provider",
                // Native sessions retain this catalog key. The id remains the
                // exact upstream model selected in Deck.
                json!({"name":"XwX Deck","npm":"@ai-sdk/openai-compatible","options":{"baseURL":format!("{base}/v1"),"apiKey":"xwx-deck"},"models":{"selected":{"id":model,"name":model}}}),
                "selected".to_owned(),
            )
        },
    )
}
impl Pilot {
    pub(super) fn normalize_client_intent(&self, id: &str) -> Result<()> {
        for path in self.wiring_paths(id)? {
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            checked_path(&path)?;
            file_write::retry_external_edit(|| {
                let Some(source) = read(&path)? else {
                    return Ok(());
                };
                if parsed(&source).is_ok() {
                    return Ok(());
                }
                self.backup_client_repair(id, &source)?;
                let fallback = if id == "workbuddy"
                    || path
                        .file_name()
                        .is_some_and(|n| n == "chatLanguageModels.json")
                {
                    json!([])
                } else {
                    json!({})
                };
                let next: Value = clean(&source)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(fallback);
                write_checked(
                    &path,
                    &source,
                    &serde_json::to_string_pretty(&next).map_err(err)?,
                )
            })?;
        }
        Ok(())
    }
    fn client_home(&self) -> PathBuf {
        if self.isolated {
            self.root.join("client-home")
        } else {
            Self::home()
        }
    }
    fn wiring_directory(&self, variable: &str, fallback: PathBuf) -> PathBuf {
        if self.isolated {
            return fallback;
        }
        std::env::var_os(variable)
            .map(PathBuf::from)
            .map(|path| {
                if path.starts_with("~") {
                    Self::home().join(
                        path.strip_prefix("~")
                            .unwrap()
                            .strip_prefix("/")
                            .unwrap_or(path.strip_prefix("~").unwrap()),
                    )
                } else {
                    path
                }
            })
            .filter(|path| path.is_absolute())
            .unwrap_or(fallback)
    }
    pub(super) fn wiring_paths(&self, id: &str) -> Result<Vec<PathBuf>> {
        let home = self.client_home();
        if let Some(paths) = adapters::paths(self, id)? {
            return Ok(paths);
        }
        Ok(match id {
            "opencode" => {
                let directory = if self.isolated {
                    home.join(".config/opencode")
                } else {
                    std::env::var_os("OPENCODE_CONFIG_DIR")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| {
                            std::env::var_os("XDG_CONFIG_HOME")
                                .map(PathBuf::from)
                                .unwrap_or(home.join(".config"))
                                .join("opencode")
                        })
                };
                let jsonc = directory.join("opencode.jsonc");
                vec![if jsonc.exists() {
                    jsonc
                } else {
                    directory.join("opencode.json")
                }]
            }
            "gemini-cli" => vec![
                home.join(".gemini/settings.json"),
                home.join(".gemini/.env"),
            ],
            "qwen-code" => vec![qwen_directory(
                &home,
                self.isolated,
                std::env::var_os("QWEN_HOME"),
                &std::env::current_dir().unwrap_or_else(|_| home.clone()),
            )
            .join("settings.json")],
            "pi" => {
                let dir = self.wiring_directory("PI_CODING_AGENT_DIR", home.join(".pi/agent"));
                vec![dir.join("models.json"), dir.join("settings.json")]
            }
            "mimo-code" => {
                let mut dir = self
                    .wiring_directory("XDG_CONFIG_HOME", home.join(".config"))
                    .join("mimocode");
                if !self.isolated && std::env::var_os("MIMOCODE_HOME").is_some() {
                    dir = self
                        .wiring_directory("MIMOCODE_HOME", home.join(".mimocode"))
                        .join("config");
                }
                let jsonc = dir.join("mimocode.jsonc");
                vec![if jsonc.exists() {
                    jsonc
                } else {
                    dir.join("mimocode.json")
                }]
            }
            "qoder" => vec![self
                .wiring_directory("QODER_CONFIG_DIR", home.join(".qoder"))
                .join("settings.json")],
            "droid" => vec![self
                .wiring_directory("FACTORY_HOME_OVERRIDE", home.clone())
                .join(".factory/settings.json")],
            "codebuddy-code" => {
                let dir = self.wiring_directory("CODEBUDDY_CONFIG_DIR", home.join(".codebuddy"));
                vec![dir.join("models.json"), dir.join("settings.json")]
            }
            "workbuddy" => {
                let directory = workbuddy_directory(
                    &home,
                    self.isolated,
                    std::env::var_os("WORKBUDDY_CONFIG_DIR"),
                    std::env::var_os("CODEBUDDY_CONFIG_DIR"),
                    std::env::current_dir().ok().as_deref(),
                )?;
                vec![
                    directory.join("models.json"),
                    directory.join("settings.json"),
                ]
            }
            "crush" => {
                let config = self
                    .wiring_directory(
                        "CRUSH_GLOBAL_CONFIG",
                        self.wiring_directory("XDG_CONFIG_HOME", home.join(".config"))
                            .join("crush"),
                    )
                    .join("crush.json");
                let data_directory = if cfg!(windows) && !self.isolated {
                    self.wiring_directory("LOCALAPPDATA", home.join("AppData/Local"))
                        .join("crush")
                } else {
                    self.wiring_directory("XDG_DATA_HOME", home.join(".local/share"))
                        .join("crush")
                };
                let data = self
                    .wiring_directory("CRUSH_GLOBAL_DATA", data_directory)
                    .join("crush.json");
                vec![config, data]
            }
            _ => vec![],
        })
    }
    pub(super) fn client_route_snapshot(&self, id: &str) -> Result<Value> {
        if !ingress::valid_client(id) {
            return Err("无效客户端".into());
        }
        let paths = if automatic_client(id) {
            self.wiring_paths(id)?
        } else {
            vec![]
        };
        let mut hash = Sha256::new();
        let mut external = false;
        let owned = self.root.join(format!("client-wiring-{id}.json")).exists()
            || id == "vscode" && self.root.join("client-direct-vscode.json").exists();
        for path in &paths {
            checked_path(path)?;
            let source = read(path)?;
            hash.update(path.to_string_lossy().as_bytes());
            hash.update([0]);
            // VS Code creates an empty model/settings file when its watcher
            // observes restoration of a previously absent file. This carries
            // no user configuration, but can happen between route snapshots.
            // Keep real fields and their source bytes in the conflict digest.
            let empty_vscode_file = id == "vscode"
                && match path.file_name().and_then(|name| name.to_str()) {
                    Some("chatLanguageModels.json") => source
                        .as_deref()
                        .map(parsed)
                        .transpose()?
                        .is_none_or(|value| value == json!([])),
                    Some("settings.json") => source
                        .as_deref()
                        .map(parsed)
                        .transpose()?
                        .is_none_or(|value| value == json!({})),
                    _ => false,
                };
            hash.update(if source.is_some() && !empty_vscode_file {
                [1]
            } else {
                [0]
            });
            if !empty_vscode_file {
                hash.update(source.as_deref().unwrap_or("").as_bytes());
            }
            if let Some(source) = source {
                if path
                    .extension()
                    .is_some_and(|extension| extension == "toml")
                    && !source.trim().is_empty()
                {
                    external = true;
                }
                if id == "deepseek-harness"
                    && path
                        .file_name()
                        .is_some_and(|name| name == "cordis.patch.yml")
                {
                    external |= source.lines().any(|line| {
                        !line.trim().is_empty()
                            && !line.trim().starts_with('#')
                            && line.trim() != "[]"
                    });
                }
                if path
                    .extension()
                    .is_some_and(|e| e == "json" || e == "jsonc")
                {
                    let v = parsed(&source)?;
                    external |= match id {
                        "opencode" | "mimo-code" => v["model"]
                            .as_str()
                            .is_some_and(|v| !v.starts_with("xwx_deck/")),
                        "gemini-cli" => v["security"]["auth"]["selectedType"]
                            .as_str()
                            .is_some_and(|v| v != "gemini-api-key"),
                        "pi" => {
                            v.get("defaultModel").is_some()
                                || v["defaultProvider"]
                                    .as_str()
                                    .is_some_and(|v| v != "xwx_deck")
                                || v["providers"].get("xwx_deck").is_some()
                        }
                        "crush" => {
                            v["models"].get("large").is_some()
                                || v["models"].get("small").is_some()
                                || v["providers"].get("xwx_deck").is_some()
                        }
                        "droid" => {
                            v["sessionDefaultSettings"].get("model").is_some()
                                || v.get("model").is_some()
                                || v.get("customModels").is_some()
                        }
                        "codebuddy-code" | "workbuddy" => {
                            v.get("models").is_some() || v.is_array() || v.get("model").is_some()
                        }
                        "cline" => {
                            v.get("lastUsedProvider").is_some()
                                || v.get("actModeApiProvider").is_some()
                                || v.get("planModeApiProvider").is_some()
                        }
                        "vscode" => {
                            v.is_array() && v.as_array().is_some_and(|rows| !rows.is_empty())
                                || v.get("chat.defaultModel").is_some()
                        }
                        "antigravity-cli" => v["gateway"]["url"]
                            .as_str()
                            .is_some_and(|url| !url.contains("/clients/antigravity-cli")),
                        // Deck owns separate rows or providers in these files.
                        "zcode" | "openchamber" => false,
                        _ => v["model"]["name"].as_str().is_some_and(|v| !v.is_empty()),
                    };
                }
            }
        }
        let route = self
            .settings
            .other
            .get("clientRoutes")
            .and_then(|v| v.get(id))
            .cloned()
            .unwrap_or(json!({"providerId":null,"model":"","enabled":true}));
        let url = self
            .gateway
            .as_ref()
            .map(|g| format!("http://127.0.0.1:{}/clients/{id}", g.port));
        let compatibility_notice = if id == "vscode"
            && !self.client_discovery().management_supported(id)
        {
            Some("未检测到支持当前模型配置格式的 VS Code。请更新至 1.122 或更新版本，并更新 Copilot Chat、重载窗口后重试。")
        } else {
            None
        };
        Ok(
            json!({"client":id,"providerId":route["providerId"],"model":route["model"],"enabled":route["enabled"]!=false,"automatic":automatic_client(id),"baseUrl":url,"configDigest":format!("{:x}",hash.finalize()),"requiresTakeover":external&&!owned,"configPaths":paths,"compatibilityNotice":compatibility_notice}),
        )
    }
    fn plan_client(&self, id: &str, port: u16, route: &Value) -> Result<Vec<Value>> {
        if id == "qoder" {
            return Err("Qoder 请在 /model 的 Custom 向导中配置 API Key；自动写入尚未验证".into());
        }
        let paths = self.wiring_paths(id)?;
        if paths.is_empty() {
            return Ok(vec![]);
        }
        let model = text(route, "model");
        checked_model(id, model)?;
        if let Some(plans) = adapters::plan(self, id, port, route)? {
            return Ok(plans);
        }
        let base = format!("http://127.0.0.1:{port}/clients/{id}");
        let mut plans = vec![];
        let options = match id {
            "opencode" | "mimo-code" => {
                let original = read(&paths[0])?.unwrap_or("{}".into());
                let (section, provider, key) = opencode_provider(&original, &base, model)?;
                vec![
                    (vec![section, "xwx_deck"], provider),
                    (vec!["model"], json!(format!("xwx_deck/{key}"))),
                ]
            }
            "gemini-cli" => vec![
                (vec!["model", "name"], json!(model)),
                (
                    vec!["security", "auth", "selectedType"],
                    json!("gemini-api-key"),
                ),
            ],
            "qwen-code" => vec![
                (
                    vec!["modelProviders", "xwx_deck"],
                    json!([{"id":model,"name":model,"baseUrl":format!("{base}/v1"),"envKey":"XWX_DECK_GATEWAY_KEY","wireApi":"chat-completions","generationConfig":{"customHeaders":{"x-session-id":"${session_id}"}}}]),
                ),
                (vec!["providerProtocol", "xwx_deck"], json!("openai")),
                (vec!["env", "XWX_DECK_GATEWAY_KEY"], json!("xwx-deck")),
                // Qwen stores the protocol here, not the custom registry ID.
                (vec!["security", "auth", "selectedType"], json!("openai")),
                (vec!["model", "name"], json!(model)),
            ],
            "pi" => vec![(
                vec!["providers", "xwx_deck"],
                json!({"baseUrl":format!("{base}/v1"),"api":"openai-completions","apiKey":"xwx-deck","models":[{"id":model,"name":model}]}),
            )],
            "droid" => {
                let v = parsed(&read(&paths[0])?.unwrap_or("{}".into()))?;
                let mut models = match v.get("customModels") {
                    Some(value) => value
                        .as_array()
                        .ok_or("Droid customModels 必须是数组")?
                        .clone(),
                    None => vec![],
                };
                models.retain(|m| !text(m, "id").starts_with("custom:xwx_deck/"));
                // Droid resumes the saved model ID before reading the new default.
                // A stable owned ID keeps the same session on the selected route.
                models.push(json!({"id":"custom:xwx_deck/default","model":model,"displayName":format!("XwX Deck {model}"),"baseUrl":format!("{base}/v1"),"apiKey":"xwx-deck","provider":"generic-chat-completion-api"}));
                vec![
                    (vec!["customModels"], json!(models)),
                    (
                        vec!["sessionDefaultSettings", "model"],
                        json!("custom:xwx_deck/default"),
                    ),
                ]
            }
            "codebuddy-code" | "workbuddy" => {
                let v = parsed(&read(&paths[0])?.unwrap_or("{}".into()))?;
                let source = if v.is_array() {
                    Some(&v)
                } else {
                    v.get("models")
                };
                let mut models = match source {
                    Some(value) => value.as_array().ok_or("models 必须是数组")?.clone(),
                    None => vec![],
                };
                models.retain(|m| text(m, "vendor") != "xwx_deck");
                models.push(json!({"id":format!("xwx_deck/{model}"),"name":format!("XwX Deck {model}"),"vendor":"xwx_deck","apiKey":"xwx-deck","url":format!("{base}/v1/chat/completions"),"supportsToolCall":true}));
                let mut options = vec![(
                    if v.is_array() { vec![] } else { vec!["models"] },
                    json!(models),
                )];
                if let Some(allowed) = v.get("availableModels") {
                    let mut allowed = allowed
                        .as_array()
                        .ok_or("availableModels 必须是数组")?
                        .clone();
                    let selected = json!(format!("xwx_deck/{model}"));
                    if !allowed.contains(&selected) {
                        allowed.push(selected);
                    }
                    options.push((vec!["availableModels"], json!(allowed)));
                }
                options
            }
            "crush" => vec![(
                vec!["providers", "xwx_deck"],
                json!({"type":"openai-compat","name":"XwX Deck","base_url":format!("{base}/v1"),"api_key":"xwx-deck","models":[{"id":model,"name":model}]}),
            )],
            _ => vec![],
        };
        plans.push(json_plan(&paths[0], options)?);
        if id == "pi" {
            let settings = parsed(&read(&paths[1])?.unwrap_or("{}".into()))?;
            let mut options = vec![
                (vec!["defaultProvider"], json!("xwx_deck")),
                (vec!["defaultModel"], json!(model)),
            ];
            if let Some(enabled) = settings.get("enabledModels") {
                let mut enabled = enabled
                    .as_array()
                    .ok_or("Pi enabledModels 必须是数组")?
                    .clone();
                if !enabled.is_empty() {
                    let selected = json!(format!("xwx_deck/{model}"));
                    if !enabled.contains(&selected) {
                        enabled.push(selected);
                    }
                    options.push((vec!["enabledModels"], json!(enabled)));
                }
            }
            plans.push(json_plan(&paths[1], options)?);
        }
        if matches!(id, "codebuddy-code" | "workbuddy") {
            plans.push(json_plan(
                &paths[1],
                vec![(vec!["model"], json!(format!("xwx_deck/{model}")))],
            )?);
        }
        if id == "crush" {
            plans.push(json_plan(
                &paths[1],
                vec![
                    (
                        vec!["models", "large"],
                        json!({"provider":"xwx_deck","model":model}),
                    ),
                    (
                        vec!["models", "small"],
                        json!({"provider":"xwx_deck","model":model}),
                    ),
                ],
            )?);
        }
        if id == "gemini-cli" {
            let source = read(&paths[1])?.unwrap_or_default();
            let mut content = source.clone();
            let mut patches = vec![];
            for (key, value) in [
                ("GOOGLE_GEMINI_BASE_URL", base.as_str()),
                ("GEMINI_API_KEY", "xwx-deck"),
            ] {
                patches.push(json!({"key":key,"before":env_value(&source,key),"managed":value}));
                content = env_patch(&content, key, Some(value));
            }
            plans.push(json!({"file":paths[1],"before":source,"beforeExisted":paths[1].exists(),"content":content,"patches":patches,"env":true}));
        }
        Ok(plans)
    }
    pub(super) fn apply_client_wiring(&self, port: u16) -> Result<()> {
        self.apply_client_wiring_for(port, None)
    }
    pub(super) fn apply_client_wiring_for(&self, port: u16, only: Option<&str>) -> Result<()> {
        complete_independent(
            CLIENTS
                .iter()
                .filter(|id| only.is_none_or(|only| only == **id))
                .map(|id| {
                    file_write::retry_external_edit(|| self.apply_client_wiring_one(port, Some(id)))
                }),
        )
    }
    fn apply_client_wiring_one(&self, port: u16, only: Option<&str>) -> Result<()> {
        if only.is_none_or(|id| id == "vscode") {
            self.restore_vscode_direct()?;
        }
        for (id, route) in self
            .settings
            .other
            .get("clientRoutes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if only.is_some_and(|x| x != id)
                || route["enabled"] == false
                || !automatic_client(id)
                || !self
                    .settings
                    .connections
                    .iter()
                    .any(|provider| provider.id == text(route, "providerId"))
            {
                continue;
            }
            // Only clients explicitly configured in Deck are eligible. Never create an uninstalled client's config.
            if !self.client_discovery().installed(id) {
                continue;
            }
            self.normalize_client_intent(id)?;
            let ledger = self.root.join(format!("client-wiring-{id}.json"));
            if ledger.exists() {
                self.restore_client_wiring(Some(id))?;
            }
            let plans = self.plan_client(id, port, route)?;
            for plan in &plans {
                checked_path(&PathBuf::from(text(plan, "file")))?;
            }
            write(&ledger, &json!(plans).to_string())?;
            for plan in &plans {
                let path = PathBuf::from(text(plan, "file"));
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(err)?;
                }
                let expected = if plan["beforeExisted"] == true {
                    Some(text(plan, "before"))
                } else {
                    None
                };
                write_checked(&path, expected.unwrap_or_default(), text(plan, "content"))?;
                if plan["yamlMapping"] == true
                    || (id == "cline"
                        && path.file_name().is_some_and(|name| name == "secrets.json"))
                {
                    credentials::private_permissions(&path, false)?;
                }
            }
        }
        Ok(())
    }
    fn wiring_recovery_paths(&self, id: &str) -> Result<Vec<PathBuf>> {
        let mut paths = self.wiring_paths(id)?;
        if id == "vscode" {
            if let Some(dir) = paths.first().and_then(|path| path.parent()) {
                let profiles = dir.join("profiles");
                if let Ok(entries) = fs::read_dir(profiles) {
                    let extra: Vec<_> = entries
                        .take(128)
                        .flatten()
                        .filter(|entry| entry.path().is_dir())
                        .flat_map(|entry| {
                            [
                                entry.path().join("chatLanguageModels.json"),
                                entry.path().join("settings.json"),
                            ]
                        })
                        .collect();
                    for path in extra {
                        if !paths.contains(&path) {
                            paths.push(path);
                        }
                    }
                }
            }
        }
        let home = self.client_home();
        let legacy = if self.isolated {
            None
        } else {
            match id {
                // The old Qwen adapter ignored QWEN_HOME completely.
                "qwen-code" => Some(home.join(".qwen/settings.json")),
                // Reuse the unchanged legacy resolver: primary only, no secondary.
                "workbuddy" => Some(
                    self.wiring_directory("WORKBUDDY_CONFIG_DIR", home.join(".workbuddy"))
                        .join("models.json"),
                ),
                _ => None,
            }
        };
        Ok(recovery_paths(paths, legacy))
    }
    pub(super) fn restore_client_wiring(&self, only: Option<&str>) -> Result<()> {
        complete_independent(
            CLIENTS
                .iter()
                .filter(|id| only.is_none_or(|only| only == **id))
                .map(|id| {
                    if self.root.join(format!("client-wiring-{id}.json")).exists() {
                        self.normalize_client_intent(id)?;
                    }
                    restore_wiring_ledgers(&self.root, Some(id), |client| {
                        self.wiring_recovery_paths(client)
                    })
                }),
        )
    }

    pub(super) fn restore_vscode_direct(&self) -> Result<()> {
        let ledger = self.root.join("client-direct-vscode.json");
        let Some(source) = read(&ledger)? else {
            return Ok(());
        };
        self.normalize_client_intent("vscode")?;
        let plans: Vec<Value> = serde_json::from_str(&source).map_err(err)?;
        let allowed = self.wiring_recovery_paths("vscode")?;
        let mut ready = vec![];
        for plan in plans {
            let path = PathBuf::from(text(&plan, "file"));
            if !allowed.contains(&path) || plan["jsonGroup"] != true {
                return Err("Copilot 直连恢复路径不匹配，保留证据".into());
            }
            checked_path(&path)?;
            let current = read(&path)?;
            let restored = adapters::restore_group(current.as_deref().unwrap_or("[]"), &plan)?;
            ready.push((path, current, restored));
        }
        for (path, current, restored) in ready {
            write_checked(&path, current.as_deref().unwrap_or_default(), &restored)?;
        }
        fs::remove_file(ledger).map_err(err)
    }

    pub(super) fn write_vscode_direct(&self, _restored: bool) -> Result<()> {
        if self.active() {
            return Ok(());
        }
        let route = self
            .settings
            .other
            .get("clientRoutes")
            .and_then(|routes| routes.get("vscode"));
        let provider = route
            .filter(|route| route["enabled"] != false)
            .and_then(|route| {
                self.settings
                    .connections
                    .iter()
                    .find(|provider| provider.id == text(route, "providerId"))
            });
        let owned = self.root.join("client-direct-vscode.json").exists();
        if !owned && provider.is_none() {
            return Ok(());
        }
        self.restore_vscode_direct()?;
        let Some(provider) = provider else {
            return Ok(());
        };
        if !self.client_discovery().installed("vscode")
            || !self.client_discovery().management_supported("vscode")
        {
            return Ok(());
        }
        let plans = adapters::vscode_direct_plans(self, provider)?;
        let ledger = self.root.join("client-direct-vscode.json");
        for plan in &plans {
            checked_path(&PathBuf::from(text(plan, "file")))?;
        }
        write(&ledger, &json!(plans).to_string())?;
        credentials::private_permissions(&ledger, false)?;
        for plan in plans {
            let path = PathBuf::from(text(&plan, "file"));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(err)?;
            }
            let before = if plan["beforeExisted"] == true {
                Some(text(&plan, "before").to_owned())
            } else {
                None
            };
            write_checked(
                &path,
                before.as_deref().unwrap_or_default(),
                text(&plan, "content"),
            )?;
            credentials::private_permissions(&path, false)?;
        }
        Ok(())
    }
}

// Old owned files may live at the pre-fix directory. Recovery can remove only
// fields proven by the existing ledger; new plans still use wiring_paths.
fn recovery_paths(mut paths: Vec<PathBuf>, legacy: Option<PathBuf>) -> Vec<PathBuf> {
    if let Some(path) = legacy {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

fn restore_wiring_ledgers(
    root: &Path,
    only: Option<&str>,
    allowed_paths: impl Fn(&str) -> Result<Vec<PathBuf>>,
) -> Result<()> {
    complete_independent(
        CLIENTS
            .iter()
            .filter(|id| only.is_none_or(|only| only == **id))
            .map(|id| {
                file_write::retry_external_edit(|| {
                    restore_wiring_ledger(root, Some(id), &allowed_paths)
                })
            }),
    )
}

fn restore_wiring_ledger(
    root: &Path,
    only: Option<&str>,
    allowed_paths: impl Fn(&str) -> Result<Vec<PathBuf>>,
) -> Result<()> {
    let mut ready = vec![];
    for id in CLIENTS {
        if only.is_some_and(|x| x != *id) {
            continue;
        }
        let ledger = root.join(format!("client-wiring-{id}.json"));
        let Some(source) = read(&ledger)? else {
            continue;
        };
        let plans: Vec<Value> = serde_json::from_str(&source).map_err(err)?;
        let allowed = allowed_paths(id)?;
        for plan in plans {
            let path = PathBuf::from(text(&plan, "file"));
            if !allowed.contains(&path) {
                return Err("客户端恢复路径不匹配，保留证据".into());
            }
            checked_path(&path)?;
            let current_source = read(&path)?;
            let current = match current_source.clone() {
                Some(v) => v,
                None if plan["beforeExisted"] == false => {
                    ready.push((path, String::new(), String::new(), ledger.clone(), true));
                    continue;
                }
                None => text(&plan, "before").to_owned(),
            };
            let mut restored = current.clone();
            if plan["toml"] == true {
                restored = adapters::restore_toml(&current, &plan)?;
            } else if plan["jsonGroup"] == true {
                restored = adapters::restore_group(&current, &plan)?;
            } else if plan["yamlBlock"] == true {
                restored = adapters::restore_yaml_block(&current, &plan)?;
            } else if plan["yamlMapping"] == true {
                restored = adapters::restore_yaml_mapping(&current, &plan)?;
            } else if plan["yamlFields"] == true {
                restored = adapters::restore_yaml_fields(&current, &plan)?;
            } else if plan["jsonRows"] == true {
                restored = adapters::restore_rows(&current, &plan)?;
            } else if plan["env"] == true {
                for p in plan["patches"].as_array().ok_or("恢复账本损坏")? {
                    let key = text(p, "key");
                    restored = env_patch(&restored, key, p["before"].as_str());
                }
            } else {
                parsed(&current)?;
                for p in plan["patches"].as_array().ok_or("恢复账本损坏")? {
                    let keys: Vec<_> = p["path"]
                        .as_array()
                        .ok_or("恢复字段损坏")?
                        .iter()
                        .filter_map(Value::as_str)
                        .collect();
                    let latest = parsed(&restored)?;
                    if p["removed"] == true {
                        // A value written back after Deck removed it is newer.
                        if value_at(&latest, &keys).is_none() {
                            restored = patch(&restored, &keys, Some(&p["before"]))?;
                        }
                        continue;
                    }
                    let previous = if p["existed"] == true {
                        Some(&p["before"])
                    } else {
                        None
                    };
                    let updated = operation_intent::restore_json_fields(
                        value_at(&latest, &keys),
                        previous,
                        Some(&p["managed"]),
                    );
                    restored = patch(&restored, &keys, updated.as_ref())?;
                }
            }
            if current == text(&plan, "content") {
                restored = text(&plan, "before").into();
            }
            let remove = current == text(&plan, "content") && plan["beforeExisted"] == false;
            ready.push((
                path,
                current_source.unwrap_or_default(),
                restored,
                ledger.clone(),
                remove,
            ));
        }
    }
    complete_independent(ready.iter().map(|(path, current, restored, _, remove)| {
        if *remove {
            if path.exists() {
                fs::remove_file(path).map_err(err)?;
            }
            Ok(())
        } else {
            write_checked(path, current, restored)
        }
    }))?;
    for (_, _, _, ledger, _) in ready {
        if ledger.exists() {
            fs::remove_file(ledger).map_err(err)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod current_client_contract_tests {
    use super::*;

    #[test]
    fn qwen_home_matches_current_consumer_path_resolution_without_environment_mutation() {
        let base = std::env::temp_dir().join("qwen-path-contract");
        let home = base.join("home");
        let cwd = base.join("project");
        let custom = base.join("custom");
        assert_eq!(qwen_directory(&home, false, None, &cwd), home.join(".qwen"));
        assert_eq!(
            qwen_directory(&home, false, Some("".into()), &cwd),
            home.join(".qwen")
        );
        assert_eq!(
            qwen_directory(&home, false, Some(custom.clone().into()), &cwd),
            custom
        );
        assert_eq!(
            qwen_directory(&home, false, Some("~/qwen-settings".into()), &cwd),
            home.join("qwen-settings")
        );
        assert_eq!(
            qwen_directory(&home, false, Some("~\\qwen-settings".into()), &cwd),
            home.join("qwen-settings")
        );
        assert_eq!(qwen_directory(&home, false, Some("~".into()), &cwd), home);
        assert_eq!(
            qwen_directory(&home, false, Some("./state/../qwen".into()), &cwd),
            cwd.join("qwen")
        );
        assert_eq!(
            qwen_directory(&home, false, Some("../state".into()), &cwd),
            base.join("state")
        );
        assert_eq!(
            qwen_directory(&home, true, Some(custom.into()), &cwd),
            home.join(".qwen")
        );
    }

    #[test]
    fn workbuddy_respects_both_real_consumer_overrides_and_isolated_home() {
        let home = std::env::temp_dir().join("workbuddy-contract-home");
        let cwd = home.join("project");
        let work = home.join("work-config");
        let code = home.join("code-config");
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some(work.clone().into()),
                Some(code.clone().into()),
                Some(&cwd)
            )
            .unwrap(),
            work
        );
        assert_eq!(
            workbuddy_directory(&home, false, None, Some(code.clone().into()), Some(&cwd)).unwrap(),
            code
        );
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some("relative-primary".into()),
                Some(code.clone().into()),
                Some(&cwd)
            )
            .unwrap(),
            cwd.join("relative-primary")
        );
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some("   ".into()),
                Some(code.clone().into()),
                Some(&cwd)
            )
            .unwrap(),
            code
        );
        assert_eq!(
            workbuddy_directory(&home, false, None, None, None).unwrap(),
            home.join(".workbuddy")
        );
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some("~/workbuddy-config".into()),
                None,
                Some(&cwd)
            )
            .unwrap(),
            cwd.join("~/workbuddy-config")
        );
        assert_eq!(
            workbuddy_directory(&home, false, Some("~".into()), None, Some(&cwd)).unwrap(),
            cwd.join("~")
        );
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some("  folder name  ".into()),
                None,
                Some(&cwd)
            )
            .unwrap(),
            cwd.join("folder name")
        );
        assert_eq!(
            workbuddy_directory(
                &home,
                false,
                Some("../config space".into()),
                None,
                Some(&cwd)
            )
            .unwrap(),
            home.join("config space")
        );
        assert_eq!(
            workbuddy_directory(&home, false, Some(work.clone().into()), None, None).unwrap(),
            work
        );
        assert_eq!(
            workbuddy_directory(&home, true, Some(work.into()), Some(code.into()), None).unwrap(),
            home.join(".workbuddy")
        );
    }

    #[test]
    fn unresolved_workbuddy_relative_primary_cannot_fall_back_to_another_config() {
        let home = std::env::temp_dir().join("workbuddy-contract-home");
        let secondary = home.join("second-config");
        for cwd in [None, Some(Path::new("relative-cwd"))] {
            let error = workbuddy_directory(
                &home,
                false,
                Some("relative-primary".into()),
                Some(secondary.clone().into()),
                cwd,
            )
            .unwrap_err();
            assert!(error.contains("WORKBUDDY_CONFIG_DIR"));
            assert!(error.contains("绝对路径"));
            assert!(error.contains("原文件已保留"));
        }
    }

    #[test]
    fn qoder_only_keeps_its_old_recovery_identity() {
        assert!(!automatic_client("qoder"));
        assert!(
            CLIENTS.contains(&"qoder"),
            "old owned ledgers must remain recoverable"
        );
        assert!(automatic_client("pi"));
        assert!(automatic_client("workbuddy"));
    }

    #[test]
    fn old_qwen_and_workbuddy_ledgers_restore_before_using_the_new_directory() {
        // Pure file fixtures exercise the production restore implementation.
        // No Pilot, Gateway, environment mutation or user home is involved.
        for case in ["qwen", "workbuddy-secondary", "workbuddy-relative-primary"] {
            let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "xwx-wiring-recovery-{}-{}-{}",
                std::process::id(),
                millis(),
                case
            ));
            let home = root.join("home");
            let cwd = root.join("project");
            let configured = root.join("current-config");
            let (id, old, current) = if case == "qwen" {
                (
                    "qwen-code",
                    home.join(".qwen/settings.json"),
                    qwen_directory(&home, false, Some(configured.clone().into()), &cwd)
                        .join("settings.json"),
                )
            } else {
                let primary = (case == "workbuddy-relative-primary")
                    .then(|| std::ffi::OsString::from("./relative-config"));
                (
                    "workbuddy",
                    // The old resolver ignored the secondary and relative primary.
                    home.join(".workbuddy/models.json"),
                    workbuddy_directory(&home, false, primary, Some(configured.into()), Some(&cwd))
                        .unwrap()
                        .join("models.json"),
                )
            };
            assert_ne!(old, current);
            fs::create_dir_all(old.parent().unwrap()).unwrap();
            fs::create_dir_all(current.parent().unwrap()).unwrap();
            let before = if id == "qwen-code" {
                "{\"model\":\"original-model\",\"ui\":{\"theme\":\"old\"}}"
            } else {
                "[{\"id\":\"original-model\",\"vendor\":\"original\"}]"
            };
            fs::write(&old, before).unwrap();
            let plan = if id == "qwen-code" {
                json_plan(&old, vec![(vec!["model"], json!("xwx_deck/managed"))]).unwrap()
            } else {
                json_plan(
                    &old,
                    vec![(
                        vec![],
                        json!([
                            {"id":"original-model","vendor":"original"},
                            {"id":"managed","vendor":"xwx_deck"}
                        ]),
                    )],
                )
                .unwrap()
            };
            let managed = text(&plan, "content");
            let existing = if id == "qwen-code" {
                patch(managed, &["ui", "theme"], Some(&json!("newer-user-theme"))).unwrap()
            } else {
                managed.into()
            };
            fs::write(&old, &existing).unwrap();
            let current_bytes = b"current consumer file must remain untouched";
            fs::write(&current, current_bytes).unwrap();
            let ledger = root.join(format!("client-wiring-{id}.json"));
            fs::write(&ledger, json!([plan.clone()]).to_string()).unwrap();
            let allowed = recovery_paths(vec![current.clone()], Some(old.clone()));
            assert_eq!(allowed, vec![current.clone(), old.clone()]);
            // Explicit recovery overwrites owned fields at the verified old path.
            if id == "qwen-code" {
                fs::write(
                    &old,
                    patch(&existing, &["model"], Some(&json!("user-model"))).unwrap(),
                )
                .unwrap();
                restore_wiring_ledgers(&root, Some(id), |_| Ok(allowed.clone())).unwrap();
                assert!(!ledger.exists());
                assert_eq!(
                    parsed(&fs::read_to_string(&old).unwrap()).unwrap()["model"],
                    "original-model"
                );
                assert_eq!(fs::read(&current).unwrap(), current_bytes);
                fs::write(&old, &existing).unwrap();
                fs::write(&ledger, json!([plan.clone()]).to_string()).unwrap();
            }
            // An arbitrary ledger path is still refused, even with a valid patch.
            let outside = root.join("unowned.json");
            fs::write(&outside, managed).unwrap();
            let mut invalid = plan.clone();
            invalid["file"] = json!(outside);
            fs::write(&ledger, json!([invalid]).to_string()).unwrap();
            assert!(restore_wiring_ledgers(&root, Some(id), |_| Ok(allowed.clone())).is_err());
            assert_eq!(fs::read_to_string(&outside).unwrap(), managed);
            assert!(ledger.exists());
            fs::write(&ledger, json!([plan]).to_string()).unwrap();
            restore_wiring_ledgers(&root, Some(id), |_| Ok(allowed.clone())).unwrap();
            assert!(!ledger.exists());
            assert_eq!(fs::read(&current).unwrap(), current_bytes);
            let restored = parsed(&fs::read_to_string(&old).unwrap()).unwrap();
            if id == "qwen-code" {
                assert_eq!(restored["model"], "original-model");
                assert_eq!(restored["ui"]["theme"], "newer-user-theme");
            } else {
                assert_eq!(fs::read_to_string(&old).unwrap(), before);
            }
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn unchanged_or_new_only_recovery_paths_do_not_gain_an_extra_target() {
        let path = std::env::temp_dir().join("same-client-config.json");
        assert_eq!(
            recovery_paths(vec![path.clone()], Some(path.clone())),
            vec![path.clone()]
        );
        assert_eq!(recovery_paths(vec![path.clone()], None), vec![path]);
    }
}
