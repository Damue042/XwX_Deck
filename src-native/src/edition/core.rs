use super::*;
#[path = "tools/config_sync.rs"]
pub(crate) mod config_sync;
#[path = "tools/excel.rs"]
pub(crate) mod excel;
pub(super) struct State {
    sync: config_sync::Sync,
    excel: excel::Excel,
}
impl State {
    pub(super) fn new(root: &Path, isolated: bool) -> Self {
        Self {
            sync: config_sync::Sync::new(root.into(), isolated),
            excel: excel::Excel::new(root.into(), isolated),
        }
    }
    pub(super) fn reset_keep(&self, root: &Path) -> Result<Vec<PathBuf>> {
        let mut keep = vec![];
        let sync = self.sync.read_config()?;
        for profile in sync["profiles"].as_array().into_iter().flatten() {
            for item in profile["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(std::iter::once(&profile["target"]))
            {
                if let Some(path) = item
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.starts_with(root))
                {
                    if path == root {
                        keep.extend([".claude", ".codex", ".agents"].map(|n| root.join(n)))
                    } else {
                        keep.push(path)
                    }
                }
            }
        }
        Ok(keep)
    }
}
impl Pilot {
    pub fn excel_context(&self, input: &Value) -> (excel::Excel, Option<Provider>) {
        let selected = input
            .get("providerId")
            .unwrap_or(&self.settings.selected["excel"]);
        (
            self.extension.excel.clone(),
            self.settings
                .connections
                .iter()
                .find(|p| selected.as_str() == Some(p.id.as_str()))
                .cloned(),
        )
    }
    pub fn feishu_vlm_context(
        &self,
        input: &Value,
        model: &str,
    ) -> Option<crate::edition::feishu::VlmTarget> {
        let (_, provider) = self.excel_context(input);
        let p = provider?;
        let protocols = vision_protocols(&self.root, &p, model);
        Some(crate::edition::feishu::VlmTarget {
            adapter: p.adapter,
            base_url: p.base_url,
            bearer_token: p.bearer_token,
            is_subscription: !p.subscription_account_id.is_empty(),
            protocols,
        })
    }
    pub fn sync_context(&self) -> config_sync::Sync {
        self.extension
            .sync
            .with_diagnostics(self.app_diagnostics.clone())
    }
    pub fn is_isolated(&self) -> bool {
        self.isolated
    }
    pub fn host_model_clients(&self) -> Vec<String> {
        self.model_clients()
    }
    pub fn host_codex_candidate_diagnostics(&self) -> Vec<Value> {
        self.subscriptions.official_candidate_diagnostics()
    }
}
pub(super) async fn call(pilot: &mut Pilot, method: &str, args: &[Value]) -> Result<Value> {
    let input = args.first().cloned().unwrap_or(Value::Null);
    match method {
        "convertExcelFiles" => {
            let (excel, provider) = pilot.excel_context(&input);
            excel.run(input, provider, Arc::new(|_| {})).await
        }
        "cancelExcelConversion" => {
            pilot
                .extension
                .excel
                .cancel(input.as_str().ok_or("无效转换任务")?)?;
            Ok(Value::Null)
        }
        "readExcelOutput" => pilot.extension.excel.read_output(&input),
        "openExcelOutput" => Ok(json!(pilot.extension.excel.output_path(&input)?)),
        "discoverConfigSyncWorkspace" => pilot.sync_context().discover_workspace(&input),
        "getSyncConfig" => {
            let sync = pilot.sync_context();
            sync.read_config().map(|config| sync.with_defaults(config))
        }
        "getConfigSyncProgress" => Ok(pilot.sync_context().progress()),
        "saveSyncConfig" => pilot.sync_context().save(input).await,
        "previewConfigSync" => pilot.sync_context().preview(input).await,
        "previewConfigSyncDiff" => pilot.sync_context().preview_diff_async(input).await,
        "runConfigSync" => pilot.sync_context().run(input).await,
        _ => Err(format!("不支持的操作：{method}")),
    }
}
pub(super) fn migrate(_root: &Path, value: &mut Value) -> Result<()> {
    if let Some(connections) = value["connections"].as_array_mut() {
        for p in connections {
            if p["codexProviderId"].as_str().is_none_or(str::is_empty) {
                p["codexProviderId"] = p["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(|id| json!(id))
                    .unwrap_or(json!("xwx_deck"));
            }
        }
    }
    Ok(())
}
pub(super) fn fresh_settings() -> Settings {
    Settings::default()
}
pub(super) fn automatic_adapter(_adapter: &str) -> bool {
    false
}
pub(super) fn adapter_supported(_adapter: &str) -> bool {
    false
}
pub(super) fn default_protocol(_adapter: &str) -> &str {
    "responses"
}
pub(super) fn disable_response_builtins(_p: &Provider, _wire: &str) -> bool {
    false
}
pub(super) fn endpoint(_p: &Provider, _wire: &str) -> Option<String> {
    None
}
pub(super) fn claude_base(_p: &Provider) -> Option<String> {
    None
}
pub(super) fn validation_wire(_root: &Path, _p: &Provider, _model: &str) -> Option<String> {
    None
}
pub(super) fn cached_catalog(_root: &Path, _p: &Provider) -> Result<Option<Value>> {
    Ok(None)
}
pub(super) fn catalog_endpoints(
    _p: &Provider,
) -> Option<Vec<(&'static str, String, &'static str)>> {
    None
}
pub(super) fn catalog_clients(_kind: &str) -> Value {
    json!(["codex", "claude", "excel"])
}
pub(super) fn optional_catalog_error(_p: &Provider, _error: &str) -> bool {
    false
}
pub(super) fn model_cache_paths(_root: &Path) -> Vec<PathBuf> {
    vec![]
}

pub(super) fn legacy_direct_base(definition: &Value) -> Option<String> {
    let _ = definition;
    None
}

pub(super) fn codex_snapshot(value: Value) -> Value {
    value
}
pub(super) fn defer_storage_migration(
    _root: &std::path::Path,
) -> std::result::Result<bool, String> {
    Ok(false)
}
pub(super) fn legacy_bulk_trace_root(_root: &std::path::Path) -> Option<std::path::PathBuf> {
    None
}

pub(in crate::core) fn legacy_import_connections(_config: &Value) -> Option<Vec<Value>> {
    None
}
pub(in crate::core) fn recognizes_legacy_import(_config: &Value) -> bool {
    false
}
pub(in crate::core) fn normalize_provider(_provider: &mut Provider) {}
pub(in crate::core) fn normalize_settings(_settings: &mut Settings) {}

pub(in crate::core) fn vision_protocols(root: &Path, p: &Provider, model: &str) -> Vec<String> {
    let file = root.join(format!(
        "provider-{}-models.json",
        &storage::digest(p.id.as_bytes())[..24]
    ));
    let cache = read(&file)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    let entry = if cache["connectionId"] == catalog::identity(p) {
        cache["entries"]
            .as_array()
            .and_then(|a| a.iter().find(|e| text(e, "id") == model))
    } else {
        None
    };
    if ["responses", "chat-completions", "anthropic-messages"].contains(&p.adapter.as_str()) {
        return vec![if p.adapter == "responses" {
            "openai-responses".into()
        } else {
            p.adapter.clone()
        }];
    }
    if let Some(e) = entry.filter(|e| e["protocolsDeclared"] == true) {
        let protocols = e["protocols"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !protocols.is_empty() {
            return protocols;
        }
    }
    let mut protocols = vec![
        if p.codex_api_format.is_empty() || p.codex_api_format == "responses" {
            "openai-responses".into()
        } else {
            p.codex_api_format.clone()
        },
    ];
    for protocol in ["chat-completions", "openai-responses"] {
        if !protocols.iter().any(|p| p == protocol) {
            protocols.push(protocol.into());
        }
    }
    protocols
}
