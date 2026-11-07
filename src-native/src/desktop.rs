use super::*;
pub(super) const ID: &str = "00000000-0000-4000-8000-000000157220";
pub(super) const LEGACY_IDS: [&str; 2] = crate::edition::config::DESKTOP_LEGACY_IDS;
const AUTH_FIELDS: [&str; 5] = [
    "inferenceGatewayBaseUrl",
    "inferenceGatewayApiKey",
    "inferenceProvider",
    "inferenceCredentialKind",
    "inferenceGatewayAuthScheme",
];
#[derive(Clone)]
pub(super) struct Partition {
    snapshot: String,
    prefixes: Vec<String>,
    legacy_root: bool,
}
impl Partition {
    pub(super) fn blocks(&self, path: &str) -> bool {
        if matches!(path, "/responses" | "/v1/responses") {
            return false;
        }
        if self.snapshot.len() != 64 {
            return true;
        }
        if self
            .prefixes
            .iter()
            .any(|prefix| path == prefix || path.starts_with(&format!("{prefix}/")))
        {
            return true;
        }
        // Unscoped Messages aliases cannot identify Desktop versus another
        // caller. Quarantine rejects them before normalization or credentials;
        // healthy CLI requests retain their explicit /_xwx/claude scope.
        let unscoped = path.trim_matches('/');
        if ["messages", "v1/messages", "anthropic/v1/messages"]
            .iter()
            .any(|base| unscoped == *base || unscoped.starts_with(&format!("{base}/")))
        {
            return true;
        }
        // Legacy Desktop used the root mount. Its private Messages/catalog
        // traffic must not reconnect through a newly bound fixed-port server.
        self.legacy_root
            && !matches!(path, "/responses" | "/v1/responses")
            && !["/_xwx/", "/clients/", "/backend-api/", "/codex/"]
                .iter()
                .any(|prefix| path.starts_with(prefix))
    }
}
fn partition_snapshot(configs: &[Value], metadata: &Value, profile: &Value) -> String {
    let auth = AUTH_FIELDS
        .iter()
        .map(|key| {
            (
                (*key).to_string(),
                profile.get(*key).cloned().unwrap_or(Value::Null),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    storage::digest(json!({"modes":configs.iter().map(|v|v.get("deploymentMode")).collect::<Vec<_>>(),"appliedId":metadata.get("appliedId"),"auth":auth}).to_string().as_bytes())
}
fn object(path: &Path) -> Result<Value> {
    parse_object(&read(path)?)
}
fn parse_object(source: &Option<String>) -> Result<Value> {
    let value: Value = serde_json::from_str(source.as_deref().unwrap_or("{}"))
        .map_err(|_| "Claude Desktop 配置损坏，已保留原文件".to_string())?;
    if !value.is_object() {
        return Err("Claude Desktop 配置不是对象".into());
    }
    Ok(value)
}
fn restore_profile(source: &Option<String>, ledger: &Value) -> Result<Option<String>> {
    let previous = ledger["profile"].as_str().map(str::to_owned);
    let mut current = parse_object(source)?;
    let before = parse_object(&previous)?;
    let written = parse_object(&ledger["writtenProfile"].as_str().map(str::to_owned))?;
    for (key, value) in before.as_object().unwrap() {
        if current.get(key).is_none() && written.get(key).is_none() {
            current[key] = value.clone();
        }
    }
    // Only the generated connection fields belong to this operation.
    for key in [
        "chatTabEnabled",
        "disableDeploymentModeChooser",
        "inferenceProvider",
        "inferenceCredentialKind",
        "inferenceGatewayAuthScheme",
        "modelDiscoveryEnabled",
        "modelCatalogEnabled",
        "inferenceGatewayBaseUrl",
        "inferenceGatewayApiKey",
        "inferenceModels",
    ] {
        if let Some(value) = before.get(key) {
            current[key] = value.clone();
        } else {
            current.as_object_mut().unwrap().remove(key);
        }
    }
    if current == before {
        return Ok(previous);
    }
    Ok(
        if previous.is_none() && current.as_object().unwrap().is_empty() {
            None
        } else {
            Some(current.to_string())
        },
    )
}
fn rebase_change(
    current: &Option<String>,
    before: &Option<String>,
    after: &Option<String>,
) -> Result<Option<String>> {
    if current == before || current == after {
        return Ok(after.clone());
    }
    let Some(after) = after else {
        return Ok(None);
    };
    let mut latest = parse_object(current)?;
    let previous = parse_object(before)?;
    let desired = parse_object(&Some(after.clone()))?;
    settings::merge_intent(&previous, &desired, &mut latest);
    Ok(Some(latest.to_string()))
}
fn native(id: &str) -> bool {
    static FOREIGN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static COMPATIBLE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let value = id.trim().to_lowercase();
    // Match the retained Desktop ID policy: a Claude-looking name can still
    // be rejected by the client when it contains another vendor's tokens.
    let foreign = FOREIGN.get_or_init(|| regex::Regex::new(r"ark-code|astron|command-r|deepseek|doubao|gemini|gemma|glm|gpt|grok|hermes|hy3|kimi|lfm|\bling\b|llama|longcat|mimo|minimax|mistral|mixtral|moonshot|nemotron|openai|phi-|qianfan|qwen|\bunic\b|yi-|stepfun|step-3|seed-|bytedance|hunyuan|granite|amazon\.nova|nova-|devstral|ministral|ernie|codex|arcee|trinity|abab|phi\d|\bk2\.|\bm2\.|jamba|arctic|solar|mercury|zamba|kat-coder|\bds-|dpsk").unwrap());
    !value.contains('\0') && !crate::edition::config::foreign_model_alias(&value) && !foreign.is_match(&value)
        && COMPATIBLE.get_or_init(|| regex::Regex::new(r"^claude-(?:haiku|sonnet|opus|fable|mythos)(?:[-.@:]|$)|(?:^|[./])anthropic\.claude-(?:haiku|sonnet|opus|fable|mythos)(?:[-.@:]|$)").unwrap()).is_match(&value)
}

fn conversational(entry: &Value) -> bool {
    if catalog::metadata::non_conversational(entry) {
        return false;
    }
    static NON_CONVERSATIONAL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let id = text(entry, "id").to_lowercase();
    !NON_CONVERSATIONAL
        .get_or_init(|| regex::Regex::new(r"^(?:text-embedding|gpt-image)(?:-|$)").unwrap())
        .is_match(&id)
        && id != "qwen-vl-ocr"
        && !entry["outputModalities"]
            .as_array()
            .is_some_and(|a| !a.is_empty() && !a.iter().any(|v| v == "text"))
        && !entry["protocols"].as_array().is_some_and(|a| {
            !a.is_empty()
                && !a.iter().any(|v| {
                    [
                        "anthropic-messages",
                        "openai-responses",
                        "responses",
                        "chat-completions",
                        "gemini",
                    ]
                    .iter()
                    .any(|p| v == p)
                })
        })
}

pub(super) fn request_model(
    root: &Path,
    provider: &Provider,
    requested: &str,
    desktop: bool,
) -> String {
    let model = requested.trim_end_matches("[1m]");
    let ledger = read(&root.join("desktop-ledger.json"))
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    if let Some(actual) = ledger["aliases"][model].as_str() {
        // An alias already identifies a concrete model. Never remap it again
        // through a role default when its target happens to look like Claude.
        return actual.into();
    }
    let published = ledger["writtenProfile"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .is_some_and(|p| {
            p["inferenceModels"]
                .as_array()
                .is_some_and(|a| a.iter().any(|m| m["name"] == model))
        });
    let configured = provider
        .claude_models
        .as_object()
        .is_some_and(|roles| roles.values().any(|value| value.as_str() == Some(model)));
    if desktop || published || configured {
        return model.into();
    }
    ["fable", "opus", "sonnet", "haiku"]
        .into_iter()
        .find(|role| model.starts_with(role) || model.starts_with(&format!("claude-{role}")))
        .and_then(|role| provider.claude_models[role].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(model)
        .into()
}

impl Pilot {
    fn desktop_context(&self) -> (Option<u16>, Option<Partition>) {
        self.gateway
            .as_ref()
            .map(|g| {
                (
                    Some(g.port),
                    g.routes
                        .read()
                        .ok()
                        .and_then(|r| r.desktop_partition.clone()),
                )
            })
            .unwrap_or((None, None))
    }
    pub(super) fn desktop_partition(&self) -> Result<Option<Partition>> {
        let Some(source) = read(&self.root.join("desktop-partition.json"))? else {
            return Ok(None);
        };
        let proof: Value = serde_json::from_str(&source).unwrap_or_else(|_| json!({
            "snapshot": storage::digest(source.as_bytes()), "prefixes":["/claude-desktop"], "legacyRoot":true
        }));
        Ok(Some(Partition {
            snapshot: proof["snapshot"].as_str().unwrap_or("").to_string(),
            prefixes: proof["prefixes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            legacy_root: proof["legacyRoot"] == true,
        }))
    }
    fn retain_desktop_partition(&self, ledger: &Value) -> Result<()> {
        if ledger["local"] != true && ledger.get("quarantine").is_none() {
            return Ok(());
        }
        let (_, _, profile) = self.desktop_paths();
        let current = object(&profile)?;
        let written: Value = ledger["writtenProfile"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let mut prefixes = vec!["/claude-desktop".to_string()];
        let mut legacy_root = ledger["quarantine"]["legacyRoot"] == true;
        for value in [&current, &written] {
            if let Some(base) = value["inferenceGatewayBaseUrl"].as_str() {
                if let Ok(url) = reqwest::Url::parse(base) {
                    if matches!(
                        url.host_str(),
                        Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
                    ) {
                        let path = url.path().trim_end_matches('/');
                        if path.is_empty() {
                            legacy_root = true;
                        } else if !prefixes.iter().any(|p| p == path) {
                            prefixes.push(path.to_string());
                        }
                    }
                }
            }
        }
        if let Some(previous) = self.desktop_partition()? {
            legacy_root |= previous.legacy_root;
            for prefix in previous.prefixes {
                if !prefixes.contains(&prefix) {
                    prefixes.push(prefix);
                }
            }
        }
        // Preserve stale ingress evidence separately from routing restoration.
        // Stopping can restore files and close its listener without accepting old credentials on the next listener.
        write(&self.root.join("desktop-partition.json"), &json!({
            "snapshot":partition_snapshot(&[], &Value::Null, &current), "prefixes":prefixes, "legacyRoot":legacy_root
        }).to_string())
    }
    pub(super) fn prepare_desktop_partition(&mut self) -> Result<()> {
        if let Some(source) = read(&self.root.join("desktop-ledger.json"))? {
            let ledger: Value = serde_json::from_str(&source).map_err(err)?;
            self.retain_desktop_partition(&ledger)?;
        }
        Ok(())
    }
    pub(super) fn refresh_desktop_selection(&mut self) -> Result<()> {
        let result = self.desktop_apply(self.gateway.as_ref().map(|g| g.port));
        if let Err(error) = result {
            self.settings.claude_desktop["syncWarning"] = json!(error);
        } else if let Some(options) = self.settings.claude_desktop.as_object_mut() {
            options.remove("syncWarning");
        }
        // A Desktop conflict must not roll back a successful CLI/provider
        // selection. Keep the choice and a persistent actionable warning.
        self.persist()
    }
    pub(super) fn desktop_paths(&self) -> (Vec<PathBuf>, PathBuf, PathBuf) {
        let root = if self.isolated {
            self.root.join("desktop")
        } else if cfg!(target_os = "macos") {
            Self::home().join("Library/Application Support")
        } else {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .ok_or("LOCALAPPDATA")
                .unwrap_or(self.root.clone())
        };
        (
            vec![
                root.join("Claude/claude_desktop_config.json"),
                root.join("Claude-3p/claude_desktop_config.json"),
            ],
            root.join("Claude-3p/configLibrary/_meta.json"),
            root.join(format!("Claude-3p/configLibrary/{ID}.json")),
        )
    }
    pub(super) fn desktop_snapshot(&self) -> Result<Value> {
        let mut snapshot = self.desktop_snapshot_inner()?;
        if snapshot["quarantined"] == true {
            snapshot["warning"] = json!("Claude Desktop 的外部认证已保留，该入口已暂停；请确认该客户端后重新授权。其他客户端可继续使用。");
            snapshot["detail"] = snapshot["warning"].clone();
        } else if let Some(warning) = self.settings.claude_desktop["syncWarning"].as_str() {
            snapshot["warning"] = json!(warning);
            snapshot["detail"] = json!(warning);
        }
        Ok(snapshot)
    }
    fn desktop_snapshot_inner(&self) -> Result<Value> {
        let file = self.root.join("desktop-ledger.json");
        let enabled = self.settings.claude_desktop["syncEnabled"] == true;
        let Some(source) = read(&file)? else {
            return Ok(
                json!({"enabled":enabled,"supported":cfg!(any(target_os="macos",target_os="windows")),"active":false,"modelCount":0,"detail":if enabled{"等待开启 Trace 或原生 Messages 连接"}else{""}}),
            );
        };
        let ledger: Value = serde_json::from_str(&source).map_err(err)?;
        if ledger.get("quarantine").is_some() {
            return Ok(
                json!({"enabled":enabled,"supported":true,"active":false,"quarantined":true,"ownershipReleased":true,"modelCount":0}),
            );
        }
        if ledger["released"] == true {
            return Ok(
                json!({"enabled":enabled,"supported":true,"active":false,"ownershipReleased":true,"modelCount":0,"detail":"外部 Claude Desktop 选择已保留，自动同步已暂停"}),
            );
        }
        if ledger["restored"] == true {
            return Ok(
                json!({"enabled":enabled,"supported":true,"active":false,"modelCount":0,"detail":"外部 Claude Desktop 字段已保留，等待连接刷新"}),
            );
        }
        let (configs, meta, profile) = self.desktop_paths();
        if ledger["writtenMode"] == "1p" {
            let active = configs
                .iter()
                .all(|p| object(p).is_ok_and(|v| v["deploymentMode"] == "1p"));
            return Ok(
                json!({"enabled":enabled,"supported":true,"active":active,"modelCount":0,"official":true,"detail":if active{""}else{"Claude Desktop 官方模式已被外部修改"}}),
            );
        }
        let config = object(&profile)?;
        let written = parse_object(&ledger["writtenProfile"].as_str().map(str::to_string))?;
        let active = written
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| config.get(key) == Some(value))
            && object(&meta)?["appliedId"] == ID
            && configs
                .iter()
                .all(|p| object(p).is_ok_and(|v| v["deploymentMode"] == "3p"));
        Ok(
            json!({"enabled":enabled,"supported":true,"active":active,"modelCount":config["inferenceModels"].as_array().map(Vec::len).unwrap_or(0),"configPath":profile,"detail":if active{""}else{"Claude Desktop 配置已被外部修改"}}),
        )
    }
    pub(super) fn desktop_restore(&self) -> Result<()> {
        file_write::retry_external_edit(|| self.desktop_restore_impl(true, None, None))
    }
    fn desktop_restore_impl(
        &self,
        apply: bool,
        _active_port: Option<u16>,
        _partition: Option<&Partition>,
    ) -> Result<()> {
        if !apply {
            return Ok(());
        }
        let file = self.root.join("desktop-ledger.json");
        let Some(source) = read(&file)? else {
            return Ok(());
        };
        let ledger: Value = serde_json::from_str(&source).map_err(err)?;
        self.retain_desktop_partition(&ledger)?;
        let (configs, meta, profile) = self.desktop_paths();
        let mut writes = vec![];
        for (index, path) in configs.iter().enumerate() {
            let source = read(path)?;
            let mut current = parse_object(&source)?;
            let before = &ledger["configs"][index];
            if let Some(value) = before.get("deploymentMode") {
                current["deploymentMode"] = value.clone();
            } else {
                current.as_object_mut().unwrap().remove("deploymentMode");
            }
            let next = if ledger["configExisted"][index] == false
                && current.as_object().is_some_and(|o| o.is_empty())
            {
                None
            } else {
                Some(current.to_string())
            };
            writes.push((path.clone(), source, next));
        }
        if ledger["writtenMode"] == "3p" {
            let profile_source = read(&profile)?;
            let meta_source = read(&meta)?;
            let mut current = parse_object(&meta_source)?;
            let entries = current["entries"].as_array().cloned().unwrap_or_default();
            let mut entries: Vec<_> = entries.into_iter().filter(|e| e["id"] != ID).collect();
            if let Some(entry) = ledger["meta"]["entries"]
                .as_array()
                .and_then(|e| e.iter().find(|e| e["id"] == ID))
            {
                entries.push(entry.clone());
            }
            if entries.is_empty() && ledger["meta"].get("entries").is_none() {
                current.as_object_mut().unwrap().remove("entries");
            } else {
                current["entries"] = json!(entries);
            }
            if let Some(applied) = ledger["meta"].get("appliedId") {
                current["appliedId"] = applied.clone();
            } else {
                current.as_object_mut().unwrap().remove("appliedId");
            }
            let next = if ledger["metaExisted"] == false
                && current.as_object().is_some_and(|o| o.is_empty())
            {
                None
            } else {
                Some(current.to_string())
            };
            writes.push((meta, meta_source, next));
            writes.push((
                profile,
                profile_source.clone(),
                restore_profile(&profile_source, &ledger)?,
            ));
        }
        writes.push((file, Some(source), None));
        self.desktop_commit(writes)
    }
    pub(super) fn desktop_apply(&self, port: Option<u16>) -> Result<()> {
        let (_, partition) = self.desktop_context();
        self.desktop_apply_for(port, partition.as_ref())
    }
    pub(super) fn desktop_apply_for(
        &self,
        port: Option<u16>,
        partition: Option<&Partition>,
    ) -> Result<()> {
        if self.settings.claude_desktop["syncEnabled"] != true {
            return Ok(());
        }
        let file = self.root.join("desktop-ledger.json");
        if read(&file)?
            .map(|s| serde_json::from_str::<Value>(&s).map_err(err))
            .transpose()?
            .is_some_and(|ledger| ledger["released"] == true || ledger["restored"] == true)
        {
            // Recheck actual dependency before either released/restored
            // shortcut, and persist any fresh external takeover first.
            self.desktop_restore_impl(true, port, partition)?;
            if read(&file)?
                .map(|s| serde_json::from_str::<Value>(&s).map_err(err))
                .transpose()?
                .is_some_and(|ledger| ledger["released"] == true)
            {
                return Ok(());
            }
        }
        let Some(provider) = self.selected_for("claude") else {
            return self.desktop_apply_official(port, partition);
        };
        if self.needs_gateway(provider, "claude") && port.is_none() {
            self.desktop_restore_impl(true, port, partition)?;
            return Ok(());
        }
        let mut models = vec![];
        let mut ids = std::collections::BTreeMap::new();
        if let Some(cache) = read(&self.cache_path(provider))?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|c| c["baseUrl"] == provider.base_url && c["adapter"] == provider.adapter)
        {
            for entry in cache["entries"].as_array().into_iter().flatten() {
                if let Some(id) = entry["id"].as_str().filter(|s| !s.trim().is_empty()) {
                    ids.insert(id.to_string(), entry.clone());
                }
            }
        }
        for role in ["fable", "opus", "sonnet", "haiku"] {
            if let Some(id) = provider.claude_models[role]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                ids.entry(id.to_string())
                    .or_insert_with(|| json!({"id":id}));
            }
        }
        let mut used: std::collections::BTreeSet<_> =
            ids.keys().filter(|id| native(id)).cloned().collect();
        let mut legacy_used = used.clone();
        let mut aliases = serde_json::Map::new();
        for (id, entry) in ids {
            if catalog::metadata::unavailable(&entry)
                || !conversational(&entry)
                || (port.is_none()
                    && resolve_wire(&self.root, provider, Some(&id), "anthropic-messages")
                        != "anthropic-messages")
            {
                continue;
            }
            let name = if native(&id) {
                id.clone()
            } else {
                if port.is_none() {
                    continue;
                }
                let hash = storage::digest(id.as_bytes());
                let base = format!(
                    "claude-sonnet-4-6-v{}",
                    u128::from_str_radix(&hash[..32], 16).map_err(err)?
                );
                let mut name = base.clone();
                let mut suffix = 2;
                while used.contains(&name) {
                    name = format!("{base}:{suffix}");
                    suffix += 1;
                }
                used.insert(name.clone());
                let legacy_base = base.replace("-v", "-");
                let mut legacy = legacy_base.clone();
                let mut suffix = 2;
                while legacy_used.contains(&legacy) {
                    legacy = format!("{legacy_base}-{suffix}");
                    suffix += 1;
                }
                legacy_used.insert(legacy.clone());
                aliases.insert(legacy, json!(id));
                name
            };
            if name != id {
                aliases.insert(name.clone(), json!(id));
            }
            let tier = ["fable", "opus", "sonnet", "haiku"]
                .into_iter()
                .find(|role| provider.claude_models[*role] == id)
                .unwrap_or(if id.contains("opus") {
                    "opus"
                } else if id.contains("haiku") {
                    "haiku"
                } else {
                    "sonnet"
                });
            let mut model = json!({"name":name,"labelOverride":id,"anthropicFamilyTier":tier,"isFamilyDefault":provider.claude_models[tier]==id});
            if entry["contextWindow"]
                .as_u64()
                .is_some_and(|n| n >= 1_000_000)
            {
                model["supports1m"] = json!(true);
            }
            models.push(model);
        }
        if models.is_empty() {
            return Err("没有可提供给 Claude Desktop 的模型，请先选择模型".into());
        }
        let gateway_key = if port.is_some() && !provider.subscription_account_id.is_empty() {
            "xwxdeck-local-subscription"
        } else {
            &provider.bearer_token
        };
        let profile_content=json!({"chatTabEnabled":true,"disableDeploymentModeChooser":true,"inferenceProvider":"gateway","inferenceCredentialKind":"static","inferenceGatewayAuthScheme":"x-api-key","modelDiscoveryEnabled":false,"modelCatalogEnabled":true,"inferenceGatewayBaseUrl":port.map(|port|format!("http://127.0.0.1:{port}/claude-desktop")).unwrap_or_else(||Self::claude_base(provider)),"inferenceGatewayApiKey":gateway_key,"inferenceModels":models}).to_string();
        let (configs, meta, profile) = self.desktop_paths();
        let ledger_source = read(&file)?;
        let original = ledger_source
            .clone()
            .map(|s| serde_json::from_str::<Value>(&s).map_err(err))
            .transpose()?;
        let mut config_values = vec![];
        let mut config_sources = vec![];
        for path in &configs {
            let source = read(path)?;
            let current = parse_object(&source)?;
            config_sources.push(source);
            config_values.push(current);
        }
        let meta_source = read(&meta)?;
        let profile_source = read(&profile)?;
        let mut metadata = parse_object(&meta_source)?;
        let mut profile_value = parse_object(&profile_source)?;
        let written_profile: Value = serde_json::from_str(&profile_content).map_err(err)?;
        for (key, value) in written_profile.as_object().ok_or("Desktop profile 无效")? {
            profile_value[key] = value.clone();
        }
        let profile_content = profile_value.to_string();
        let mut ledger=original.unwrap_or_else(||json!({"configs":config_values,"configExisted":config_sources.iter().map(Option::is_some).collect::<Vec<_>>(),"meta":metadata,"metaExisted":meta_source.is_some(),"profile":profile_source}));
        // Official mode only owns deploymentMode. The user may have edited or
        // selected a library profile since then; capture that current baseline
        // when we first take ownership of the library again.
        if ledger["writtenMode"] == "1p" {
            ledger["meta"] = metadata.clone();
            ledger["metaExisted"] = json!(meta_source.is_some());
            ledger["profile"] = json!(profile_source);
        }
        ledger["writtenMode"] = json!("3p");
        // Only record fields Deck actually wrote. Recording the merged
        // document here would adopt user additions and delete them on stop.
        ledger["writtenProfile"] = json!(written_profile.to_string());
        ledger["aliases"] = json!(aliases);
        ledger["local"] = json!(port.is_some());
        // Durable ownership evidence is written before routing a Desktop client to localhost.
        let mut changes = vec![(file.clone(), ledger_source, Some(ledger.to_string()))];
        for ((path, mut current), before) in
            configs.into_iter().zip(config_values).zip(config_sources)
        {
            current["deploymentMode"] = json!("3p");
            changes.push((path, before, Some(current.to_string())));
        }
        let mut entries = metadata["entries"].as_array().cloned().unwrap_or_default();
        if !entries.iter().any(|entry| entry["id"] == ID) {
            entries.push(json!({"id":ID,"name":"XwX Deck"}));
        }
        metadata["entries"] = json!(entries);
        metadata["appliedId"] = json!(ID);
        changes.push((meta, meta_source, Some(metadata.to_string())));
        changes.push((profile, profile_source, Some(profile_content)));
        self.desktop_commit(changes)?;
        if port.is_some() {
            match fs::remove_file(self.root.join("desktop-partition.json")) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(err(e)),
            }
        }
        Ok(())
    }
    fn desktop_apply_official(
        &self,
        port: Option<u16>,
        partition: Option<&Partition>,
    ) -> Result<()> {
        let file = self.root.join("desktop-ledger.json");
        if let Some(source) = read(&file)? {
            let ledger: Value = serde_json::from_str(&source).map_err(err)?;
            if ledger["writtenMode"] == "1p" && ledger["restored"] != true {
                let (configs, _, _) = self.desktop_paths();
                if configs
                    .iter()
                    .all(|p| object(p).is_ok_and(|v| v["deploymentMode"] == "1p"))
                {
                    return Ok(());
                }
                // Continue through restoration and apply the requested official mode.
            }
            self.desktop_restore_impl(true, port, partition)?;
        }
        let (configs, meta, profile) = self.desktop_paths();
        let sources: Vec<_> = configs.iter().map(|p| read(p)).collect::<Result<_>>()?;
        let values: Vec<_> = sources.iter().map(parse_object).collect::<Result<_>>()?;
        let meta_source = read(&meta)?;
        let metadata = parse_object(&meta_source)?;
        let profile_source = read(&profile)?;
        let ledger_source = read(&file)?;
        let previous = ledger_source
            .as_ref()
            .map(|s| serde_json::from_str::<Value>(s).map_err(err))
            .transpose()?
            .unwrap_or(Value::Null);
        let preserved_modes = previous["preservedConfigIndices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ledger = json!({"configs":values,"configExisted":sources.iter().map(Option::is_some).collect::<Vec<_>>(),"meta":metadata,"metaExisted":meta_source.is_some(),"profile":profile_source,"writtenMode":"1p","local":false,"aliases":{},"preservedProfileFields":previous["preservedProfileFields"],"preservedConfigIndices":preserved_modes});
        let mut changes = vec![(file, ledger_source, Some(ledger.to_string()))];
        for (index, ((path, source), mut current)) in
            configs.into_iter().zip(sources).zip(values).enumerate()
        {
            if preserved_modes.contains(&json!(index)) {
                continue;
            }
            current["deploymentMode"] = json!("1p");
            changes.push((path, source, Some(current.to_string())));
        }
        self.desktop_commit(changes)
    }
    pub(super) fn desktop_reauthorize(&self) -> Result<()> {
        let path = self.root.join("desktop-ledger.json");
        if let Some(source) = read(&path)? {
            let ledger: Value = serde_json::from_str(&source).map_err(err)?;
            if ledger["released"] == true
                || ledger["restored"] == true
                || ledger["preservedProfileFields"]
                    .as_array()
                    .is_some_and(|fields| !fields.is_empty())
                || ledger["preservedConfigIndices"]
                    .as_array()
                    .is_some_and(|indices| !indices.is_empty())
            {
                write(
                    &self
                        .root
                        .join(format!("desktop-released-{}.json", millis())),
                    &source,
                )?;
                self.desktop_commit(vec![(path, Some(source), None)])?;
            }
        }
        Ok(())
    }
}

fn replace(path: &Path, before: &Option<String>, after: &Option<String>) -> Result<()> {
    if read(path)? != *before {
        return Err("配置在写入前被其他软件修改，正在合并最新内容".into());
    }
    if before == after {
        return Ok(());
    }
    match after {
        Some(content) => {
            let parent = path.parent().ok_or("Claude Desktop 路径无效")?;
            // Verify every existing ancestor before creating missing directories.
            for ancestor in parent.ancestors() {
                if fs::symlink_metadata(ancestor).is_ok() && !same_physical_path(ancestor)? {
                    return Err("Claude Desktop 路径包含符号链接，未写入".into());
                }
            }
            fs::create_dir_all(parent).map_err(err)?;
            if !same_physical_path(parent)? {
                return Err("Claude Desktop 配置目录发生变化，未写入".into());
            }
            if read(path)? != *before {
                return Err("配置在写入前被其他软件修改，正在合并最新内容".into());
            }
            write_checked(path, before.as_deref().unwrap_or_default(), content)
        }
        None => {
            if before.is_some() {
                fs::remove_file(path).map_err(err)?;
            }
            Ok(())
        }
    }
}
impl Pilot {
    fn desktop_allowed_paths(&self) -> Vec<PathBuf> {
        let (mut paths, meta, profile) = self.desktop_paths();
        paths.extend(
            LEGACY_IDS
                .iter()
                .map(|id| meta.parent().unwrap().join(format!("{id}.json"))),
        );
        paths.extend([
            meta,
            profile,
            self.root.join("desktop-ledger.json"),
            self.root.join("claude-desktop-sync-state.json"),
        ]);
        paths
    }
    pub(super) fn desktop_commit(
        &self,
        changes: Vec<(PathBuf, Option<String>, Option<String>)>,
    ) -> Result<()> {
        let journal = self.root.join("desktop-recovery.json");
        if let Some(pending) = read(&journal)? {
            self.backup_client_repair("pending-desktop-transaction", &pending)?;
            fs::remove_file(&journal).map_err(err)?;
        }
        let allowed = self.desktop_allowed_paths();
        let mut unique = std::collections::HashSet::new();
        for (path, _, _) in &changes {
            if !allowed.contains(path) || !unique.insert(path.clone()) {
                return Err("Claude Desktop 事务路径无效".into());
            }
        }
        let rows: Vec<_> = changes
            .iter()
            .map(|(path, before, after)| json!({"path":path,"before":before,"after":after}))
            .collect();
        let source = json!({"version":1,"changes":rows}).to_string();
        self.backup_client_repair("desktop-transaction", &source)?;
        write(&journal, &source)?;
        complete_independent(changes.iter().map(|(path, before, after)| {
            file_write::retry_external_edit(|| {
                let current = read(path)?;
                let updated = rebase_change(&current, before, after)?;
                replace(path, &current, &updated)
            })
        }))?;
        if read(&journal)?.as_deref() != Some(&source) {
            if let Some(external) = read(&journal)? {
                self.backup_client_repair("desktop-journal", &external)?;
            }
        }
        fs::remove_file(journal).map_err(err)
    }
    pub(super) fn recover_desktop_transaction(&self) -> Result<()> {
        let path = self.root.join("desktop-recovery.json");
        let Some(source) = read(&path)? else {
            return Ok(());
        };
        let journal: Value =
            serde_json::from_str(&source).map_err(|_| "Claude Desktop 事务损坏，恢复记录已保留")?;
        let changes = journal["changes"]
            .as_array()
            .filter(|c| c.len() <= 16)
            .ok_or("Claude Desktop 恢复事务无效")?;
        if journal["version"] != 1 {
            return Err("Claude Desktop 恢复版本无效".into());
        }
        let allowed = self.desktop_allowed_paths();
        let mut unique = std::collections::HashSet::new();
        let mut results = vec![];
        for row in changes {
            let file = PathBuf::from(text(row, "path"));
            if !allowed.contains(&file) || !unique.insert(file.clone()) {
                results.push(Err("Claude Desktop 恢复路径不匹配，未写入".into()));
                continue;
            }
            let before = row["before"].as_str().map(str::to_string);
            let after = row["after"].as_str().map(str::to_string);
            results.push(file_write::retry_external_edit(|| {
                let current = read(&file)?;
                let updated = rebase_change(&current, &before, &after)?;
                replace(&file, &current, &updated)
            }));
        }
        complete_independent(results)?;
        if read(&path)?.as_deref() != Some(&source) {
            if let Some(external) = read(&path)? {
                self.backup_client_repair("desktop-journal", &external)?;
            }
        }
        fs::remove_file(path).map_err(err)
    }
}

#[cfg(test)]
mod role_model_tests {
    use super::*;

    #[test]
    fn gemini_conversation_is_bridgeable_but_not_a_native_desktop_model_id() {
        assert!(conversational(
            &json!({"id":"gemini-test","protocols":["gemini"],"outputModalities":["text"]})
        ));
        assert!(!native("gemini-test"));
        assert!(!conversational(
            &json!({"id":"embedding-test","protocols":["gemini"],"outputModalities":["embedding"]})
        ));
        assert!(!conversational(
            &json!({"id":"unknown","protocols":["unsupported"]})
        ));
    }

    #[test]
    fn concrete_role_targets_are_not_remapped_through_another_role() {
        let root = std::env::temp_dir().join(format!("claude-role-{}", std::process::id()));
        let provider = Provider {
            claude_models: json!({
                "fable":"claude-opus-5-5",
                "opus":"gpt-6.1-sol",
                "sonnet":"glm-5",
                "haiku":"claude-haiku-5-5"
            }),
            ..Provider::default()
        };
        for model in [
            "claude-opus-5-5",
            "gpt-6.1-sol",
            "glm-5",
            "claude-haiku-5-5",
        ] {
            assert_eq!(request_model(&root, &provider, model, false), model);
        }
        assert_eq!(
            request_model(&root, &provider, "claude-opus-5-5[1m]", false),
            "claude-opus-5-5"
        );
        assert_eq!(
            request_model(&root, &provider, "opus", false),
            "gpt-6.1-sol"
        );
        assert_eq!(
            request_model(&root, &provider, "fable", false),
            "claude-opus-5-5"
        );
    }
}
