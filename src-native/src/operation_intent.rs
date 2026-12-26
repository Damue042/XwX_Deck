//! Finish independent work before returning truthful, actionable failures.
use super::*;

pub(super) fn complete_independent(results: impl IntoIterator<Item = Result<()>>) -> Result<()> {
    let errors: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

pub(super) fn restore_json_fields(
    current: Option<&Value>,
    before: Option<&Value>,
    managed: Option<&Value>,
) -> Option<Value> {
    if before == managed {
        return current.cloned();
    }
    if let Some(fields) = managed.and_then(Value::as_object) {
        let mut restored = current
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or(json!({}));
        let previous = before.and_then(Value::as_object);
        let keys: std::collections::BTreeSet<_> = fields
            .keys()
            .chain(previous.into_iter().flat_map(|o| o.keys()))
            .collect();
        for key in keys {
            let updated = restore_json_fields(
                restored.get(key),
                previous.and_then(|o| o.get(key)),
                fields.get(key),
            );
            if let Some(value) = updated {
                restored[key] = value;
            } else {
                restored.as_object_mut().unwrap().remove(key);
            }
        }
        return if before.is_none() && restored.as_object().unwrap().is_empty() {
            None
        } else {
            Some(restored)
        };
    }
    if let (Some(managed), Some(before), Some(current)) = (managed, before, current) {
        if managed.is_array() && before.is_array() && current.is_array() {
            let mut updated = current.clone();
            settings::merge_intent(managed, before, &mut updated);
            return Some(updated);
        }
    }
    before.cloned()
}

impl Pilot {
    pub(super) fn trace_desired(&self) -> bool {
        self.settings
            .other
            .get("traceDesiredEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(
                self.selected().is_some()
                    || self.selected_for("claude").is_some()
                    || !self.generic_routes().is_empty(),
            )
    }
    pub(super) fn recover_runtime(&self) -> Result<()> {
        if self.active() {
            return Ok(());
        }
        let pending = self.root.join("gateway-recovery.json").exists();
        complete_independent([
            self.recover_desktop_transaction(),
            self.direct_ledger("codex").map(|_| ()),
            self.direct_ledger("claude").map(|_| ()),
            self.resolve_claude_path().map(|_| ()),
            self.recover_legacy_clients(),
            self.restore_client_wiring(None),
            self.recover_interrupted_gateway(),
            self.repair_stale_codex_catalog(),
            self.repair_stale_codex_official_auth(),
            if pending && self.selected().is_some() {
                self.write_direct(false)
            } else {
                Ok(())
            },
            if pending && self.selected_for("claude").is_some() {
                self.write_claude_direct(false)
            } else {
                Ok(())
            },
            // History repair is only for a client that is about to resume
            // directly. When Trace will run again the Gateway handles foreign
            // reasoning in flight, so busy sessions must not raise a failure.
            if self.trace_desired() {
                Ok(())
            } else {
                self.repair_direct_threads()
            },
            self.recover_legacy_helper(),
            self.write_vscode_direct(false),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_clears_conflicting_managed_fields_and_preserves_nested_external_data() {
        let managed = json!({"route":{"url":"http://localhost/managed","key":"managed"}});
        let current = json!({"route":{"url":"https://external.invalid","key":"external","personal":"keep"},"external":true});
        let restored = restore_json_fields(Some(&current), None, Some(&managed)).unwrap();
        assert_eq!(
            restored,
            json!({"route":{"personal":"keep"},"external":true})
        );
        assert_eq!(
            restore_json_fields(Some(&restored), None, Some(&managed)),
            Some(restored)
        );
    }

    #[test]
    fn restoring_model_lists_preserves_other_models_and_their_external_edits() {
        let before = json!([{"id":"personal","label":"before"}]);
        let managed =
            json!([{"id":"personal","label":"before"},{"id":"deck","url":"http://localhost"}]);
        let current = json!([{"id":"personal","label":"latest"},{"id":"deck","url":"https://changed.invalid"},{"id":"external-added"}]);
        let restored = restore_json_fields(Some(&current), Some(&before), Some(&managed)).unwrap();
        assert_eq!(
            restored,
            json!([{"id":"personal","label":"latest"},{"id":"external-added"}])
        );
    }

    #[test]
    fn a_permission_failure_does_not_skip_independent_actions_or_hide_other_failures() {
        let mut attempted = vec![];
        let results = ["codex", "claude", "desktop"].map(|client| {
            attempted.push(client);
            match client {
                "codex" => Err("fixture: permission denied".into()),
                "desktop" => Err("fixture: target is read-only".into()),
                _ => Ok(()),
            }
        });
        let error = complete_independent(results).unwrap_err();
        assert_eq!(attempted, ["codex", "claude", "desktop"]);
        assert!(error.contains("permission denied"));
        assert!(error.contains("read-only"));
    }
}
