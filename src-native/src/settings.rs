//! Settings schema and optimistic writes share one source snapshot.
use super::*;
pub(super) type IntentSnapshot = (Option<String>, Value);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provider {
    pub(super) id: String,
    pub(super) codex_provider_id: String,
    pub(super) display_name: String,
    pub(super) provider_preset: String,
    pub(super) base_url: String,
    pub(super) bearer_token: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) subscription_account_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) account_label: String,
    #[serde(flatten)]
    pub(super) other: serde_json::Map<String, Value>,
    pub(super) adapter: String,
    pub(super) codex_api_format: String,
    pub(super) codex_model: String,
    pub(super) codex_context_window: u64,
    pub(super) claude_models: Value,
    #[serde(skip)]
    pub(super) official: bool,
    #[serde(skip)]
    pub(super) oauth: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Settings {
    pub(super) theme: String,
    pub(super) language: Option<String>,
    pub(super) connections: Vec<Provider>,
    pub(super) selected: Value,
    #[serde(rename = "traceWarningGB", alias = "traceWarningGb")]
    pub(super) trace_warning_gb: f64,
    pub(super) trace_auto_cleanup: bool,
    pub(super) trace_appearance: Value,
    pub(super) claude_models: Value,
    pub(super) client_enabled: Value,
    pub(super) trace_root: String,
    pub(super) log_root: String,
    pub(super) claude_config_dir: String,
    pub(super) codex_enhancements: Value,
    pub(super) codex_models: Value,
    pub(super) claude_desktop: Value,
    pub(super) startup_enabled: bool,
    pub(super) automatic_updates: bool,
    #[serde(flatten)]
    pub(super) other: serde_json::Map<String, Value>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            claude_models: json!({"fable":"","opus":"","sonnet":"","haiku":""}),
            client_enabled: json!({}),
            theme: "day".into(),
            language: None,
            connections: vec![],
            selected: json!({"codex":null,"claude":null}),
            trace_warning_gb: 1.0,
            trace_auto_cleanup: true,
            trace_appearance: json!({"skin":"classic","showThroughput":false,"customImageFile":"","customImageFit":"cover","customImageOverlay":42}),
            trace_root: String::new(),
            log_root: String::new(),
            claude_config_dir: String::new(),
            codex_enhancements: json!({"preserveOfficialLogin":true,"unifySessionHistory":false,"pendingHistoryRestore":false}),
            codex_models: json!({"official":"","officialContextWindow":0}),
            claude_desktop: json!({"syncEnabled":false}),
            startup_enabled: false,
            automatic_updates: true,
            other: serde_json::Map::new(),
        }
    }
}
impl Settings {
    pub(super) fn trace_usage_only(&self) -> bool {
        self.trace_warning_gb == 0.0
            || self.other.get("traceUsageOnly").and_then(Value::as_bool) == Some(true)
    }
    pub(super) fn trace_detail_limit_gb(&self) -> f64 {
        if self.trace_warning_gb > 0.0 {
            return self.trace_warning_gb;
        }
        self.other
            .get("traceDetailLimitGB")
            .and_then(Value::as_f64)
            .filter(|limit| limit.is_finite() && *limit > 0.0)
            .unwrap_or(1.0)
    }

    pub(super) fn fresh() -> Self {
        extension::fresh_settings()
    }
}
impl Pilot {
    pub(super) fn settings_document(settings: &Settings) -> Result<String> {
        let mut value = serde_json::to_value(settings).map_err(err)?;
        if value.get("providers").is_some() {
            let mut retained = settings
                .other
                .get("rememberedProviderIds")
                .cloned()
                .unwrap_or(settings.selected.clone());
            for client in crate::edition::config::PROVIDER_CLIENTS {
                if !settings.selected[client].is_null() {
                    retained[client] = settings.selected[client].clone();
                }
            }
            // Old registries may contain fields from a newer/other client.
            // Preserve them while updating only the fields owned by Deck.
            if !value["providers"].is_object() {
                value["providers"] = json!({});
            }
            value["providers"]["version"] = json!(1);
            value["providers"]["identityVersion"] = json!(2);
            value["providers"]["connections"] = json!(settings.connections);
            value["providers"]["selected"] = retained;
        }
        serde_json::to_string_pretty(&value).map_err(err)
    }
    pub(super) fn check_settings_source(&self) -> Result<()> {
        if let Some(ref error) = self.settings_problem {
            return Err(error.clone());
        }
        if let Some(source) = read(&self.root.join("settings.json"))? {
            let value: Value = serde_json::from_str(&source).map_err(err)?;
            if !value.is_object() {
                return Err("设置不是对象，原文件已保留".into());
            }
        }
        Ok(())
    }
    pub(super) fn persist(&self) -> Result<()> {
        let desired: Value =
            serde_json::from_str(&Self::settings_document(&self.settings)?).map_err(err)?;
        let mut baseline = self.settings_intent_snapshot.lock().map_err(err)?;
        let path = self.root.join("settings.json");
        let source = file_write::retry_external_edit(|| {
            let source = read(&path)?.unwrap_or_default();
            let mut latest = if source.is_empty() {
                desired.clone()
            } else {
                match serde_json::from_str::<Value>(&source) {
                    Ok(value) if value.is_object() => value,
                    _ => {
                        self.backup_client_repair("settings-unreadable", &source)?;
                        desired.clone()
                    }
                }
            };
            merge_intent(&baseline, &desired, &mut latest);
            let next = serde_json::to_string_pretty(&latest).map_err(err)?;
            write_checked(&path, &source, &next)?;
            Ok(next)
        })?;
        *self.settings_source.lock().map_err(err)? = Some(source);
        *baseline = desired;
        Ok(())
    }
    pub(super) fn preflight_settings_write(
        &self,
        method: &str,
        input: &Value,
    ) -> Result<Option<IntentSnapshot>> {
        if !matches!(
            method,
            "switchClientProvider"
                | "setModelService"
                | "repairClientProviderSwitch"
                | "updateCodexConfig"
                | "updateClaudeModels"
                | "updateProviderClientModel"
                | "saveProvider"
                | "updateCodexEnhancements"
                | "updateClaudeDesktopSync"
                | "setClientRoute"
                | "toggleClient"
                | "setTraceStoragePolicy"
                | "updateTraceDirectories"
                | "setTraceAppearance"
                | "toggleTracing"
                | "setTheme"
                | "setLanguage"
                | "setAutomaticUpdates"
                | "setStartupEnabled"
                | "setServiceSwitching"
        ) {
            return Ok(None);
        }
        let source = match read(&self.root.join("settings.json")) {
            Ok(Some(s)) => s,
            _ => return Ok(None),
        };
        let latest: Value = match serde_json::from_str(&source) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let mut baseline = self.settings_intent_snapshot.lock().map_err(err)?;
        let previous = (
            self.settings_source.lock().map_err(err)?.clone(),
            baseline.clone(),
        );
        let client = match method {
            "updateClaudeModels" => "claude",
            "updateCodexConfig" => "codex",
            _ => text(input, "client"),
        };
        if matches!(method, "updateCodexConfig" | "updateClaudeModels")
            && input.get("expectedProviderId").is_some()
        {
            copy_latest_field(&mut baseline, &latest, &["selected", client]);
            copy_latest_field(&mut baseline, &latest, &[&format!("{client}PreferredMode")]);
        }
        match method {
            "switchClientProvider" | "setModelService" | "repairClientProviderSwitch" => {
                for key in ["selected", "rememberedProviderIds"] {
                    copy_latest_field(&mut baseline, &latest, &[key, client]);
                }
                let mode = format!("{client}PreferredMode");
                copy_latest_field(&mut baseline, &latest, &[&mode]);
            }
            "updateCodexConfig"
                if input
                    .get("expectedProviderId")
                    .unwrap_or(&self.settings.selected["codex"])
                    .is_null() =>
            {
                if input.get("officialModel").is_some() {
                    copy_latest_field(&mut baseline, &latest, &["codexModels", "official"]);
                }
                if input.get("modelContextWindow").is_some() {
                    copy_latest_field(
                        &mut baseline,
                        &latest,
                        &["codexModels", "officialContextWindow"],
                    );
                }
            }
            "updateClaudeModels"
                if input
                    .get("expectedProviderId")
                    .unwrap_or(&self.settings.selected["claude"])
                    .is_null() =>
            {
                for role in ["fable", "opus", "sonnet", "haiku"] {
                    if input.get(role).is_some() {
                        copy_latest_field(&mut baseline, &latest, &["claudeModels", role]);
                    }
                }
            }
            "updateCodexEnhancements" => {
                for key in ["preserveOfficialLogin", "unifySessionHistory"] {
                    if input.get(key).is_some() {
                        copy_latest_field(&mut baseline, &latest, &["codexEnhancements", key]);
                    }
                }
            }
            "updateClaudeDesktopSync" => {
                copy_latest_field(&mut baseline, &latest, &["claudeDesktop", "syncEnabled"])
            }
            "setClientRoute" => {
                for key in ["providerId", "model", "acceptedDigest"] {
                    copy_latest_field(&mut baseline, &latest, &["clientRoutes", client, key]);
                }
            }
            "toggleClient" => {
                let id = input.as_str().unwrap_or("");
                if let Some(client) = match id {
                    "codex-cli" => Some("codex"),
                    "claude-cli" => Some("claude"),
                    _ => None,
                } {
                    copy_latest_field(&mut baseline, &latest, &["clientEnabled", client]);
                } else {
                    copy_latest_field(&mut baseline, &latest, &["clientRoutes", id, "enabled"]);
                }
            }
            "setTraceStoragePolicy" => {
                for (argument, key) in [
                    ("limitGB", "traceWarningGB"),
                    ("autoCleanup", "traceAutoCleanup"),
                    ("usageOnly", "traceUsageOnly"),
                ] {
                    if input.get(argument).is_some() {
                        copy_latest_field(&mut baseline, &latest, &[key]);
                    }
                }
            }
            "updateTraceDirectories" => {
                for key in ["traceRoot", "logRoot", "claudeConfigDir"] {
                    if input.get(key).is_some() {
                        copy_latest_field(&mut baseline, &latest, &[key]);
                    }
                }
            }
            "setTraceAppearance" => {
                for key in input.as_object().into_iter().flat_map(|o| o.keys()) {
                    copy_latest_field(&mut baseline, &latest, &["traceAppearance", key]);
                }
            }
            "toggleTracing" => copy_latest_field(&mut baseline, &latest, &["traceDesiredEnabled"]),
            "setTheme" => copy_latest_field(&mut baseline, &latest, &["theme"]),
            "setServiceSwitching" => {
                copy_latest_field(&mut baseline, &latest, &["serviceSwitching", client])
            }
            "setLanguage" => copy_latest_field(&mut baseline, &latest, &["language"]),
            "setAutomaticUpdates" => {
                copy_latest_field(&mut baseline, &latest, &["automaticUpdates"])
            }
            "setStartupEnabled" => copy_latest_field(&mut baseline, &latest, &["startupEnabled"]),
            _ => {}
        }
        if matches!(
            method,
            "updateCodexConfig"
                | "updateClaudeModels"
                | "updateProviderClientModel"
                | "saveProvider"
        ) {
            let id = if method == "saveProvider" {
                text(input, "id")
            } else if method == "updateProviderClientModel" {
                text(input, "providerId")
            } else {
                input
                    .get("expectedProviderId")
                    .unwrap_or(&self.settings.selected[client])
                    .as_str()
                    .unwrap_or("")
            };
            let external = latest["connections"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == id));
            if let Some(rows) = baseline["connections"].as_array_mut() {
                if let Some(external) = external {
                    if let Some(row) = rows.iter_mut().find(|row| row["id"] == id) {
                        if method == "saveProvider" {
                            for key in input.as_object().into_iter().flat_map(|o| o.keys()) {
                                row[key] = external[key].clone();
                            }
                        } else if client == "claude" {
                            if method == "updateProviderClientModel" {
                                let role = text(input, "role");
                                copy_latest_field(row, external, &["claudeModels", role]);
                            } else {
                                for role in ["fable", "opus", "sonnet", "haiku"] {
                                    if input.get(role).is_some() {
                                        copy_latest_field(row, external, &["claudeModels", role]);
                                    }
                                }
                            }
                        } else {
                            if input.get("compatibleModel").is_some()
                                || method == "updateProviderClientModel"
                            {
                                row["codexModel"] = external["codexModel"].clone();
                            }
                            if input.get("modelContextWindow").is_some() {
                                row["codexContextWindow"] = external["codexContextWindow"].clone();
                            }
                        }
                    }
                } else {
                    rows.retain(|row| row["id"] != id);
                }
            }
        }
        Ok(Some(previous))
    }
}

fn copy_latest_field(baseline: &mut Value, latest: &Value, path: &[&str]) {
    let mut target = baseline;
    let mut source = latest;
    for key in &path[..path.len() - 1] {
        if !target.is_object() {
            *target = json!({});
        }
        target = &mut target[*key];
        source = &source[*key];
    }
    let key = path[path.len() - 1];
    if !target.is_object() {
        *target = json!({});
    }
    target[key] = source[key].clone();
}

// Apply the local delta to the latest external document. Arrays with IDs merge
// per entry, so a different connection added by another writer survives.
pub(super) fn merge_intent(before: &Value, desired: &Value, latest: &mut Value) {
    if before == desired {
        return;
    }
    if let (Some(old), Some(next)) = (before.as_object(), desired.as_object()) {
        if !latest.is_object() {
            *latest = json!({});
        }
        for key in old.keys().chain(next.keys()) {
            if old.get(key) == next.get(key) {
                continue;
            }
            match next.get(key) {
                None => {
                    latest.as_object_mut().unwrap().remove(key);
                }
                Some(value) => merge_intent(
                    old.get(key).unwrap_or(&Value::Null),
                    value,
                    &mut latest[key],
                ),
            }
        }
    } else if let (Some(old), Some(next), Some(current)) =
        (before.as_array(), desired.as_array(), latest.as_array_mut())
    {
        if old
            .iter()
            .chain(next)
            .chain(current.iter())
            .all(|v| v["id"].is_string())
        {
            current.retain(|v| {
                !old.iter().any(|o| o["id"] == v["id"]) || next.iter().any(|n| n["id"] == v["id"])
            });
            for value in next {
                let previous = old
                    .iter()
                    .find(|v| v["id"] == value["id"])
                    .unwrap_or(&Value::Null);
                if previous == value {
                    continue;
                }
                if let Some(row) = current.iter_mut().find(|v| v["id"] == value["id"]) {
                    merge_intent(previous, value, row);
                } else {
                    current.push(value.clone());
                }
            }
        } else {
            *latest = desired.clone();
        }
    } else {
        *latest = desired.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeating_an_explicit_choice_only_overrides_its_addressed_fields() {
        let desired = json!({"codexPreferredMode":"official","claudePreferredMode":"official","codexEnhancements":{"preserveOfficialLogin":true,"unifySessionHistory":false}});
        let mut baseline = desired.clone();
        let mut latest = json!({"codexPreferredMode":"compatible","claudePreferredMode":"compatible","codexEnhancements":{"preserveOfficialLogin":false,"unifySessionHistory":true}});
        copy_latest_field(&mut baseline, &latest, &["codexPreferredMode"]);
        copy_latest_field(
            &mut baseline,
            &latest,
            &["codexEnhancements", "preserveOfficialLogin"],
        );
        merge_intent(&baseline, &desired, &mut latest);
        assert_eq!(latest["codexPreferredMode"], "official");
        assert_eq!(latest["claudePreferredMode"], "compatible");
        assert_eq!(latest["codexEnhancements"]["preserveOfficialLogin"], true);
        assert_eq!(latest["codexEnhancements"]["unifySessionHistory"], true);
    }

    #[test]
    fn repeated_saves_preserve_external_settings_and_do_not_insert_null_defaults() {
        let before = json!({"theme":"day", "language":null, "codexModels":{"official":"saved"}});
        let desired = json!({"theme":"night", "language":null, "codexModels":{"official":"saved"}});
        let mut latest = json!({"theme":"day", "external":{"keep":true}});
        merge_intent(&before, &desired, &mut latest);
        assert_eq!(latest, json!({"theme":"night", "external":{"keep":true}}));
        merge_intent(&desired, &before, &mut latest);
        assert_eq!(latest, json!({"theme":"day", "external":{"keep":true}}));
    }

    #[test]
    fn model_save_changes_only_the_selected_connection_and_preserves_external_additions() {
        let before = json!({"connections":[{"id":"a","model":"old","key":"known"},{"id":"b","model":"old-b"}]});
        let desired = json!({"connections":[{"id":"a","model":"chosen","key":"known"},{"id":"b","model":"old-b"}]});
        let mut latest = json!({"connections":[{"id":"a","model":"outside","key":"new-external-key"},{"id":"b","model":"new-b"},{"id":"c","model":"external-added"}]});
        merge_intent(&before, &desired, &mut latest);
        assert_eq!(
            latest["connections"][0],
            json!({"id":"a","model":"chosen","key":"new-external-key"})
        );
        assert_eq!(latest["connections"][1]["model"], "new-b");
        assert_eq!(latest["connections"][2]["model"], "external-added");
    }
}
