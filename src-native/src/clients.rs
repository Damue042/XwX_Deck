use super::*;

// Only an explicit service selection may initialize a never-managed CLI home.
// Existing homes and their permissions are left to the normal merge path.
fn initialize_first_client_home(home: &Path, previously_managed: bool) -> Result<()> {
    match fs::symlink_metadata(home) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(err(error)),
    }
    if previously_managed {
        return Err("客户端配置目录已消失。请先恢复目录，服务选择和恢复记录已保留".into());
    }
    if !home.is_absolute()
        || home
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("客户端配置目录必须是有效绝对路径".into());
    }
    let parent = home.parent().ok_or("客户端配置目录没有有效父目录")?;
    for ancestor in parent.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)
            .map_err(|_| "客户端配置的父目录不存在。请先恢复或建立父目录".to_string())?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("客户端配置目录不能经过链接或文件，原位置已保留".into());
        }
    }
    if !same_physical_path(parent)? {
        return Err("客户端配置目录经过重定向，原位置已保留".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(home)
            .map_err(err)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(home).map_err(err)?;
    if !same_physical_path(home)? {
        return Err("客户端配置目录在初始化期间发生变化，现有现场已保留".into());
    }
    Ok(())
}

pub(super) const CLAUDE_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_FAST_MODEL",
    "ANTHROPIC_REASONING_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL_NAME",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL_NAME",
    "ANTHROPIC_SMALL_FAST_MODEL",
];

// Historical ledgers may contain these user policies. Never restore or clear
// them: absence can also be a newer deliberate user edit.
pub(super) const CLAUDE_RETIRED_KEYS: &[&str] = &[
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
];

fn set_claude_role_models(env: &mut serde_json::Map<String, Value>, models: &Value) {
    for role in ["fable", "opus", "sonnet", "haiku"] {
        for suffix in ["MODEL", "MODEL_NAME"] {
            let key = format!("ANTHROPIC_DEFAULT_{}_{suffix}", role.to_uppercase());
            if let Some(model) = models[role].as_str().filter(|model| !model.is_empty()) {
                env.insert(key, json!(model));
            } else {
                env.remove(&key);
            }
        }
    }
}

pub(super) struct OfficialCatalog {
    cache: Option<Value>,
    pub(super) provider: Option<Provider>,
    account_id: String,
    selected: String,
}
impl OfficialCatalog {
    pub(super) async fn execute(&self) -> Result<Value> {
        let mut cache = self.cache.clone();
        if let Some(provider) = self.provider.as_ref() {
            let base = provider.base_url.trim_end_matches('/');
            let url = if provider.oauth && base.ends_with("/backend-api") {
                format!("{base}/codex/models")
            } else {
                format!("{base}/models")
            };
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(8))
                .build()
                .map_err(err)?;
            let mut request = client.get(&url).bearer_auth(&provider.bearer_token);
            if provider.oauth {
                request = request.query(&[("client_version", env!("CARGO_PKG_VERSION"))]);
                if !self.account_id.is_empty() {
                    request = request.header("ChatGPT-Account-Id", &self.account_id);
                }
            }
            let response = request
                .send()
                .await
                .map_err(|_| "官方模型目录请求失败，请检查网络后重试")?;
            if !response.status().is_success() {
                return Err(format!(
                    "官方模型目录读取失败（HTTP {}），请刷新客户端登录后重试；已选模型保留",
                    response.status().as_u16()
                ));
            }
            let body: Value = response
                .json()
                .await
                .map_err(|_| "官方模型目录格式无法识别")?;
            if !provider.oauth {
                let rows = body["data"]
                    .as_array()
                    .ok_or("官方 API 模型目录格式无法识别")?;
                let mut entries: Vec<Value> = rows
                    .iter()
                    .filter_map(|row| {
                        row["id"].as_str().filter(|id| !id.is_empty()).map(|id| {
                            json!({"id":id,"vendor":catalog::resolve_official_vendor(id, "OpenAI"),"protocols":["openai-responses"],
                                "clients":["codex"],"protocolsDeclared":false})
                        })
                    })
                    .collect();
                if !provider.codex_model.is_empty()
                    && !entries.iter().any(|e| e["id"] == provider.codex_model)
                {
                    entries.push(json!({"id":provider.codex_model,"vendor":"已配置",
                            "protocols":["openai-responses"],"clients":["codex"]}));
                }
                return Ok(json!(entries));
            }
            if !body["models"].is_array() {
                return Err(
                    "当前授权未返回套餐模型目录，请重新选择订阅账号后重试；已选模型保留".into(),
                );
            }
            // Never rewrite Codex's own cache or credentials.
            cache = Some(body);
        }
        let mut entries = vec![];
        for row in cache
            .as_ref()
            .and_then(|c| c["models"].as_array())
            .into_iter()
            .flatten()
        {
            let id = text(row, "slug");
            if id.is_empty() || row["visibility"] != "list" || row["supported_in_api"] == false {
                continue;
            }
            let mut entry = with_codex_metadata(
                json!({"id":id,"vendor":catalog::resolve_official_vendor(id, "ChatGPT 官方登录"),"protocols":["openai-responses"],"clients":["codex"],"protocolsDeclared":true}),
                row,
            );
            if row["display_name"].is_string() {
                entry["displayName"] = row["display_name"].clone();
            }
            if row["context_window"].as_u64().is_some_and(|n| n > 0) {
                entry["contextWindow"] = row["context_window"].clone();
                entry["codexContextWindow"] = row["context_window"].clone();
                entry["codexContextWindowSource"] = json!("codex");
                entry["nativeCodexContextWindow"] = row["context_window"].clone();
            }
            if row["input_modalities"].is_array() {
                entry["inputModalities"] = row["input_modalities"].clone();
            }
            let levels: Vec<_> = row["supported_reasoning_levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().or_else(|| v["effort"].as_str()))
                .collect();
            if !levels.is_empty() {
                entry["reasoningLevels"] = json!(levels);
            }
            if row["default_reasoning_level"].is_string() {
                entry["defaultReasoningLevel"] = row["default_reasoning_level"].clone();
            }
            entries.push(entry);
        }
        let selected = self.selected.as_str();
        if !selected.is_empty() && !entries.iter().any(|e| e["id"] == selected) {
            entries.push(json!({"id":selected,"vendor":"已配置","protocols":["openai-responses"],"clients":["codex"]}));
        }
        Ok(json!(entries))
    }
}

fn with_codex_metadata(mut entry: Value, raw: &Value) -> Value {
    catalog::metadata::attach(&mut entry, raw);
    if raw["context_window"].as_u64().is_some_and(|n| n > 0) {
        entry["codexContextWindow"] = raw["context_window"].clone();
        entry["codexContextWindowSource"] = json!("codex");
        entry["nativeCodexContextWindow"] = raw["context_window"].clone();
    }
    if let Some(capabilities) = entry
        .as_object_mut()
        .unwrap()
        .remove("providerCapabilities")
    {
        entry["nativeCapabilities"] = capabilities;
    }
    entry
}

fn provider_cache(root: &Path, provider: &Provider) -> PathBuf {
    root.join(format!(
        "provider-{}-models.json",
        &storage::digest(provider.id.as_bytes())[..24]
    ))
}
pub(super) async fn subscription_catalog(
    accounts: &subscriptions::Accounts,
    root: &Path,
    provider: &Provider,
) -> Result<Value> {
    let body = accounts.catalog(&provider.subscription_account_id).await?;
    let fallback_vendor = catalog::provider_fallback_vendor(provider);
    if provider.subscription_account_id.starts_with("cursor-") {
        let rows = body["models"]
            .as_array()
            .ok_or("无效 Cursor 订阅模型目录")?;
        return Ok(json!(rows.iter().filter(|m|m["isHidden"]!=true&&m["isChatOnly"]!=true&&m["onlySupportsCmdK"]!=true&&m["supportsAgent"]!=false).filter_map(|m|m["name"].as_str().map(|id|catalog::with_service_metadata(json!({"id":if id=="default"{"auto"}else{id},"displayName":m["clientDisplayName"].as_str().unwrap_or(id),"vendor":fallback_vendor,"protocols":["chat-completions"],"protocolsDeclared":true,"clients":["codex","claude"]}), m))).collect::<Vec<_>>()));
    }
    if provider.subscription_account_id.starts_with("kiro-") {
        let rows = body["models"].as_array().ok_or("无效 Kiro 订阅模型目录")?;
        let default_id = body["defaultModel"]["modelId"].as_str().unwrap_or("");
        let mut entries: Vec<Value> = Vec::new();
        for m in rows {
            let Some(id) = m["modelId"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let display = m["modelName"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != id)
                .unwrap_or(if id == "auto" { "Auto" } else { id });
            let mut raw = m.clone();
            if let Some(max_in) = m["tokenLimits"]["maxInputTokens"]
                .as_u64()
                .filter(|&n| n > 0)
            {
                raw["context_length"] = json!(max_in);
                raw["max_input_tokens"] = json!(max_in);
            }
            if let Some(max_out) = m["tokenLimits"]["maxOutputTokens"]
                .as_u64()
                .filter(|&n| n > 0)
            {
                raw["max_output_tokens"] = json!(max_out);
            }
            if let Some(types) = m["supportedInputTypes"]
                .as_array()
                .filter(|a| !a.is_empty())
            {
                let mut modalities: Vec<Value> = Vec::new();
                let mut has_image = false;
                for item in types.iter().filter_map(Value::as_str) {
                    let lower = item.trim().to_ascii_lowercase();
                    if lower.is_empty() {
                        continue;
                    }
                    if lower == "image" {
                        has_image = true;
                    }
                    let v = json!(lower);
                    if !modalities.contains(&v) {
                        modalities.push(v);
                    }
                }
                if !modalities.is_empty() {
                    raw["input_modalities"] = json!(modalities);
                    raw["vision"] = json!(has_image);
                }
            }
            if let Some(native) = kiro_protocol::native_of(&m["additionalModelRequestFieldsSchema"])
            {
                raw["reasoning"] = json!(true);
                if !native.levels.is_empty() {
                    raw["reasoning_levels"] = json!(native.levels);
                }
                if native.adaptive {
                    raw["adaptive_thinking"] = json!(true);
                }
            }
            let mut entry = catalog::with_service_metadata(
                json!({
                    "id": id,
                    "displayName": display,
                    "vendor": fallback_vendor,
                    "protocols": ["anthropic-messages"],
                    "protocolsDeclared": true,
                    "clients": ["codex", "claude"]
                }),
                &raw,
            );
            if let Some(capabilities) = entry.get("providerCapabilities").cloned() {
                entry["nativeCapabilities"] = capabilities;
            }
            if id == default_id {
                entries.insert(0, entry);
            } else {
                entries.push(entry);
            }
        }
        return Ok(json!(entries));
    }
    if provider
        .subscription_account_id
        .starts_with("claude-subscription-")
    {
        let rows = body["data"].as_array().ok_or("无效 Claude 订阅模型目录")?;
        return Ok(json!(rows.iter().filter_map(|m|m["id"].as_str().map(|id|catalog::with_service_metadata(json!({"id":id,"displayName":m["display_name"].as_str().unwrap_or(id),"vendor":fallback_vendor,"protocols":["anthropic-messages"],"protocolsDeclared":true,"clients":["codex","claude"]}), m))).collect::<Vec<_>>()));
    }
    if provider.subscription_account_id.starts_with("copilot-") {
        let rows = body["data"].as_array().ok_or("无效 Copilot 订阅模型目录")?;
        let entries:Vec<_>=rows.iter().filter(|m|copilot_accounts::CopilotAccounts::model_visible(m)).filter_map(|m|m["id"].as_str().map(|id| {
                    let endpoints=m["supported_endpoints"].as_array();
                    let mut protocols=vec![];
                    for endpoint in endpoints.into_iter().flatten().filter_map(Value::as_str) {match endpoint {"/responses"|"/v1/responses"=>protocols.push("openai-responses"),"/chat/completions"|"/v1/chat/completions"=>protocols.push("chat-completions"),"/messages"|"/v1/messages"=>protocols.push("anthropic-messages"),_=>{}}}
                    if protocols.is_empty(){protocols.push("chat-completions");}
                    catalog::with_service_metadata(json!({"id":id,"displayName":m["name"].as_str().unwrap_or(id),"vendor":fallback_vendor,"protocols":protocols,"protocolsDeclared":true,"clients":["codex","claude"]}), m)
                })).collect();
        write(
            &provider_cache(root, provider),
            &json!({"baseUrl":provider.base_url,"adapter":provider.adapter,"entries":entries})
                .to_string(),
        )?;
        return Ok(json!(entries));
    }
    if provider.subscription_account_id.starts_with("grok-") {
        let rows = body["data"].as_array().ok_or("无效 Grok 订阅模型目录")?;
        return Ok(json!(rows.iter().filter_map(|m|m["id"].as_str().map(|id|catalog::with_service_metadata(json!({"id":id,"displayName":m["name"].as_str().unwrap_or(id),"vendor":fallback_vendor,"protocols":["openai-responses"],"protocolsDeclared":true,"clients":["codex","claude"]}), m))).collect::<Vec<_>>()));
    }
    let rows = body["models"].as_array().ok_or("无效订阅模型目录")?;
    let entries:Vec<_>=rows.iter().filter(|m|m["visibility"]=="list").filter_map(|m|m["slug"].as_str().map(|id|with_codex_metadata(json!({"id":id,"displayName":m["display_name"],"vendor":fallback_vendor,"protocols":["openai-responses"],"protocolsDeclared":true,"clients":["codex","claude"]}), m))).collect();
    Ok(json!(entries))
}

/// Matches real Codex CLI/Desktop auth.json precedence:
/// - `auth_mode == "chatgpt"` with non-empty `tokens.access_token` => `"chatgpt"`
/// - `auth_mode` absent, `OPENAI_API_KEY` absent/null, non-empty `tokens.access_token` => `"chatgpt"`
/// - `auth_mode == "apikey"` or absent, with string `OPENAI_API_KEY` (even `""`) => `"api-key"`
/// - otherwise => `"unknown"`
pub(super) fn codex_auth_mode(auth: &Value) -> &'static str {
    let has_oauth = auth["tokens"]["access_token"]
        .as_str()
        .is_some_and(|s| !s.is_empty());
    let has_api_key_field = auth.get("OPENAI_API_KEY").is_some_and(Value::is_string);
    match auth.get("auth_mode").and_then(Value::as_str) {
        Some("chatgpt") => {
            if has_oauth {
                "chatgpt"
            } else {
                "unknown"
            }
        }
        Some("apikey") => {
            if has_api_key_field {
                "api-key"
            } else {
                "unknown"
            }
        }
        _ => {
            if has_api_key_field {
                "api-key"
            } else if has_oauth {
                "chatgpt"
            } else {
                "unknown"
            }
        }
    }
}

fn is_official_openai_base(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    matches!(parsed.host_str(), Some("api.openai.com" | "chatgpt.com"))
}

fn is_official_or_local_codex_host(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    matches!(
        parsed.host_str(),
        Some("api.openai.com" | "chatgpt.com" | "127.0.0.1" | "localhost" | "::1" | "[::1]")
    )
}

pub(super) fn codex_config_uses_third_party_openai_auth(config: &DocumentMut) -> bool {
    if config
        .get("openai_base_url")
        .and_then(Item::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|url| !is_official_or_local_codex_host(url))
    {
        return true;
    }
    let active = config
        .get("model_provider")
        .and_then(Item::as_str)
        .unwrap_or("openai");
    if active != "openai" && active != "xwx_deck" {
        if let Some(table) = config
            .get("model_providers")
            .and_then(|providers| providers.get(active))
            .and_then(Item::as_table_like)
        {
            let third_party_base = table
                .get("base_url")
                .and_then(Item::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some_and(|url| !is_official_or_local_codex_host(url));
            let uses_auth_json = table
                .get("requires_openai_auth")
                .and_then(Item::as_bool)
                .unwrap_or_else(|| {
                    table
                        .get("experimental_bearer_token")
                        .and_then(Item::as_str)
                        .is_none_or(str::is_empty)
                        && table
                            .get("env_key")
                            .and_then(Item::as_str)
                            .is_none_or(str::is_empty)
                        && table.get("auth").is_none()
                });
            if third_party_base && uses_auth_json {
                return true;
            }
        }
    }
    false
}

const CODEX_AUTH_OWNED_KEYS: &[&str] = &[
    "auth_mode",
    "OPENAI_API_KEY",
    "tokens",
    "last_refresh",
    "account_id",
];

impl Pilot {
    /// A bound import of the client's current login uses the client's native
    /// authentication. Other accounts still need Deck to supply credentials.
    pub(super) fn codex_native_official(&self, provider: &Provider) -> bool {
        let id = provider.subscription_account_id.as_str();
        if !official_accounts::is_official(id) {
            return false;
        }
        let Some(auth) = read(&self.codex_home().join("auth.json"))
            .ok()
            .flatten()
            .and_then(|source| serde_json::from_str::<Value>(&source).ok())
            .filter(|auth| codex_auth_mode(auth) == "chatgpt")
        else {
            return false;
        };
        if id == "official-chatgpt" {
            return true;
        }
        let key = official_accounts::account_key(&auth);
        if self.subscriptions.official_matches_synced_local(id, &key) {
            return true;
        }
        self.settings
            .other
            .get(imported_subscriptions::KEY)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|registration| {
                registration["id"] == id
                    && registration["kind"] == "official"
                    && registration["identity"] == key
            })
    }

    fn is_third_party_codex_api_key(
        &self,
        api_key: &str,
        current_config: Option<&DocumentMut>,
        direct_before: Option<&DocumentMut>,
    ) -> bool {
        if api_key.is_empty() {
            return true;
        }
        if self.settings.connections.iter().any(|p| {
            !p.official
                && p.subscription_account_id.is_empty()
                && !is_official_openai_base(&p.base_url)
                && p.bearer_token == api_key
        }) {
            return true;
        }
        current_config.is_some_and(codex_config_uses_third_party_openai_auth)
            || direct_before.is_some_and(codex_config_uses_third_party_openai_auth)
    }

    fn clear_conflicting_codex_auth_file(&self, force_api_key_cleanup: bool) -> Result<bool> {
        let path = self.codex_home().join("auth.json");
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err("auth.json 不能经过符号链接".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(err(error)),
        }
        let Some(source) = read(&path)? else {
            return Ok(false);
        };
        let Ok(existing) = serde_json::from_str::<Value>(&source) else {
            return Ok(false);
        };
        let Some(object) = existing.as_object() else {
            return Ok(false);
        };
        if codex_auth_mode(&existing) == "chatgpt" {
            return Ok(false);
        }
        let has_oauth = existing["tokens"]["access_token"]
            .as_str()
            .is_some_and(|s| !s.is_empty());
        let api_key = existing.get("OPENAI_API_KEY").and_then(Value::as_str);
        let current_config = self.config().ok();
        let direct_before = self
            .direct_ledger("codex")
            .ok()
            .flatten()
            .and_then(|ledger| doc(text(&ledger, "before")).ok());
        let conflicting_api_key = api_key.is_some_and(|key| {
            force_api_key_cleanup
                || self.is_third_party_codex_api_key(
                    key,
                    current_config.as_ref(),
                    direct_before.as_ref(),
                )
        });
        let broken_empty = !has_oauth
            && api_key.is_none()
            && existing.get("auth_mode").and_then(Value::as_str) != Some("apikey");
        if !conflicting_api_key && !broken_empty {
            return Ok(false);
        }
        self.backup_client_repair("codex-auth", &source)?;
        if has_oauth {
            let merged = official_accounts::merge_chatgpt_auth(Some(&existing), &existing);
            write_checked(&path, &source, &merged.to_string())?;
            return Ok(true);
        }
        let mut cleaned = object.clone();
        for key in CODEX_AUTH_OWNED_KEYS {
            cleaned.remove(*key);
        }
        if cleaned.is_empty() {
            fs::remove_file(&path).map_err(err)?;
        } else {
            cleaned.insert("auth_mode".into(), json!("apikey"));
            cleaned.insert("OPENAI_API_KEY".into(), Value::Null);
            write_checked(&path, &source, &Value::Object(cleaned).to_string())?;
        }
        Ok(true)
    }

    pub(super) async fn sync_official_codex_auth(&self, allow_null_cleanup: bool) -> Result<bool> {
        if let Some(provider) = self
            .selected()
            .filter(|p| official_accounts::is_official(&p.subscription_account_id))
        {
            let synced = self
                .subscriptions
                .sync_official_to_local(&provider.subscription_account_id, &|raw| {
                    self.backup_client_repair("codex-auth", raw)
                })
                .await?;
            if synced {
                return Ok(true);
            }
            if imported_subscriptions::is_imported(&provider.subscription_account_id) {
                return self.clear_conflicting_codex_auth_file(false);
            }
            return Ok(false);
        }
        if allow_null_cleanup && self.selected().is_none() {
            return self.clear_conflicting_codex_auth_file(false);
        }
        Ok(false)
    }

    pub(super) fn repair_stale_codex_official_auth(&self) -> Result<()> {
        let Some(provider) = self
            .selected()
            .filter(|p| official_accounts::is_official(&p.subscription_account_id))
        else {
            return Ok(());
        };
        let synced = self
            .subscriptions
            .sync_official_to_local_blocking(&provider.subscription_account_id, &|raw| {
                self.backup_client_repair("codex-auth", raw)
            })?;
        if synced && self.config_path().exists() {
            self.write_direct(false)?;
        }
        Ok(())
    }

    /// Separate direct protocol/authentication support from login preservation.
    fn gateway_requirement(&self, provider: &Provider, client: &str) -> (&'static str, bool) {
        let native_official = client == "codex" && self.codex_native_official(provider);
        let direct_reason = if !provider.subscription_account_id.is_empty()
            && (client != "codex" || !native_official && !native_auth::available(provider))
        {
            "subscription-authentication"
        } else if native_official {
            "none"
        } else if client == "codex" {
            if !provider.codex_model.is_empty()
                && !["responses", "openai-responses"].contains(
                    &resolve_wire(
                        &self.root,
                        provider,
                        Some(&provider.codex_model),
                        "responses",
                    )
                    .as_str(),
                )
            {
                "protocol-conversion"
            } else {
                "none"
            }
        } else {
            let models = provider
                .claude_models
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            let conversion = if models.is_empty() {
                resolve_wire(&self.root, provider, None, "anthropic-messages")
                    != "anthropic-messages"
            } else {
                models.iter().any(|model| {
                    resolve_wire(&self.root, provider, Some(model), "anthropic-messages")
                        != "anthropic-messages"
                })
            };
            if conversion {
                "protocol-conversion"
            } else {
                "none"
            }
        };
        let reason = if direct_reason != "none" {
            direct_reason
        } else if client == "codex" && self.preserve_official_login() && !native_official {
            "preserve-official-login"
        } else {
            "none"
        };
        (reason, direct_reason == "none")
    }
    pub(super) fn needs_gateway(&self, provider: &Provider, client: &str) -> bool {
        self.gateway_requirement(provider, client).0 != "none"
    }
    pub(super) fn client_route(&self, provider: &Provider, client: &str) -> Value {
        let (reason, direct_supported) = self.gateway_requirement(provider, client);
        let model = if client == "codex" {
            provider.codex_model.as_str()
        } else {
            ""
        };
        json!({"traceRequired":reason!="none","reason":reason,"directSupported":direct_supported,
            "model":model,"wire":if client=="codex" { resolve_wire(&self.root,provider,Some(model),"responses") } else { "".into() }})
    }
    pub(super) fn apply_client_route(&self, snapshot: &mut Value, client: &str) {
        let route = self.selected_for(client).map(|p| self.client_route(p, client))
            .unwrap_or_else(|| json!({"traceRequired":false,"reason":"none","directSupported":true,"model":"","wire":""}));
        for (key, source) in [
            ("traceRequired", "traceRequired"),
            ("traceRequirementReason", "reason"),
            ("directSupported", "directSupported"),
            ("model", "model"),
            ("wire", "wire"),
        ] {
            snapshot[key] = route[source].clone();
        }
    }

    pub(super) fn prepare_first_client_home(&self, client: &str) -> Result<()> {
        let (home, journal) = match client {
            "codex" => (self.codex_home(), "codex-direct.json"),
            "claude" => (self.claude_dir(), "claude-direct.json"),
            _ => return Err("无效客户端".into()),
        };
        initialize_first_client_home(&home, self.root.join(journal).exists())
    }

    pub(super) async fn prepare_native_auth(&mut self) -> Result<()> {
        let Some(id) = self.settings.selected["codex"].as_str().map(str::to_owned) else {
            return Ok(());
        };
        let Some(index) = self.settings.connections.iter().position(|p| p.id == id) else {
            return Ok(());
        };
        let mut provider = self.settings.connections[index].clone();
        if self.codex_native_official(&provider) {
            native_auth::clear(&mut provider);
        } else {
            native_auth::prepare(&self.subscriptions, &mut provider).await?;
        }
        if provider.other != self.settings.connections[index].other {
            self.settings.connections[index] = provider;
            self.persist()?;
        }
        Ok(())
    }
    pub(super) fn official_catalog_context(&self, refresh: bool) -> Result<OfficialCatalog> {
        let provider = if refresh {
            self.official_codex()?
                .filter(|p| !p.bearer_token.is_empty())
        } else {
            None
        };
        let auth: Value = read(&self.codex_home().join("auth.json"))?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        if provider.as_ref().is_some_and(|p| {
            p.oauth && auth["tokens"]["access_token"].as_str() != Some(p.bearer_token.as_str())
        }) {
            return Err("客户端登录已更改，请重新加载模型目录".into());
        }
        Ok(OfficialCatalog {
            cache: read(&self.codex_home().join("models_cache.json"))?
                .and_then(|s| serde_json::from_str(&s).ok()),
            provider,
            account_id: auth["tokens"]["account_id"]
                .as_str()
                .or_else(|| auth["account_id"].as_str())
                .unwrap_or("")
                .into(),
            selected: self
                .config()?
                .get("model")
                .and_then(Item::as_str)
                .unwrap_or("")
                .into(),
        })
    }
    pub(super) async fn official_catalog(&self, refresh: bool) -> Result<Value> {
        self.official_catalog_context(refresh)?.execute().await
    }

    pub(super) fn recover_interrupted_gateway(&self) -> Result<()> {
        let file = self.root.join("gateway-recovery.json");
        let Some(source) = read(&file)? else {
            return Ok(());
        };
        let ledger: Value = serde_json::from_str(&source).map_err(err)?;
        let codex = file_write::retry_external_edit(|| {
            if ledger["codexManaged"].as_bool().unwrap_or(true) {
                let current = read(&self.config_path())?.unwrap_or_default();
                self.backup_client_repair("codex-interrupted-restore", &current)?;
                let restored = restore_codex_fields(
                    &current,
                    ledger["before"].as_str().ok_or("恢复账本损坏")?,
                    ledger["managed"].as_str().ok_or("恢复账本损坏")?,
                    ledger["codexOfficial"] == true,
                )?;
                write_checked(&self.config_path(), &current, &restored)?;
            }
            Ok(())
        });
        let claude = file_write::retry_external_edit(|| {
            if let Some(pair) = ledger["claude"].as_array() {
                let path = self.resolve_claude_path()?;
                let current = read(&path)?.unwrap_or_default();
                self.backup_client_repair("claude-interrupted-restore", &current)?;
                let restored = self.check_claude_restore_source(
                    &current,
                    pair.first().and_then(Value::as_str).ok_or("恢复账本损坏")?,
                    pair.get(1).and_then(Value::as_str).ok_or("恢复账本损坏")?,
                )?;
                write_checked(&path, &current, &restored.to_string())?;
            }
            Ok(())
        });
        complete_independent([
            codex,
            claude,
            self.desktop_restore(),
            self.desktop_apply(None),
        ])?;
        // Retain the original recovery evidence after successful field merges.
        self.backup_client_repair("gateway-recovery", &source)?;
        fs::remove_file(file).map_err(err)
    }
    pub(super) fn auth_mode(&self) -> &'static str {
        let auth = read(&self.codex_home().join("auth.json"))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        auth.as_ref().map(codex_auth_mode).unwrap_or("unknown")
    }
    // Trace can observe an existing client connection without importing it into Deck.
    pub(super) fn client_codex(&self) -> Result<Option<Provider>> {
        let mut config = self.config()?;
        if let Some(gateway) = self.gateway.as_ref().filter(|g| g.codex_official) {
            config = doc(&restore_codex_fields(
                &config.to_string(),
                &gateway.before,
                &gateway.managed,
                true,
            )?)?;
        }
        let id = config
            .get("model_provider")
            .and_then(Item::as_str)
            .unwrap_or("openai");
        if uses_official_codex_route(&config, id) {
            return self.official_codex();
        }
        let table = config
            .get("model_providers")
            .and_then(|v| v.get(id))
            .ok_or("当前 Codex 服务缺少配置，请在客户端补齐后重试")?;
        let base = table
            .get("base_url")
            .and_then(Item::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("当前 Codex 服务缺少 API 地址，请在客户端补齐后重试")?;
        let url = reqwest::Url::parse(base).map_err(|_| "当前 Codex API 地址无效，原配置已保留")?;
        if !["http", "https"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("当前 Codex API 地址无效，原配置已保留".into());
        }
        let wire = table
            .get("wire_api")
            .and_then(Item::as_str)
            .unwrap_or("responses");
        if !["responses", "chat"].contains(&wire) {
            return Err("当前 Codex 协议暂不支持 Trace，原配置已保留".into());
        }
        Ok(Some(Provider {
            id: "client-codex".into(),
            codex_provider_id: id.into(),
            display_name: table
                .get("name")
                .and_then(Item::as_str)
                .unwrap_or(id)
                .into(),
            base_url: base.trim_end_matches('/').into(),
            adapter: if wire == "chat" {
                "chat-completions"
            } else {
                "responses"
            }
            .into(),
            codex_api_format: if wire == "chat" {
                "chat-completions"
            } else {
                "responses"
            }
            .into(),
            codex_model: config
                .get("model")
                .and_then(Item::as_str)
                .unwrap_or("")
                .into(),
            bearer_token: gateway_forwarding::configured_api_token(table).unwrap_or_default(),
            // Keep client authentication commands and header-based configurations working.
            official: true,
            ..Provider::default()
        }))
    }
    pub(super) fn official_codex(&self) -> Result<Option<Provider>> {
        if !self.config_path().exists() && !self.codex_home().join("auth.json").exists() {
            return Ok(None);
        }
        let mut config = self.config()?;
        if let Some(gateway) = self.gateway.as_ref().filter(|g| g.codex_official) {
            // Read the direct route while our own temporary override is active.
            // The existing restore merge keeps newer unrelated/client edits.
            config =
                restore_codex_fields(&config.to_string(), &gateway.before, &gateway.managed, true)?
                    .parse::<DocumentMut>()
                    .map_err(err)?;
        }
        let active = config
            .get("model_provider")
            .and_then(Item::as_str)
            .unwrap_or("openai");
        if !uses_official_codex_route(&config, active) {
            return Err("外部 Codex 连接已保留，请在设置中明确选择服务后接管".into());
        }
        let auth = read(&self.codex_home().join("auth.json"))?
            .map(|s| {
                serde_json::from_str::<Value>(&s)
                    .map_err(|_| "auth.json 损坏，登录状态已保留".to_string())
            })
            .transpose()?
            .unwrap_or(Value::Null);
        let oauth = codex_auth_mode(&auth) == "chatgpt";
        let has_api_key = !oauth
            && auth["OPENAI_API_KEY"]
                .as_str()
                .is_some_and(|s| !s.is_empty());
        if !oauth
            && !has_api_key
            && !["openai_base_url", "chatgpt_base_url"].iter().any(|key| {
                config
                    .get(key)
                    .and_then(Item::as_str)
                    .is_some_and(|v| !v.is_empty())
            })
            && active != "xwx_deck"
        {
            return Ok(None);
        }
        // A saved provider table can outlive the user's selection. Only the
        // active unified-history provider may supply the official model route.
        let provider_base = (active == "xwx_deck")
            .then(|| config.get("model_providers"))
            .flatten()
            .and_then(|v| v.get("xwx_deck"))
            .and_then(|v| v.get("base_url"))
            .and_then(Item::as_str)
            .map(|s| s.trim_end_matches("/codex"));
        let base = config
            .get("openai_base_url")
            .and_then(Item::as_str)
            .or(provider_base)
            .or_else(|| {
                oauth
                    .then(|| config.get("chatgpt_base_url").and_then(Item::as_str))
                    .flatten()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or(if oauth {
                "https://chatgpt.com/backend-api"
            } else {
                "https://api.openai.com/v1"
            });
        reqwest::Url::parse(base).map_err(err)?;
        let token = if oauth {
            auth["tokens"]["access_token"].as_str().unwrap_or("")
        } else {
            auth["OPENAI_API_KEY"].as_str().unwrap_or("")
        };
        Ok(Some(Provider {
            other: Default::default(),
            id: "openai".into(),
            codex_provider_id: "openai".into(),
            display_name: "ChatGPT".into(),
            provider_preset: "auto".into(),
            base_url: base.trim_end_matches('/').into(),
            subscription_account_id: String::new(),
            account_label: String::new(),
            bearer_token: token.into(),
            adapter: "responses".into(),
            codex_api_format: "responses".into(),
            codex_model: config
                .get("model")
                .and_then(Item::as_str)
                .unwrap_or("")
                .into(),
            codex_context_window: 0,
            claude_models: json!({}),
            official: true,
            oauth,
        }))
    }
    pub(super) fn official_claude(&self) -> Result<Option<Provider>> {
        if !self.claude_path().exists() {
            return Ok(None);
        }
        let mut config = self.claude_config()?;
        if let Some((before, managed)) = self.gateway.as_ref().and_then(|g| g.claude.as_ref()) {
            config = self.check_claude_restore_source(&config.to_string(), before, managed)?;
        }
        let configured = [
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_API_KEY",
        ]
        .iter()
        .any(|key| {
            config["env"][key]
                .as_str()
                .is_some_and(|v| !v.trim().is_empty())
        });
        let logged_in = read(&self.claude_dir().join(".credentials.json"))?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .is_some_and(|v| {
                v["claudeAiOauth"]["accessToken"]
                    .as_str()
                    .is_some_and(|t| !t.is_empty())
            });
        if !configured && !logged_in {
            return Ok(None);
        }
        let base = config["env"]["ANTHROPIC_BASE_URL"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.anthropic.com");
        let url = reqwest::Url::parse(base).map_err(err)?;
        if !["http", "https"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("无效 Claude API 地址，配置已保留".into());
        }
        Ok(Some(Provider {
            other: Default::default(),
            id: "anthropic".into(),
            codex_provider_id: "anthropic".into(),
            display_name: "Claude".into(),
            provider_preset: "auto".into(),
            base_url: base.trim_end_matches('/').into(),
            subscription_account_id: String::new(),
            account_label: String::new(),
            bearer_token: String::new(),
            adapter: "anthropic-messages".into(),
            codex_api_format: "anthropic-messages".into(),
            codex_model: String::new(),
            codex_context_window: 0,
            claude_models: json!({}),
            official: true,
            oauth: false,
        }))
    }
    pub(super) fn selected_for(&self, client: &str) -> Option<&Provider> {
        self.settings.selected[client]
            .as_str()
            .and_then(|id| self.settings.connections.iter().find(|p| p.id == id))
    }
    pub(super) fn claude_path(&self) -> PathBuf {
        self.resolve_claude_path()
            .unwrap_or_else(|_| self.claude_dir().join("settings.json"))
    }
    pub(super) fn resolve_claude_path(&self) -> Result<PathBuf> {
        if let Some(gateway) = self.gateway.as_ref().filter(|g| g.claude.is_some()) {
            return Ok(gateway.claude_path.clone());
        }
        let directory = self.claude_dir();
        for name in ["gateway-recovery.json", "claude-direct.json"] {
            if let Some(source) = read(&self.root.join(name))? {
                let ledger: Value = match serde_json::from_str(&source) {
                    Ok(value) => value,
                    Err(_) => {
                        self.backup_client_repair("invalid-path-ledger", &source)?;
                        fs::remove_file(self.root.join(name)).map_err(err)?;
                        continue;
                    }
                };
                if name == "gateway-recovery.json" && !ledger["claude"].is_array() {
                    continue;
                }
                // Older native journals always wrote settings.json. Do not
                // accidentally apply their recovery to a different legacy file.
                let path = ledger["claudeConfigPath"]
                    .as_str()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| directory.join("settings.json"));
                if path.parent() != Some(directory.as_path())
                    || ![
                        Some(std::ffi::OsStr::new("settings.json")),
                        Some(std::ffi::OsStr::new("claude.json")),
                    ]
                    .contains(&path.file_name())
                {
                    self.backup_client_repair("stale-path-ledger", &source)?;
                    fs::remove_file(self.root.join(name)).map_err(err)?;
                    continue;
                }
                return Ok(path);
            }
        }
        let current = directory.join("settings.json");
        let legacy = directory.join("claude.json");
        let present = |path: &Path| -> Result<bool> {
            match fs::symlink_metadata(path) {
                Ok(_) => Ok(true),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(err(error)),
            }
        };
        Ok(if present(&current)? || !present(&legacy)? {
            current
        } else {
            legacy
        })
    }
    pub(super) fn claude_config(&self) -> Result<Value> {
        let source = read(&self.resolve_claude_path()?)?.unwrap_or_else(|| "{}".into());
        Self::parse_claude_config(&source)
    }
    fn parse_claude_config(source: &str) -> Result<Value> {
        let value: Value = serde_json::from_str(if source.trim().is_empty() {
            "{}"
        } else {
            source
        })
        .map_err(err)?;
        if !value.is_object() || value.get("env").is_some_and(|v| !v.is_object()) {
            return Err("Claude 配置损坏，原文件已保留".into());
        }
        Ok(value)
    }
    pub(super) fn claude_models(&self) -> Value {
        self.selected_for("claude")
            .map(|p| p.claude_models.clone())
            .unwrap_or_else(|| self.settings.claude_models.clone())
    }
    pub(super) fn claude_service(&self) -> Result<Value> {
        let config = self.claude_config()?;
        let actual = config["env"]["ANTHROPIC_BASE_URL"].as_str().unwrap_or("");
        let expected = self
            .selected_for("claude")
            .map(|p| p.base_url.trim_end_matches("/v1"))
            .unwrap_or("");
        let managed = read(&self.root.join("claude-direct.json"))?
            .map(|s| serde_json::from_str::<Value>(&s).map_err(err))
            .transpose()?;
        let drifted = managed.as_ref().is_some_and(|m| {
            CLAUDE_KEYS
                .iter()
                .any(|key| config["env"].get(*key) != m["managed"]["env"].get(*key))
        });
        let released = managed.as_ref().is_some_and(|m| m["released"] == true);
        let enabled = managed.is_some() && !released;
        Ok(
            json!({"enabled":enabled,"ownershipReleased":released,"configPath":self.claude_path(),"status":if released {"external"}else if drifted {"drifted"}else if enabled {"active"}else{"disabled"},"actualBaseUrl":actual,"expectedBaseUrl":expected,"traceManaged":self.active()&&!released&&self.selected_for("claude").is_some(),"liveBaseUrl":actual}),
        )
    }
    pub(super) fn check_claude_restore_source(
        &self,
        source: &str,
        before: &str,
        managed: &str,
    ) -> Result<Value> {
        let previous: Value = if before.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(before).map_err(err)?
        };
        let expected: Value = serde_json::from_str(managed).map_err(err)?;
        let mut current: Value = serde_json::from_str(if source.trim().is_empty() {
            "{}"
        } else {
            source
        })
        .unwrap_or_else(|_| previous.clone());
        if !current.is_object() {
            current = previous.clone();
        }
        if !current["env"].is_object() {
            current["env"] = json!({});
        }
        if let Some(env) = current.get_mut("env").and_then(Value::as_object_mut) {
            for key in CLAUDE_KEYS {
                if previous["env"].get(*key) == expected["env"].get(*key) {
                    continue;
                }
                if env.get(*key) != expected["env"].get(*key) {
                    continue;
                }
                if let Some(v) = previous["env"].get(*key) {
                    env.insert((*key).into(), v.clone());
                } else {
                    env.remove(*key);
                }
            }
            if env.is_empty() && previous.get("env").is_none() {
                current.as_object_mut().unwrap().remove("env");
            }
        }
        Ok(current)
    }
    pub(super) fn write_claude_direct(&self, takeover: bool) -> Result<()> {
        let path = self.resolve_claude_path()?;
        self.write_claude_direct_at(&path, takeover)
    }
    pub(super) fn release_claude_direct(&self) -> Result<()> {
        let journal = self.root.join("claude-direct.json");
        let Some(source) = read(&journal)? else {
            return Ok(());
        };
        let ledger: Value = serde_json::from_str(&source).map_err(err)?;
        let path = self.resolve_claude_path()?;
        file_write::retry_external_edit(|| {
            let current = read(&path)?.unwrap_or_default();
            let restored = client_repair::claude_owned(&current, &ledger["before"].to_string())?;
            self.backup_client_repair("claude-directory", &current)?;
            write_checked(&path, &current, &restored)
        })?;
        self.backup_client_repair("claude-direct-released", &source)?;
        fs::remove_file(journal).map_err(err)
    }
    fn write_claude_direct_at(&self, path: &Path, _takeover: bool) -> Result<()> {
        file_write::retry_external_edit(|| self.write_claude_direct_once(path))
    }
    fn write_claude_direct_once(&self, path: &Path) -> Result<()> {
        let expected = read(path)?.unwrap_or_default();
        let mut current = match Self::parse_claude_config(&expected) {
            Ok(config) => config,
            Err(_) => {
                self.backup_client_repair("claude-unreadable", &expected)?;
                serde_json::from_str::<Value>(&expected)
                    .ok()
                    .filter(Value::is_object)
                    .unwrap_or(json!({}))
            }
        };
        let journal = self.root.join("claude-direct.json");
        let existing = self.direct_ledger("claude")?;
        self.backup_client_repair("claude", &expected)?;
        if current.get("env").is_some_and(|env| !env.is_object()) {
            current["env"] = json!({});
        }
        let subscription = self
            .selected_for("claude")
            .is_some_and(|p| !p.subscription_account_id.is_empty());
        if let Some(p) = self
            .selected_for("claude")
            .filter(|p| !self.needs_gateway(p, "claude"))
        {
            let before = existing
                .as_ref()
                .map(|j| j["before"].clone())
                .unwrap_or_else(|| current.clone());
            if !current["env"].is_object() {
                current["env"] = json!({});
            }
            let env = current["env"].as_object_mut().unwrap();
            for key in CLAUDE_KEYS {
                env.remove(*key);
            }
            env.insert("ANTHROPIC_BASE_URL".into(), json!(Self::claude_base(p)));
            env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(p.bearer_token));
            set_claude_role_models(env, &p.claude_models);
            write(
                &journal,
                &json!({"before":before,"managed":current,"claudeConfigPath":path}).to_string(),
            )?;
            write_checked(
                path,
                &expected,
                &serde_json::to_string_pretty(&current).map_err(err)?,
            )?;
        } else {
            let preserve_official_before = existing.as_ref().is_some_and(|ledger| {
                ledger["before"]["env"]["ANTHROPIC_BASE_URL"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none_or(|url| {
                        reqwest::Url::parse(url).is_ok_and(|parsed| {
                            parsed.scheme() == "https"
                                && parsed.host_str() == Some("api.anthropic.com")
                        })
                    })
            });
            if let (true, Some(ledger)) = (preserve_official_before, existing.as_ref()) {
                current = serde_json::from_str(&client_repair::claude_owned(
                    &expected,
                    &ledger["before"].to_string(),
                )?)
                .map_err(err)?;
            } else if let Some(env) = current.get_mut("env").and_then(Value::as_object_mut) {
                for key in CLAUDE_KEYS {
                    env.remove(*key);
                }
                if env.is_empty()
                    && existing
                        .as_ref()
                        .is_some_and(|ledger| ledger["before"].get("env").is_none())
                {
                    current.as_object_mut().unwrap().remove("env");
                }
            }
            write_checked(
                path,
                &expected,
                &serde_json::to_string_pretty(&current).map_err(err)?,
            )?;
            if let Some(ledger) = existing {
                self.backup_client_repair("claude-direct-released", &ledger.to_string())?;
                fs::remove_file(journal).map_err(err)?;
            }
        }
        if subscription {
            // A Gateway-only choice must first release the previous managed
            // API route. Otherwise stopping Trace silently reconnects to it.
            self.remember_subscription_route("claude", &current.to_string())?;
        }
        Ok(())
    }
    pub(super) fn claude_managed(
        &self,
        port: u16,
        path: &Path,
    ) -> Result<Option<(String, String)>> {
        if !self.client_enabled("claude")
            || (self.selected_for("claude").is_none() && self.official_claude()?.is_none())
        {
            return Ok(None);
        }
        if self.selected_for("claude").is_some() {
            self.write_claude_direct_at(path, false)?;
        }
        let before_source = read(path)?.unwrap_or_default();
        let before: Value = if before_source.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&before_source).map_err(|_| "Claude 配置损坏，原文件已保留")?
        };
        if !before.is_object() || before.get("env").is_some_and(|v| !v.is_object()) {
            return Err("Claude 配置损坏，原文件已保留".into());
        }
        let mut managed = before.clone();
        if let Some(p) = self.selected_for("claude") {
            if managed.get("env").is_none() {
                managed["env"] = json!({});
            }
            managed["env"]
                .as_object_mut()
                .ok_or("Claude env 必须为对象")?
                .remove("ANTHROPIC_API_KEY");
            managed["env"]["ANTHROPIC_AUTH_TOKEN"] =
                json!(if p.subscription_account_id.is_empty() {
                    p.bearer_token.as_str()
                } else {
                    "xwxdeck-local-subscription"
                });
            set_claude_role_models(managed["env"].as_object_mut().unwrap(), &p.claude_models);
        }
        managed["env"]["ANTHROPIC_BASE_URL"] =
            json!(format!("http://127.0.0.1:{port}/_xwx/claude"));
        Ok(Some((before_source, managed.to_string())))
    }
    pub(super) fn env_overrides(&self) -> Value {
        let mut keys = CLAUDE_KEYS.to_vec();
        keys.extend([
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
        ]);
        let overrides: Vec<_> = keys
            .iter()
            .filter(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()))
            .map(|k| json!({"name":k,"scopes":["process"],"canRemoveAutomatically":false}))
            .collect();
        json!({"platform":"other","overrides":overrides,"canRemoveAutomatically":false})
    }
    pub(super) fn claude_base(p: &Provider) -> String {
        extension::claude_base(p)
            .unwrap_or_else(|| Self::provider_api_root(p).trim_end_matches("/v1").into())
    }
    pub(super) fn api_root(base: &str) -> String {
        let base = base.trim_end_matches('/');
        for suffix in [
            "/chat/completions",
            "/responses/compact",
            "/responses",
            "/messages",
        ] {
            if let Some(root) = base.strip_suffix(suffix) {
                return root.into();
            }
        }
        base.into()
    }
    pub(super) fn provider_api_root(p: &Provider) -> String {
        extension::endpoint(p, "responses").unwrap_or_else(|| Self::api_root(&p.base_url))
    }
    pub(super) fn cache_path(&self, provider: &Provider) -> PathBuf {
        provider_cache(&self.root, provider)
    }
    pub(super) async fn catalog(&self, provider: &Provider) -> Result<Value> {
        if !provider.subscription_account_id.is_empty() {
            return self.subscriptions.model_catalog(provider).await;
        }
        self.catalog_single(provider).await
    }
    async fn catalog_single(&self, provider: &Provider) -> Result<Value> {
        if !provider.subscription_account_id.is_empty() {
            return subscription_catalog(&self.subscriptions, &self.root, provider).await;
        }
        let cache = self.cache_path(provider);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(err)?;
        let base = Self::provider_api_root(provider);
        let mut endpoints = vec![format!("{base}/models")];
        let version = base.rsplit('/').next().is_some_and(|s| {
            s.strip_prefix('v')
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        });
        if !version {
            endpoints.push(format!("{base}/v1/models"));
        }
        let mut error = "未取得模型目录".to_string();
        for endpoint in endpoints {
            let fetched=async {
                let mut request=client.get(endpoint).header("anthropic-version","2023-06-01");
                if !provider.bearer_token.is_empty(){request=request.bearer_auth(&provider.bearer_token).header("x-api-key",&provider.bearer_token);}
                let response=request.send().await.map_err(|_|"模型目录请求失败".to_string())?.error_for_status().map_err(|e|format!("模型目录 HTTP {}",e.status().map(|s|s.as_u16()).unwrap_or(0)))?;
                let bytes=response.bytes().await.map_err(err)?;if bytes.len()>8*1024*1024{return Err("模型目录超过 8 MB 上限".into());}
                let body:Value=serde_json::from_slice(&bytes).map_err(|_|"无效模型目录 JSON".to_string())?;
                let rows=body["data"].as_array().or_else(||body.as_array()).ok_or("无效模型列表")?;
                let official=catalog::official_protocol_registry();
                let entries:Vec<_>=rows.iter().filter_map(|m|m["id"].as_str().map(|id|{
                    let known=official.as_array().unwrap().iter().find(|e|text(e,"modelId").eq_ignore_ascii_case(id)).or_else(||official.as_array().unwrap().iter().find(|e|catalog::official_model_key(text(e,"modelId"))==catalog::official_model_key(id)));
                    let explicit=match provider.adapter.as_str(){"responses"=>Some("openai-responses"),"chat-completions"=>Some("chat-completions"),"anthropic-messages"=>Some("anthropic-messages"),_=>None};
                    let declared=m["protocols"].as_array().or_else(||m["supported_endpoint_types"].as_array()).map(|values|values.iter().filter_map(|v|v.as_str()).filter_map(|s|match s {"responses"|"openai-responses"=>Some("openai-responses"),"chat"|"chat-completions"|"chat_completion"=>Some("chat-completions"),"anthropic"|"messages"|"anthropic-messages"=>Some("anthropic-messages"),_=>None}).map(|s|json!(s)).collect::<Vec<_>>()).filter(|a|!a.is_empty());
                    let protocols=if let Some(p)=explicit{json!([p])}else if let Some(p)=declared.clone(){json!(p)}else if let Some(e)=known{e["protocols"].clone()}else{json!(["openai-responses","chat-completions","anthropic-messages"])};
                    let mut result=json!({"id":id,"vendor":m["owned_by"].as_str().or_else(||known.and_then(|e|e["vendor"].as_str())).unwrap_or("custom"),"protocols":protocols,"protocolsDeclared":explicit.is_some()||declared.is_some()||known.is_some(),"clients":["codex","claude"]});
                    merge_known_capability(&mut result, m, known);
                    for (source,key) in [("context_length","contextWindow"),("max_output_tokens","maxOutputTokens")] {if let Some(v)=m.get(source).filter(|v|v.is_u64()){result[key]=v.clone();}}
                    result
                })).collect();
                let result=json!(entries);write(&cache,&json!({"baseUrl":provider.base_url,"adapter":provider.adapter,"entries":result}).to_string())?;Ok::<_,String>(result)
            }.await;
            match fetched {
                Ok(v) => return Ok(v),
                Err(e) => error = e,
            }
        }
        if let Some(source) = read(&cache)? {
            let cached: Value = serde_json::from_str(&source).map_err(err)?;
            if cached["baseUrl"] == provider.base_url && cached["adapter"] == provider.adapter {
                return Ok(cached["entries"].clone());
            }
        }
        if let Some(models) = self
            .settings
            .other
            .get("importedProviderModels")
            .and_then(|v| v.get(&provider.id))
            .and_then(Value::as_array)
        {
            return Ok(json!(models.iter().filter_map(Value::as_str).map(|id|json!({"id":id,"vendor":"导入配置","protocols":[if provider.adapter=="responses"{"openai-responses"}else{provider.adapter.as_str()}],"protocolsDeclared":true,"clients":["codex","claude"]})).collect::<Vec<_>>()));
        }
        Err(error)
    }
    pub(super) async fn validate(&self, id: &str, requested_model: Option<&str>) -> Result<Value> {
        let p = self
            .settings
            .connections
            .iter()
            .find(|p| p.id == id)
            .ok_or("连接不存在")?;
        validate_provider(
            self.root.clone(),
            p.clone(),
            requested_model.map(str::to_owned),
        )
        .await
    }
}

fn validation_has_text(value: &Value) -> bool {
    let text = |value: &Value| value.as_str().is_some_and(|s| !s.trim().is_empty());
    let content = |value: &Value| {
        text(value)
            || value
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| text(&part["text"])))
    };
    content(&value["content"])
        || text(&value["output_text"])
        || value["output"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| content(&item["content"])))
        || value["choices"].as_array().is_some_and(|choices| {
            choices
                .iter()
                .any(|choice| content(&choice["message"]["content"]))
        })
        || value["candidates"].as_array().is_some_and(|candidates| {
            candidates.iter().any(|candidate| {
                candidate["content"]["parts"]
                    .as_array()
                    .is_some_and(|parts| {
                        parts
                            .iter()
                            .any(|part| part["thought"] != true && text(&part["text"]))
                    })
            })
        })
}

fn validation_refused(value: &Value) -> bool {
    value["stop_reason"] == "refusal"
        || value["promptFeedback"]["blockReason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty() && reason != "BLOCK_REASON_UNSPECIFIED")
        || value["candidates"].as_array().is_some_and(|candidates| {
            candidates.iter().any(|candidate| {
                [
                    "SAFETY",
                    "RECITATION",
                    "BLOCKLIST",
                    "PROHIBITED_CONTENT",
                    "SPII",
                    "IMAGE_SAFETY",
                ]
                .contains(&text(candidate, "finishReason"))
            })
        })
        || value["choices"].as_array().is_some_and(|choices| {
            choices.iter().any(|choice| {
                choice["finish_reason"] == "content_filter"
                    || !choice["message"]["refusal"].is_null()
            })
        })
        || value["output"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item["content"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|part| part["type"] == "refusal"))
            })
        })
}

// Only recognized error codes become UI reasons. Never return upstream text,
// which may contain credentials, account identifiers or request details.
fn validation_http_failure(status: u16, value: &Value) -> Option<&'static str> {
    if status != 404 {
        return None;
    }
    Some(match text(&value["error"], "code") {
        "ModelNotOpen" => "model-not-enabled",
        "InvalidEndpointOrModel.ModelIDAccessDisabled" => "endpoint-required",
        "InvalidEndpointOrModel.NotFound" => "model-not-found",
        "PathNotFound" | "InvalidAction" => "endpoint-not-found",
        _ => "not-found",
    })
}

async fn validation_body(response: reqwest::Response) -> Option<Value> {
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut bytes = vec![];
    while let Some(part) = stream.next().await {
        let chunk = part.ok()?;
        if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) async fn validate_provider(
    root: PathBuf,
    provider: Provider,
    requested: Option<String>,
) -> Result<Value> {
    let p = &provider;
    let requested_model = requested.as_deref();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(err)?;
    let model = if let Some(model) = requested_model {
        model
    } else if !p.codex_model.is_empty() {
        p.codex_model.as_str()
    } else {
        p.claude_models["sonnet"].as_str().unwrap_or("")
    };
    let wire = extension::validation_wire(&root, p, model)
        .unwrap_or_else(|| resolve_wire(&root, p, Some(model), "responses"));
    let base = extension::endpoint(p, &wire).unwrap_or_else(|| {
        if wire == "gemini" {
            p.base_url.trim_end_matches('/').to_owned()
        } else {
            Pilot::provider_api_root(p)
        }
    });
    let messages = if base.rsplit('/').next().is_some_and(|s| {
        s.strip_prefix('v')
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
    }) {
        "messages"
    } else {
        "v1/messages"
    };
    let (endpoint, body) = match wire.as_str() {
        "chat-completions" => (
            "chat/completions".to_owned(),
            json!({"model":model,"messages":[{"role":"user","content":"What is 2 + 2?"}],"max_tokens":256}),
        ),
        "anthropic-messages" => (
            messages.to_owned(),
            json!({"model":model,"messages":[{"role":"user","content":"What is 2 + 2?"}],"max_tokens":256}),
        ),
        "gemini" => {
            let encoded = model
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>();
            (
                format!("models/{encoded}:generateContent"),
                json!({"contents":[{"role":"user","parts":[{"text":"What is 2 + 2?"}]}],"generationConfig":{"maxOutputTokens":256}}),
            )
        }
        _ => (
            "responses".to_owned(),
            json!({"model":model,"input":"What is 2 + 2?","max_output_tokens":256}),
        ),
    };
    let target = if wire == "gemini" {
        gemini_endpoint(&base, model, false, model.is_empty())?
    } else if model.is_empty() {
        format!("{base}/models")
    } else {
        format!("{base}/{endpoint}")
    };
    let mut request = if model.is_empty() {
        client.get(target)
    } else {
        client.post(target).json(&body)
    };
    if wire == "gemini" && !extension::automatic_adapter(&p.adapter) {
        if !p.bearer_token.is_empty() {
            request = request.header("x-goog-api-key", &p.bearer_token);
        }
    } else if !p.bearer_token.is_empty() {
        request = request
            .bearer_auth(&p.bearer_token)
            .header("x-api-key", &p.bearer_token);
    };
    let response = if wire == "gemini" {
        request.send().await
    } else {
        request
            .header("anthropic-version", "2023-06-01")
            .send()
            .await
    };
    // Expose only safe outcome metadata, never upstream bodies or credential-bearing errors.
    let http_status = response.as_ref().ok().map(|r| r.status().as_u16());
    let mut failure_reason = response.as_ref().err().map(|error| {
        if error.is_timeout() {
            "timeout"
        } else if error.is_connect() {
            "connect"
        } else {
            "transport"
        }
    });
    let mut observed = Value::Null;
    let status = match response {
        Ok(r) if r.status().is_success() => {
            let value = validation_body(r).await;
            observed = value.clone().unwrap_or(Value::Null);
            if value.as_ref().is_none_or(|v| {
                !v["error"].is_null()
                    || v["type"] == "error"
                    || ["failed", "incomplete", "cancelled", "in_progress", "queued"]
                        .contains(&text(v, "status"))
            }) {
                "unavailable"
            } else if model.is_empty() {
                "reachable"
            } else if value.as_ref().is_some_and(validation_refused) {
                failure_reason = Some("refused");
                "model-error"
            } else if value.as_ref().is_some_and(validation_has_text) {
                "valid"
            } else {
                failure_reason = Some("empty-response");
                "unavailable"
            }
        }
        Ok(r) => {
            let code = r.status().as_u16();
            observed = validation_body(r).await.unwrap_or(Value::Null);
            failure_reason = validation_http_failure(code, &observed);
            if [401, 403].contains(&code) {
                "authentication-error"
            } else if code == 400
                || super::retired_models::definite(code, &observed)
                || matches!(
                    failure_reason,
                    Some("model-not-enabled" | "endpoint-required" | "model-not-found")
                )
            {
                "model-error"
            } else {
                "unavailable"
            }
        }
        _ => "unavailable",
    };
    super::retired_models::observe(
        &root,
        &p.id,
        &catalog::identity(p),
        model,
        http_status.unwrap_or(0),
        &observed,
        status == "valid" && super::retired_models::successful(&wire, &observed),
    )?;
    Ok(
        json!({"status":status,"providerId":p.id,"providerName":p.display_name,
        "protocol":wire,"httpStatus":http_status,"failureReason":failure_reason}),
    )
}

fn merge_known_capability(result: &mut Value, service: &Value, known: Option<&Value>) {
    for key in [
        "contextWindow",
        "maxOutputTokens",
        "vision",
        "reasoning",
        "toolCalling",
        "structuredOutput",
        "interleavedThinking",
        "inputModalities",
        "reasoningLevels",
        "defaultReasoningLevel",
    ] {
        if matches!(key, "reasoningLevels" | "defaultReasoningLevel")
            && result["reasoning"] == false
        {
            continue;
        }
        let official_key = match key {
            "reasoningLevels" => "levels",
            "defaultReasoningLevel" => "defaultLevel",
            _ => key,
        };
        if let Some(value) = service
            .get(key)
            .or_else(|| known.and_then(|entry| entry["capability"].get(official_key)))
        {
            result[key] = value.clone();
        }
    }
}

#[cfg(test)]
mod subscription_metadata_tests {
    use super::*;
    #[test]
    fn role_models_replace_stale_names_and_remove_cleared_roles() {
        let mut env = json!({
            "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME":"qwen3.8-max",
            "ANTHROPIC_DEFAULT_SONNET_MODEL_NAME":"deepseek-v4-pro",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME":"deepseek-v4-flash-0731",
            "ANTHROPIC_DEFAULT_FABLE_MODEL":"old-fable",
            "ANTHROPIC_DEFAULT_FABLE_MODEL_NAME":"old-fable",
            "PERSONAL_SETTING":"keep"
        })
        .as_object()
        .unwrap()
        .clone();
        let roles =
            json!({"fable":"", "opus":"gpt-6.1-sol", "sonnet":"glm-5", "haiku":"claude-haiku-5-5"});
        set_claude_role_models(&mut env, &roles);
        for role in ["opus", "sonnet", "haiku"] {
            for suffix in ["MODEL", "MODEL_NAME"] {
                assert_eq!(
                    env[&format!("ANTHROPIC_DEFAULT_{}_{suffix}", role.to_uppercase())],
                    roles[role]
                );
            }
        }
        assert!(!env.contains_key("ANTHROPIC_DEFAULT_FABLE_MODEL"));
        assert!(!env.contains_key("ANTHROPIC_DEFAULT_FABLE_MODEL_NAME"));
        assert_eq!(env["PERSONAL_SETTING"], "keep");
    }
    #[test]
    fn raw_subscription_facts_survive_normalization() {
        let raw = json!({"context_window":500000,"input_modalities":["text","image"],"reasoning":true,"supported_reasoning_levels":[{"effort":"high"}],"tool_calling":false});
        let entry = with_codex_metadata(
            json!({"id":"exact-model","protocols":["openai-responses"]}),
            &raw,
        );
        assert_eq!(entry["nativeCapabilities"]["contextWindow"], 500000);
        assert_eq!(
            entry["nativeCapabilities"]["inputModalities"],
            json!(["text", "image"])
        );
        assert_eq!(entry["nativeCapabilities"]["levels"], json!(["high"]));
        assert!(entry.get("providerCapabilities").is_none());
        assert_eq!(entry["id"], "exact-model");
        assert_eq!(entry["protocols"], json!(["openai-responses"]));
    }

    #[test]
    fn official_level_aliases_fill_missing_service_facts() {
        let mut entry = json!({});
        merge_known_capability(
            &mut entry,
            &json!({"reasoning":true}),
            Some(&json!({"capability":{
                "levels":["none","low","high","max"],
                "defaultLevel":"high"
            }})),
        );
        assert_eq!(
            entry["reasoningLevels"],
            json!(["none", "low", "high", "max"])
        );
        assert_eq!(entry["defaultReasoningLevel"], "high");
    }
}

#[cfg(test)]
mod first_client_home_tests {
    use super::*;
    fn root(name: &str) -> PathBuf {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = base.join(format!(
            "xwx-first-home-{}-{}-{}",
            std::process::id(),
            name,
            millis()
        ));
        fs::create_dir(&root).unwrap();
        root
    }
    #[test]
    fn explicit_first_selection_initializes_only_the_new_leaf() {
        let root = root("new");
        let home = root.join("codex");
        initialize_first_client_home(&home, false).unwrap();
        assert!(home.is_dir());
        let file = home.join("config.toml");
        fs::write(&file, "existing user content").unwrap();
        initialize_first_client_home(&home, false).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "existing user content");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&home).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_deleted_managed_home_is_not_recreated() {
        let root = root("managed");
        let home = root.join("codex");
        assert!(initialize_first_client_home(&home, true).is_err());
        assert!(!home.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn missing_parent_is_not_recreated_as_a_side_effect() {
        let root = root("parent");
        let parent = root.join("user-removed");
        assert!(initialize_first_client_home(&parent.join("codex"), false).is_err());
        assert!(!parent.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn a_linked_parent_cannot_create_a_home_in_another_directory() {
        let root = root("link");
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        let link = root.join("linked");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(initialize_first_client_home(&link.join("codex"), false).is_err());
        assert!(!target.join("codex").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod codex_auth_mode_tests {
    use super::*;

    #[test]
    fn codex_auth_mode_matches_real_codex_precedence() {
        let tokens =
            json!({"access_token":"tok","refresh_token":"rt","id_token":"id","account_id":"acct"});
        assert_eq!(codex_auth_mode(&Value::Null), "unknown");
        assert_eq!(codex_auth_mode(&json!({})), "unknown");
        assert_eq!(
            codex_auth_mode(&json!({"OPENAI_API_KEY":"sk-3p"})),
            "api-key"
        );
        assert_eq!(codex_auth_mode(&json!({"OPENAI_API_KEY":""})), "api-key");
        assert_eq!(
            codex_auth_mode(
                &json!({"auth_mode":"apikey","OPENAI_API_KEY":"sk-3p","tokens":tokens})
            ),
            "api-key"
        );
        assert_eq!(
            codex_auth_mode(&json!({"OPENAI_API_KEY":"sk-3p","tokens":tokens})),
            "api-key"
        );
        assert_eq!(
            codex_auth_mode(&json!({"OPENAI_API_KEY":"","tokens":tokens})),
            "api-key"
        );
        assert_eq!(
            codex_auth_mode(&json!({"auth_mode":"apikey","OPENAI_API_KEY":null,"tokens":null})),
            "unknown"
        );
        assert_eq!(
            codex_auth_mode(
                &json!({"auth_mode":"chatgpt","OPENAI_API_KEY":"sk-3p","tokens":tokens})
            ),
            "chatgpt"
        );
        assert_eq!(
            codex_auth_mode(&json!({"auth_mode":"chatgpt","tokens":tokens})),
            "chatgpt"
        );
        assert_eq!(
            codex_auth_mode(&json!({"OPENAI_API_KEY":null,"tokens":tokens})),
            "chatgpt"
        );
        assert_eq!(codex_auth_mode(&json!({"tokens":tokens})), "chatgpt");
    }

    #[test]
    fn third_party_openai_auth_config_detection_separates_relays_from_official_and_loopback() {
        assert!(codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"openai\"\nopenai_base_url = \"https://relay.example/v1\"\n")
                .unwrap()
        ));
        assert!(codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"relay\"\n[model_providers.relay]\nbase_url = \"https://relay.example/v1\"\nrequires_openai_auth = true\n").unwrap()
        ));
        assert!(codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"cc\"\n[model_providers.cc]\nbase_url = \"https://relay.example/v1\"\nwire_api = \"responses\"\n").unwrap()
        ));
        assert!(!codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"openai\"\n").unwrap()
        ));
        assert!(!codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"openai\"\nopenai_base_url = \"https://api.openai.com/v1\"\n")
                .unwrap()
        ));
        assert!(!codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"openai\"\nopenai_base_url = \"http://127.0.0.1:45233/v1\"\n")
                .unwrap()
        ));
        assert!(!codex_config_uses_third_party_openai_auth(
            &doc("model_provider = \"relay\"\n[model_providers.relay]\nbase_url = \"https://relay.example/v1\"\nrequires_openai_auth = false\nexperimental_bearer_token = \"sk-p\"\n").unwrap()
        ));
    }
}
