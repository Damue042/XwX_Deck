pub(crate) const GATEWAY_PORT: u16 = 45233;
pub(crate) const DATA_DIRECTORY: &str = "xwx-deck";
pub(crate) const CATALOG_FILE: &str = "xwx-deck-model-catalog.json";
pub(crate) const IMAGE_JOURNAL: &str = "compatible-image-gen.json";
pub(crate) const DESKTOP_LEGACY_IDS: [&str; 2] = ["xwx-deck", "xwx-deck-deepseek"];
pub(crate) const PROVIDER_CLIENTS: &[&str] = &["codex", "claude", "excel"];
#[cfg(target_os = "macos")]
pub(crate) const AUTOMATIC_MACOS_UPDATES: bool = true;
pub(crate) const THEME_KEY: &str = "xwx-deck.theme";
pub(crate) const LANGUAGE_KEY: &str = "xwx-deck.language";
pub(crate) const SIDEBAR_KEY: &str = "xwx-deck.sidebar";
pub(crate) const ONBOARDING_KEY: &str = "xwx-deck.onboardingSeen";
pub(crate) fn metadata_events() -> String {
    String::new()
}
pub(crate) fn extra_preference_keys(ids: impl Iterator<Item = String>) -> Vec<String> {
    ids.map(|id| format!("xwx.excelModel.{id}")).collect()
}
pub(crate) fn extra_preference_value(key: &str, value: Option<&str>) -> bool {
    key.strip_prefix("xwx.excelModel.")
        .is_some_and(|id| !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control))
        && value.is_none_or(|v| !v.chars().any(char::is_control))
}

pub(crate) fn allow_update_url(url: &reqwest::Url) -> bool {
    #[cfg(feature = "update-validation")]
    return crate::update_validation::allowed_url(url);
    #[cfg(not(feature = "update-validation"))]
    {
        url.scheme() == "https"
            || (std::env::args().any(|a| a == "--rpc" || a == "--smoke")
                && url.scheme() == "http"
                && [Some("127.0.0.1"), Some("localhost")].contains(&url.host_str()))
    }
}

pub(crate) fn foreign_model_alias(value: &str) -> bool {
    let _ = value;
    false
}

pub(crate) const LEGACY_PROVIDER_IDS: &[&str] = &["xwx_deck"];
