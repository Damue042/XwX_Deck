//! HeroSMS 接码与租号后端（兼容 SMS-Activate `stubs/handler_api.php` 协议）。
//! 所有上游请求均由原生后端发起，自动复用系统代理并对 `api_key` 严格脱敏。
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_BASE_URL: &str = "https://hero-sms.com/stubs/handler_api.php";
const CATALOG_TTL_SECS: i64 = 24 * 60 * 60;
const PRICES_FRESH_TTL_SECS: i64 = 60;
const PRICES_TIER_MERGE_TTL_SECS: i64 = 15 * 60;
const MAX_CACHED_PRICE_SERVICES: usize = 40;
const DEFAULT_TOP_COUNTRIES_RETRY_AFTER_SECS: u64 = 35;
const MAX_HISTORY_ITEMS: usize = 200;
const MAX_RECENT_SERVICES: usize = 12;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    version: u32,
    api_key: String,
    base_url: String,
    default_max_price: Option<f64>,
    recent_services: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Country {
    id: i64,
    name: String,
    eng: String,
    chn: String,
    rent: bool,
    retry: bool,
    multi_service: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Service {
    code: String,
    name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CatalogCache {
    version: u32,
    base_url: String,
    fetched_at: i64,
    countries: Vec<Country>,
    services: Vec<Service>,
    operators_by_country: HashMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ServicePricesCacheEntry {
    fetched_at: i64,
    has_tiers: bool,
    items: Vec<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PricesCache {
    version: u32,
    base_url: String,
    top_countries_rate_limited_until: i64,
    services: HashMap<String, ServicePricesCacheEntry>,
}

struct ActivationPricesResult {
    items: Vec<Value>,
    cached: bool,
    tiers_degraded: bool,
    retry_after_secs: Option<u64>,
}

enum TopCountriesError {
    RateLimited { retry_after_secs: u64 },
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryRecord {
    id: String,
    kind: String, // "activation" | "rent"
    phone: String,
    service: String,
    service_name: String,
    country_id: Option<i64>,
    country_name: String,
    cost: Option<f64>,
    status: String,
    code: Option<String>,
    sms_text: Option<String>,
    #[serde(default)]
    codes: Vec<String>,
    created_at: String,
    updated_at: String,
    end_date: Option<String>,
    operator: Option<String>,
    rent_hours: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct HistoryFile {
    version: u32,
    items: Vec<HistoryRecord>,
}

pub async fn call_with_client(
    client: &reqwest::Client,
    root: &Path,
    action: &str,
    data: &Value,
) -> Result<Value, String> {
    match action {
        "getConfig" => {
            let cfg = load_config(root)?;
            Ok(config_json(&cfg))
        }
        "saveConfig" => {
            let mut cfg = load_config(root)?;
            if let Some(key) = data.get("apiKey").and_then(Value::as_str) {
                cfg.api_key = key.trim().to_owned();
            }
            if let Some(url) = data.get("baseUrl").and_then(Value::as_str) {
                let trimmed = url.trim();
                if !trimmed.is_empty() {
                    validate_base_url(trimmed)?;
                }
                cfg.base_url = trimmed.to_owned();
            }
            if let Some(max_price) = data.get("defaultMaxPrice") {
                if max_price.is_null() {
                    cfg.default_max_price = None;
                } else if let Some(raw) = max_price.as_str() {
                    let t = raw.trim();
                    if t.is_empty() {
                        cfg.default_max_price = None;
                    } else {
                        let parsed = t
                            .parse::<f64>()
                            .map_err(|_| "最高单价必须是大于 0 的数字")?;
                        if !parsed.is_finite() || parsed <= 0.0 {
                            return Err("最高单价必须是大于 0 的数字".into());
                        }
                        cfg.default_max_price = Some(parsed);
                    }
                } else if let Some(val) = max_price.as_f64() {
                    if !val.is_finite() || val <= 0.0 {
                        return Err("最高单价必须是大于 0 的数字".into());
                    }
                    cfg.default_max_price = Some(val);
                } else {
                    return Err("最高单价必须是大于 0 的数字".into());
                }
            }
            cfg.version = 1;
            save_config(root, &cfg)?;
            Ok(config_json(&cfg))
        }
        "clearKey" => {
            let mut cfg = load_config(root)?;
            cfg.api_key.clear();
            cfg.version = 1;
            save_config(root, &cfg)?;
            Ok(config_json(&cfg))
        }
        "getBalance" => {
            let cfg = require_key(root)?;
            let body = request_text(client, &cfg, &[("action", "getBalance")]).await?;
            let balance = parse_balance(&body)?;
            Ok(json!({ "balance": balance, "raw": body.trim() }))
        }
        "getCatalog" => {
            let cfg = require_key(root)?;
            let force = data.get("force").and_then(Value::as_bool).unwrap_or(false);
            let catalog = load_or_fetch_catalog(client, root, &cfg, force).await?;
            Ok(json!({
                "countries": catalog.countries,
                "services": catalog.services,
                "operatorsByCountry": catalog.operators_by_country,
                "fetchedAt": catalog.fetched_at,
                "cached": !force && (now_ts() - catalog.fetched_at) < CATALOG_TTL_SECS,
            }))
        }
        "getOperators" => {
            let cfg = require_key(root)?;
            let country = parse_i64_field(data, "country");
            let service = data
                .get("service")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let verification = parse_u32_field(data, "verification")
                .and_then(|v| u8::try_from(v).ok())
                .filter(|&v| v == 1 || v == 2);
            let force = data.get("force").and_then(Value::as_bool).unwrap_or(false);
            if let (Some(cid), Some(svc)) = (country, service) {
                if let Some(detail) =
                    fetch_country_operator_offers(client, root, &cfg, svc, cid, verification)
                        .await?
                {
                    return Ok(detail);
                }
            }
            let map = load_or_fetch_operators(client, root, &cfg, country, force).await?;
            if let Some(cid) = country {
                let operators = map.get(&cid.to_string()).cloned().unwrap_or_default();
                Ok(json!({
                    "country": cid,
                    "service": service,
                    "operators": operators,
                    "operatorOffers": [],
                    "recommendedOperator": "any",
                    "countryOperators": map,
                }))
            } else {
                Ok(json!({
                    "countryOperators": map,
                }))
            }
        }
        "getActivationPrices" => {
            let cfg = require_key(root)?;
            let service = data
                .get("service")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("请先选择业务")?;
            let verification = parse_u32_field(data, "verification")
                .and_then(|v| u8::try_from(v).ok())
                .filter(|&v| v == 1 || v == 2);
            let force = data.get("force").and_then(Value::as_bool).unwrap_or(false);
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let result = fetch_activation_prices(
                client,
                root,
                &cfg,
                service,
                verification,
                force,
                &country_map,
            )
            .await?;
            Ok(json!({
                "service": service,
                "items": result.items,
                "cached": result.cached,
                "tiersDegraded": result.tiers_degraded,
                "retryAfterSecs": result.retry_after_secs,
            }))
        }
        "requestNumber" => {
            let mut cfg = require_key(root)?;
            let service = data
                .get("service")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("请选择业务")?
                .to_owned();
            let country = parse_i64_field(data, "country").ok_or("请选择国家")?;
            let explicit_max_price = parse_optional_positive_f64(data.get("maxPrice"))?;
            let max_price_raw = explicit_max_price.and_then(|val| {
                data.get("maxPriceRaw")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && s.parse::<f64>()
                                .map(|parsed| parsed.is_finite() && (parsed - val).abs() < 1e-6)
                                .unwrap_or(false)
                    })
                    .map(str::to_owned)
            });
            let fixed_price = explicit_max_price.is_some()
                && data
                    .get("fixedPrice")
                    .and_then(parse_boolish)
                    .unwrap_or(false);
            let max_price = explicit_max_price.or(cfg.default_max_price);
            let operator = data
                .get("operator")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "any")
                .map(str::to_owned);
            let verification = parse_u32_field(data, "verification")
                .and_then(|v| u8::try_from(v).ok())
                .filter(|&v| v == 1 || v == 2);
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let service_map = service_lookup(&catalog.services);

            let order = request_activation_number(
                client,
                &cfg,
                &service,
                country,
                max_price,
                max_price_raw.as_deref(),
                fixed_price,
                operator.as_deref(),
                verification,
                &country_map,
                &service_map,
            )
            .await?;

            // 记录最近使用业务，便于下次快速选择。
            cfg.recent_services.retain(|s| s != &service);
            cfg.recent_services.insert(0, service.clone());
            cfg.recent_services.truncate(MAX_RECENT_SERVICES);
            let _ = save_config(root, &cfg);

            let record = HistoryRecord {
                id: order["id"].as_str().unwrap_or_default().to_owned(),
                kind: "activation".into(),
                phone: order["phone"].as_str().unwrap_or_default().to_owned(),
                service: service.clone(),
                service_name: order["serviceName"].as_str().unwrap_or(&service).to_owned(),
                country_id: Some(country),
                country_name: order["countryName"].as_str().unwrap_or_default().to_owned(),
                cost: order["cost"].as_f64(),
                status: "waiting".into(),
                code: None,
                sms_text: None,
                codes: vec![],
                created_at: now_iso(),
                updated_at: now_iso(),
                end_date: order["expiresAt"].as_str().map(str::to_owned),
                operator: order["operator"].as_str().map(str::to_owned),
                rent_hours: None,
            };
            let _ = upsert_history(root, record);
            Ok(order)
        }
        "listActiveActivations" => {
            let cfg = require_key(root)?;
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let service_map = service_lookup(&catalog.services);
            let mut items =
                fetch_active_activations(client, &cfg, &country_map, &service_map).await?;
            if !items.is_empty() {
                let history = load_history(root).unwrap_or_default();
                let end_dates: HashMap<&str, &str> = history
                    .items
                    .iter()
                    .filter(|row| row.kind == "activation")
                    .filter_map(|row| {
                        row.end_date
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(|end| (row.id.as_str(), end))
                    })
                    .collect();
                for item in &mut items {
                    let missing_expiry = item
                        .get("expiresAt")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if missing_expiry {
                        if let Some(end) = item
                            .get("id")
                            .and_then(Value::as_str)
                            .and_then(|id| end_dates.get(id))
                        {
                            if let Some(obj) = item.as_object_mut() {
                                obj.insert("expiresAt".into(), json!(end));
                            }
                        }
                    }
                    sync_activation_into_history(root, item);
                }
            }
            Ok(json!({ "items": items }))
        }
        "pollActivation" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少接码订单编号")?;
            let status = poll_activation_status(client, &cfg, &id).await?;
            if let Some(arr) = status.get("codes").and_then(Value::as_array) {
                for entry in arr.iter().filter_map(Value::as_str) {
                    let _ = update_activation_history_status(
                        root,
                        &id,
                        status["status"].as_str().unwrap_or("waiting"),
                        Some(entry),
                        status["smsText"].as_str(),
                    );
                }
            } else {
                let _ = update_activation_history_status(
                    root,
                    &id,
                    status["status"].as_str().unwrap_or("waiting"),
                    status["code"].as_str(),
                    status["smsText"].as_str(),
                );
            }
            Ok(status)
        }
        "setActivationStatus" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少接码订单编号")?;
            let status_code = parse_i64_field(data, "status").ok_or("缺少目标状态")?;
            if !matches!(status_code, 1 | 3 | 6 | 8) {
                return Err("无效的接码订单状态操作".into());
            }
            let status_str = status_code.to_string();
            let raw = request_text(
                client,
                &cfg,
                &[
                    ("action", "setStatus"),
                    ("id", id.as_str()),
                    ("status", status_str.as_str()),
                ],
            )
            .await?;
            let trimmed = raw.trim();
            if let Some(mapped) = translate_error_token(trimmed) {
                return Err(mapped);
            }
            let next_status = match status_code {
                3 => "waiting_retry",
                6 => "finished",
                8 => "canceled",
                _ => "waiting",
            };
            let _ = update_activation_history_status(root, &id, next_status, None, None);
            Ok(json!({
                "id": id,
                "status": next_status,
                "raw": trimmed,
            }))
        }
        "getRentCatalog" => {
            let cfg = require_key(root)?;
            let hours = parse_u32_field(data, "time").unwrap_or(4).clamp(4, 1344);
            let country = parse_i64_field(data, "country");
            let operator = data
                .get("operator")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "any")
                .map(str::to_owned);
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let service_map = service_lookup(&catalog.services);
            fetch_rent_catalog(
                client,
                &cfg,
                hours,
                country,
                operator.as_deref(),
                &country_map,
                &service_map,
            )
            .await
        }
        "rentNumber" => {
            let cfg = require_key(root)?;
            let service = data
                .get("service")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("请选择租号业务")?
                .to_owned();
            let country = parse_i64_field(data, "country").ok_or("请选择国家")?;
            let hours = parse_u32_field(data, "time").unwrap_or(4).clamp(4, 1344);
            let operator = data
                .get("operator")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "any")
                .map(str::to_owned);
            let expected_cost = data.get("cost").and_then(Value::as_f64);
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let service_map = service_lookup(&catalog.services);

            let order = request_rent_number(
                client,
                &cfg,
                &service,
                country,
                hours,
                operator.as_deref(),
                expected_cost,
                &country_map,
                &service_map,
            )
            .await?;

            let record = HistoryRecord {
                id: order["id"].as_str().unwrap_or_default().to_owned(),
                kind: "rent".into(),
                phone: order["phone"].as_str().unwrap_or_default().to_owned(),
                service: service.clone(),
                service_name: order["serviceName"].as_str().unwrap_or(&service).to_owned(),
                country_id: Some(country),
                country_name: order["countryName"].as_str().unwrap_or_default().to_owned(),
                cost: expected_cost,
                status: "active".into(),
                code: None,
                sms_text: None,
                codes: vec![],
                created_at: now_iso(),
                updated_at: now_iso(),
                end_date: order["endDate"].as_str().map(str::to_owned),
                operator: operator.or_else(|| Some("any".into())),
                rent_hours: Some(hours),
            };
            let _ = upsert_history(root, record);
            Ok(order)
        }
        "listRents" => {
            let cfg = require_key(root)?;
            let catalog = load_catalog_soft(client, root, &cfg).await;
            let country_map = country_lookup(&catalog.countries);
            let service_map = service_lookup(&catalog.services);
            let items = fetch_rent_list(client, &cfg, &country_map, &service_map).await?;
            for item in &items {
                sync_rent_into_history(root, item);
            }
            Ok(json!({ "items": items }))
        }
        "getRentStatus" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少租号订单编号")?;
            let result = fetch_rent_status(client, &cfg, &id).await?;
            if let Some(latest_code) = result["messages"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|msg| msg["extractedCode"].as_str())
            {
                let latest_text = result["messages"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|msg| msg["text"].as_str());
                let _ = update_rent_history(
                    root,
                    &id,
                    result["status"].as_str().unwrap_or("active"),
                    None,
                    Some(latest_code),
                    latest_text,
                );
            }
            Ok(result)
        }
        "continueRentInfo" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少租号订单编号")?;
            let hours = parse_u32_field(data, "hours")
                .or_else(|| parse_u32_field(data, "time"))
                .unwrap_or(4)
                .clamp(4, 1344);
            fetch_continue_rent_info(client, &cfg, &id, hours).await
        }
        "continueRentNumber" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少租号订单编号")?;
            let hours = parse_u32_field(data, "time")
                .or_else(|| parse_u32_field(data, "hours"))
                .unwrap_or(4)
                .clamp(4, 1344);
            let res = request_continue_rent(client, &cfg, &id, hours).await?;
            let _ = update_rent_history(root, &id, "active", res["endDate"].as_str(), None, None);
            Ok(res)
        }
        "setRentStatus" => {
            let cfg = require_key(root)?;
            let id = parse_id_field(data, "id").ok_or("缺少租号订单编号")?;
            let status_code = parse_i64_field(data, "status").ok_or("缺少租号目标状态")?;
            if !matches!(status_code, 1 | 2) {
                return Err("无效的租号状态操作".into());
            }
            let status_str = status_code.to_string();
            let unified_status = if status_code == 2 { "8" } else { "6" };
            let raw = match request_text(
                client,
                &cfg,
                &[
                    ("action", "setRentStatus"),
                    ("id", id.as_str()),
                    ("status", status_str.as_str()),
                ],
            )
            .await
            {
                Ok(text) if !is_bad_action_response(&text) => text,
                Ok(_) | Err(_) => {
                    request_text(
                        client,
                        &cfg,
                        &[
                            ("action", "setStatus"),
                            ("id", id.as_str()),
                            ("status", unified_status),
                        ],
                    )
                    .await?
                }
            };
            parse_rent_status_change(&raw)?;
            let next_status = if status_code == 2 {
                "canceled"
            } else {
                "finished"
            };
            let _ = update_rent_history(root, &id, next_status, None, None, None);
            Ok(json!({
                "id": id,
                "status": next_status,
            }))
        }
        "getHistory" => {
            let sync_remote = data
                .get("syncRemote")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut remote_warning: Option<String> = None;
            if sync_remote {
                if let Ok(cfg) = require_key(root) {
                    let catalog = load_catalog_soft(client, root, &cfg).await;
                    let country_map = country_lookup(&catalog.countries);
                    let service_map = service_lookup(&catalog.services);
                    match fetch_remote_history(client, &cfg, &country_map, &service_map).await {
                        Ok(records) => {
                            for record in records {
                                let _ = merge_remote_history(root, record);
                            }
                        }
                        Err(err) => {
                            remote_warning = Some(err);
                        }
                    }
                }
            }
            let history = load_history(root)?;
            Ok(json!({
                "items": history.items,
                "remoteWarning": remote_warning,
            }))
        }
        "clearHistory" => {
            let file = HistoryFile {
                version: 1,
                items: vec![],
            };
            save_history(root, &file)?;
            Ok(json!({ "items": [] }))
        }
        _ => Err(format!("不支持的 HeroSMS 操作：{action}")),
    }
}

// ---------- 上游协议请求与解析 ----------

fn effective_api_key(cfg: &Config) -> String {
    cfg.api_key.trim().to_owned()
}

fn effective_base_url(cfg: &Config) -> String {
    let trimmed = cfg.base_url.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    DEFAULT_BASE_URL.to_owned()
}

fn validate_base_url(raw: &str) -> Result<(), String> {
    let parsed =
        reqwest::Url::parse(raw).map_err(|_| "接口地址格式无效，请填写完整 http(s) 地址")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("接口地址仅支持 http 或 https 协议".into());
    }
    if parsed.host_str().is_none() {
        return Err("接口地址缺少域名".into());
    }
    Ok(())
}

fn redact_key(message: &str, api_key: &str) -> String {
    static API_KEY_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let mut out = message.to_owned();
    if !api_key.is_empty() {
        out = out.replace(api_key, "[redacted]");
    }
    // 兜底清除 query 中可能残留的 api_key 参数。
    let re = API_KEY_RE
        .get_or_init(|| regex::Regex::new(r"(?i)(api_key=)[^&\s]+").expect("valid regex"));
    re.replace_all(&out, "${1}[redacted]").into_owned()
}

fn looks_like_cloudflare_challenge(status: reqwest::StatusCode, body: &str) -> bool {
    let trimmed = body.trim_start();
    let html = trimmed.starts_with("<!DOCTYPE html")
        || trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html");
    if !html {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("just a moment")
        || lower.contains("challenges.cloudflare.com")
        || lower.contains("__cf_chl")
        || (status.as_u16() == 403 && lower.contains("cloudflare"))
}

fn api_v1_base_url(cfg: &Config) -> Option<String> {
    let base = effective_base_url(cfg);
    let trimmed = base.trim_end_matches('/');
    trimmed
        .strip_suffix("/stubs/handler_api.php")
        .map(|origin| format!("{origin}/api/v1"))
}

fn is_bad_action_response(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed == "BAD_ACTION" {
        return true;
    }
    serde_json::from_str::<Value>(trimmed)
        .ok()
        .and_then(|v| {
            v.get("title")
                .or_else(|| v.get("message"))
                .or_else(|| v.get("error"))
                .and_then(Value::as_str)
                .map(|s| s.eq_ignore_ascii_case("BAD_ACTION"))
        })
        .unwrap_or(false)
}

async fn request_with_method(
    client: &reqwest::Client,
    cfg: &Config,
    method: reqwest::Method,
    params: &[(&str, &str)],
) -> Result<String, String> {
    let base = effective_base_url(cfg);
    validate_base_url(&base)?;
    let api_key_owned = effective_api_key(cfg);
    let api_key = api_key_owned.as_str();
    let mut query: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 1);
    query.push(("api_key", api_key));
    query.extend_from_slice(params);

    let mut attempt = 0u8;
    loop {
        let response = client
            .request(method.clone(), &base)
            .query(&query)
            .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
            .send()
            .await
            .map_err(|e| format!("无法连接 HeroSMS：{}", redact_key(&e.to_string(), api_key)))?;

        let status = response.status();
        let body = response.text().await.map_err(|e| {
            format!(
                "读取 HeroSMS 响应失败：{}",
                redact_key(&e.to_string(), api_key)
            )
        })?;

        if looks_like_cloudflare_challenge(status, &body) {
            return Err(
                "接口返回 Cloudflare 人机校验页面，请检查网络代理或在设置中更换可用 API 地址"
                    .into(),
            );
        }
        if status.as_u16() == 429 {
            if attempt == 0 {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(650)).await;
                continue;
            }
            return Err("HeroSMS 请求过于频繁（HTTP 429），请稍后重试".into());
        }
        if !status.is_success() {
            let trimmed = body.trim();
            if let Some(mapped) = translate_error_token(trimmed) {
                return Err(mapped);
            }
            if let Ok(json_val) = serde_json::from_str::<Value>(trimmed) {
                check_json_error(&json_val)?;
            }
            return Err(format!("HeroSMS 接口返回错误（HTTP {}）", status.as_u16()));
        }
        return Ok(body);
    }
}

async fn request_text(
    client: &reqwest::Client,
    cfg: &Config,
    params: &[(&str, &str)],
) -> Result<String, String> {
    request_with_method(client, cfg, reqwest::Method::GET, params).await
}

async fn request_post_text(
    client: &reqwest::Client,
    cfg: &Config,
    params: &[(&str, &str)],
) -> Result<String, String> {
    request_with_method(client, cfg, reqwest::Method::POST, params).await
}

async fn request_rest_v1_get(
    client: &reqwest::Client,
    cfg: &Config,
    path: &str,
    query: &[(&str, &str)],
) -> Result<Option<Value>, String> {
    let Some(v1_base) = api_v1_base_url(cfg) else {
        return Ok(None);
    };
    let url = format!("{v1_base}{path}");
    let api_key_owned = effective_api_key(cfg);
    let api_key = api_key_owned.as_str();
    let response = client
        .get(&url)
        .query(query)
        .header("Authorization", format!("ApiKey {api_key}"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| format!("无法连接 HeroSMS：{}", redact_key(&e.to_string(), api_key)))?;
    let status = response.status();
    let body = response.text().await.map_err(|e| {
        format!(
            "读取 HeroSMS 响应失败：{}",
            redact_key(&e.to_string(), api_key)
        )
    })?;
    if matches!(status.as_u16(), 404 | 405) {
        return Ok(None);
    }
    if status.as_u16() == 401 {
        return Err("API 密钥无效，请检查设置中的 HeroSMS 密钥".into());
    }
    if looks_like_cloudflare_challenge(status, &body) {
        return Err(
            "接口返回 Cloudflare 人机校验页面，请检查网络代理或在设置中更换可用 API 地址".into(),
        );
    }
    if !status.is_success() {
        let trimmed = body.trim();
        if let Some(mapped) = translate_error_token(trimmed) {
            return Err(mapped);
        }
        if let Ok(json_val) = serde_json::from_str::<Value>(trimmed) {
            check_json_error(&json_val)?;
        }
        return Err(format!("HeroSMS 接口返回错误（HTTP {}）", status.as_u16()));
    }
    let val: Value =
        serde_json::from_str(body.trim()).map_err(|_| "无法解析 HeroSMS v1 响应".to_string())?;
    check_json_error(&val)?;
    Ok(Some(val))
}

async fn request_rest_v1_post(
    client: &reqwest::Client,
    cfg: &Config,
    path: &str,
    payload: &Value,
) -> Result<Option<Value>, String> {
    let Some(v1_base) = api_v1_base_url(cfg) else {
        return Ok(None);
    };
    let url = format!("{v1_base}{path}");
    let api_key_owned = effective_api_key(cfg);
    let api_key = api_key_owned.as_str();
    let response = client
        .post(&url)
        .header("Authorization", format!("ApiKey {api_key}"))
        .header(reqwest::header::ACCEPT, "application/json")
        .json(payload)
        .send()
        .await
        .map_err(|e| format!("无法连接 HeroSMS：{}", redact_key(&e.to_string(), api_key)))?;
    let status = response.status();
    let body = response.text().await.map_err(|e| {
        format!(
            "读取 HeroSMS 响应失败：{}",
            redact_key(&e.to_string(), api_key)
        )
    })?;
    if status.as_u16() == 404 {
        return Ok(None);
    }
    if looks_like_cloudflare_challenge(status, &body) {
        return Err(
            "接口返回 Cloudflare 人机校验页面，请检查网络代理或在设置中更换可用 API 地址".into(),
        );
    }
    if !status.is_success() {
        let trimmed = body.trim();
        if let Some(mapped) = translate_error_token(trimmed) {
            return Err(mapped);
        }
        if let Ok(json_val) = serde_json::from_str::<Value>(trimmed) {
            check_json_error(&json_val)?;
        }
        return Err(format!("HeroSMS 接口返回错误（HTTP {}）", status.as_u16()));
    }
    let val: Value =
        serde_json::from_str(body.trim()).map_err(|_| "无法解析 HeroSMS v1 响应".to_string())?;
    check_json_error(&val)?;
    Ok(Some(val))
}

fn translate_error_token(raw: &str) -> Option<String> {
    let token = raw.trim();
    if token.is_empty() {
        return None;
    }
    let prefix = token.split(':').next().unwrap_or(token).trim();
    let message = match prefix {
        "BAD_KEY" | "ERROR_KEY" | "NO_KEY" | "INVALID_API_KEY" => {
            "API 密钥无效，请检查设置中的 HeroSMS 密钥"
        }
        "NO_BALANCE" => "账户余额不足，请先在 HeroSMS 充值",
        "NO_NUMBERS" => "当前国家或业务暂时无号，请换其他国家或稍后重试",
        "NO_ACTIVATION" | "INVALID_PHONE" | "NO_ID_RENT" => "未找到对应订单，可能已过期或已关闭",
        "EARLY_CANCEL_DENIED" => "暂无法取消，请等待平台冷却时间（通常为取号后 2 分钟）后再试",
        "CANT_CANCEL" => "当前租号无法取消（通常仅允许租用 20 分钟内且未收到短信时取消）",
        "WRONG_MAX_PRICE" => "当前可用号码单价高于设置的最高单价上限",
        "BANNED" => "请求过于频繁，账户已被临时限流，请稍后再试",
        "BAD_STATUS" | "INCORECT_STATUS" | "INCORRECT_STATUS" => "当前订单状态不允许执行该操作",
        "ALREADY_FINISH" => "该订单已完成",
        "ALREADY_CANCEL" => "该订单已取消",
        "BAD_SERVICE" => "不支持该业务代号，请重新选择",
        "BAD_ACTION" => "接口不支持此操作",
        "ERROR_SQL" => "HeroSMS 服务端临时异常，请稍后重试",
        "CHANNELS_LIMIT" => "已达到同时接码数量上限，请先完成或取消部分进行中的订单",
        "ACCOUNT_INACTIVE" => "HeroSMS 账户未激活或已受限",
        "INVALID_TIME" | "BAD_DURATION" => "租期参数无效，请选择平台支持的租用时长",
        "RATE_LIMIT" => "HeroSMS 请求过于频繁，请稍后重试",
        "STATUS_INCORRECT" => "订单状态异常，请刷新后重试",
        "SQL_ERROR" => "HeroSMS 服务端临时异常，请稍后重试",
        _ => return None,
    };
    Some(message.to_owned())
}

fn check_json_error(value: &Value) -> Result<(), String> {
    if value.get("status").and_then(Value::as_str) == Some("error") {
        let msg = value
            .get("message")
            .or_else(|| value.get("info"))
            .or_else(|| value.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("操作失败");
        return Err(translate_error_token(msg).unwrap_or_else(|| msg.to_owned()));
    }
    if let Some(err) = value.get("error").and_then(Value::as_str) {
        return Err(translate_error_token(err).unwrap_or_else(|| err.to_owned()));
    }
    if let Some(title) = value.get("title").and_then(Value::as_str) {
        if let Some(mapped) = translate_error_token(title) {
            return Err(mapped);
        }
        let details = value
            .get("details")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        return Err(details.unwrap_or(title).to_owned());
    }
    Ok(())
}

fn parse_balance(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    if let Some(rest) = trimmed.strip_prefix("ACCESS_BALANCE:") {
        let value = rest
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("无法解析余额数值：{rest}"))?;
        if value.is_finite() {
            return Ok(value);
        }
    }
    if let Ok(json_val) = serde_json::from_str::<Value>(trimmed) {
        check_json_error(&json_val)?;
        if let Some(balance) = parse_f64_value(json_val.get("balance")) {
            return Ok(balance);
        }
    }
    Err(format!("无法解析余额响应：{trimmed}"))
}

async fn load_or_fetch_catalog(
    client: &reqwest::Client,
    root: &Path,
    cfg: &Config,
    force: bool,
) -> Result<CatalogCache, String> {
    let base = effective_base_url(cfg);
    if !force {
        if let Ok(Some(cache)) = load_catalog_cache(root) {
            if cache.base_url == base
                && !cache.countries.is_empty()
                && (now_ts() - cache.fetched_at) < CATALOG_TTL_SECS
            {
                return Ok(cache);
            }
        }
    }

    let countries_raw = request_text(client, cfg, &[("action", "getCountries")]).await?;
    let countries = parse_countries(&countries_raw)?;

    let services_raw = match request_text(
        client,
        cfg,
        &[("action", "getServicesList"), ("lang", "cn")],
    )
    .await
    {
        Ok(text) if !text.trim().is_empty() && !text.trim().starts_with("BAD_") => text,
        _ => request_text(client, cfg, &[("action", "getServicesList")])
            .await
            .unwrap_or_default(),
    };
    let mut services = parse_services(&services_raw).unwrap_or_default();
    if services.is_empty() {
        services = builtin_popular_services();
    }
    let operators_by_country = match request_text(client, cfg, &[("action", "getOperators")]).await
    {
        Ok(raw) => parse_operators(&raw).unwrap_or_default(),
        Err(_) => HashMap::new(),
    };

    let cache = CatalogCache {
        version: 1,
        base_url: base,
        fetched_at: now_ts(),
        countries,
        services,
        operators_by_country,
    };
    let _ = save_catalog_cache(root, &cache);
    Ok(cache)
}

async fn load_or_fetch_operators(
    client: &reqwest::Client,
    root: &Path,
    cfg: &Config,
    country: Option<i64>,
    force: bool,
) -> Result<HashMap<String, Vec<String>>, String> {
    let base = effective_base_url(cfg);
    if !force {
        if let Ok(Some(cache)) = load_catalog_cache(root) {
            if cache.base_url == base
                && !cache.operators_by_country.is_empty()
                && (now_ts() - cache.fetched_at) < CATALOG_TTL_SECS
            {
                return Ok(cache.operators_by_country);
            }
        }
    }

    let fetched = match request_text(client, cfg, &[("action", "getOperators")]).await {
        Ok(raw) => parse_operators(&raw).unwrap_or_default(),
        Err(err) => {
            if let Some(cid) = country {
                let cid_str = cid.to_string();
                let raw = request_text(
                    client,
                    cfg,
                    &[("action", "getOperators"), ("country", cid_str.as_str())],
                )
                .await?;
                parse_operators(&raw)?
            } else {
                return Err(err);
            }
        }
    };

    if !fetched.is_empty() {
        if let Ok(Some(mut cache)) = load_catalog_cache(root) {
            if cache.base_url == base {
                if country.is_some() && !cache.operators_by_country.is_empty() {
                    for (k, v) in &fetched {
                        cache.operators_by_country.insert(k.clone(), v.clone());
                    }
                } else {
                    cache.operators_by_country = fetched.clone();
                }
                let _ = save_catalog_cache(root, &cache);
            }
        }
    }

    Ok(fetched)
}

fn parse_operators(raw: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(HashMap::new());
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析运营商列表响应".to_string())?;
    check_json_error(&val)?;

    let source = val.get("countryOperators").unwrap_or(&val);
    let Some(obj) = source.as_object() else {
        return Ok(HashMap::new());
    };
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (country_key, list_val) in obj {
        if country_key.parse::<i64>().is_err() {
            continue;
        }
        let mut items: Vec<String> = Vec::new();
        let raw_entries: Vec<&Value> = if let Some(arr) = list_val.as_array() {
            arr.iter().collect()
        } else if let Some(map) = list_val.as_object() {
            map.values().collect()
        } else {
            vec![]
        };
        for entry in raw_entries {
            if let Some(op) = entry.as_str().map(str::trim) {
                if !op.is_empty()
                    && !op.eq_ignore_ascii_case("any")
                    && !items.iter().any(|existing| existing == op)
                {
                    items.push(op.to_owned());
                }
            }
        }
        if !items.is_empty() {
            out.insert(country_key.clone(), items);
        }
    }
    Ok(out)
}

async fn load_catalog_soft(client: &reqwest::Client, root: &Path, cfg: &Config) -> CatalogCache {
    if let Ok(Some(cache)) = load_catalog_cache(root) {
        if cache.base_url == effective_base_url(cfg) && !cache.countries.is_empty() {
            return cache;
        }
    }
    load_or_fetch_catalog(client, root, cfg, false)
        .await
        .unwrap_or_default()
}

fn parse_countries(raw: &str) -> Result<Vec<Country>, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析国家列表响应".to_string())?;
    check_json_error(&val)?;

    let mut out = Vec::new();
    let entries: Vec<&Value> = if let Some(arr) = val.as_array() {
        arr.iter().collect()
    } else if let Some(obj) = val.as_object() {
        obj.values().collect()
    } else {
        return Err("国家列表响应格式异常".into());
    };

    for item in entries {
        if item.get("visible").and_then(parse_i64_val) == Some(0) {
            continue;
        }
        let Some(id) = item.get("id").and_then(parse_i64_val) else {
            continue;
        };
        let chn = item
            .get("chn")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let eng = item
            .get("eng")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let rus = item
            .get("rus")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let name = if !chn.is_empty() {
            chn.clone()
        } else if !eng.is_empty() {
            eng.clone()
        } else if !rus.is_empty() {
            rus
        } else {
            format!("国家 #{id}")
        };
        out.push(Country {
            id,
            name,
            eng,
            chn,
            rent: item.get("rent").and_then(parse_boolish).unwrap_or(false),
            retry: item.get("retry").and_then(parse_boolish).unwrap_or(false),
            multi_service: item
                .get("multiService")
                .and_then(parse_boolish)
                .unwrap_or(false),
        });
    }
    out.sort_by_key(|c| c.id);
    Ok(out)
}

fn parse_services(raw: &str) -> Result<Vec<Service>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(vec![]);
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析业务列表响应".to_string())?;
    check_json_error(&val)?;

    let mut out = Vec::new();
    let list_source = val.get("services").unwrap_or(&val);
    if let Some(arr) = list_source.as_array() {
        for item in arr {
            let code = item
                .get("code")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if code.is_empty() {
                continue;
            }
            let name = item
                .get("name")
                .or_else(|| item.get("title"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(code);
            out.push(Service {
                code: code.to_owned(),
                name: name.to_owned(),
            });
        }
    } else if let Some(obj) = list_source.as_object() {
        for (code, item) in obj {
            if code == "status" {
                continue;
            }
            if let Some(name) = item.as_str() {
                out.push(Service {
                    code: code.clone(),
                    name: if name.trim().is_empty() {
                        code.clone()
                    } else {
                        name.trim().to_owned()
                    },
                });
            } else if let Some(inner) = item.as_object() {
                if inner.get("enabled").and_then(parse_boolish) == Some(false) {
                    continue;
                }
                let name = inner
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(code.as_str());
                out.push(Service {
                    code: code.clone(),
                    name: name.to_owned(),
                });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

fn builtin_popular_services() -> Vec<Service> {
    [
        ("dr", "OpenAI / ChatGPT"),
        ("tg", "Telegram"),
        ("go", "Google / Gmail / YouTube"),
        ("wa", "WhatsApp"),
        ("ds", "Discord"),
        ("mm", "Microsoft"),
        ("tw", "X (Twitter)"),
        ("wx", "Apple"),
        ("ig", "Instagram"),
        ("fb", "Facebook"),
        ("lf", "TikTok"),
        ("ot", "其他服务"),
    ]
    .into_iter()
    .map(|(code, name)| Service {
        code: code.into(),
        name: name.into(),
    })
    .collect()
}

fn parse_retry_after_secs(headers: &reqwest::header::HeaderMap) -> u64 {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|secs| secs.clamp(5, 120))
        .unwrap_or(DEFAULT_TOP_COUNTRIES_RETRY_AFTER_SECS)
}

fn body_looks_rate_limited(body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.eq_ignore_ascii_case("RATE_LIMIT") {
        return true;
    }
    serde_json::from_str::<Value>(trimmed)
        .ok()
        .and_then(|val| {
            val.get("title")
                .or_else(|| val.get("error"))
                .or_else(|| val.get("message"))
                .and_then(Value::as_str)
                .map(|s| s.eq_ignore_ascii_case("RATE_LIMIT"))
        })
        .unwrap_or(false)
}

async fn request_top_countries_raw(
    client: &reqwest::Client,
    cfg: &Config,
    service: &str,
) -> Result<String, TopCountriesError> {
    let base = effective_base_url(cfg);
    if validate_base_url(&base).is_err() {
        return Err(TopCountriesError::Other);
    }
    let api_key_owned = effective_api_key(cfg);
    let query = [
        ("api_key", api_key_owned.as_str()),
        ("action", "getTopCountriesByService"),
        ("service", service),
        ("freePrice", "true"),
    ];
    let response = client
        .get(&base)
        .query(&query)
        .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
        .send()
        .await
        .map_err(|_| TopCountriesError::Other)?;
    let status = response.status();
    let retry_after_secs = parse_retry_after_secs(response.headers());
    let body = response
        .text()
        .await
        .map_err(|_| TopCountriesError::Other)?;
    if status.as_u16() == 429 || body_looks_rate_limited(&body) {
        return Err(TopCountriesError::RateLimited { retry_after_secs });
    }
    if !status.is_success() || looks_like_cloudflare_challenge(status, &body) {
        return Err(TopCountriesError::Other);
    }
    Ok(body)
}

fn rows_have_tiers(rows: &[Value]) -> bool {
    rows.iter().any(|row| {
        row.get("priceTiers")
            .and_then(Value::as_array)
            .is_some_and(|tiers| !tiers.is_empty())
    })
}

fn merge_cached_tiers_into_rows(rows: &mut [Value], cached_items: &[Value]) -> bool {
    let mut cached_by_country: HashMap<i64, &Value> = HashMap::with_capacity(cached_items.len());
    for item in cached_items {
        if let Some(cid) = item.get("countryId").and_then(parse_i64_val) {
            cached_by_country.insert(cid, item);
        }
    }
    if cached_by_country.is_empty() {
        return false;
    }
    let cached_count = cached_items.len();
    let mut merged_any = false;
    for (idx, row) in rows.iter_mut().enumerate() {
        let Some(cid) = row.get("countryId").and_then(parse_i64_val) else {
            continue;
        };
        let Some(cached) = cached_by_country.get(&cid) else {
            if let Some(obj) = row.as_object_mut() {
                obj.insert("rank".to_owned(), json!(cached_count + idx));
            }
            continue;
        };
        let Some(obj) = row.as_object_mut() else {
            continue;
        };
        let needs_tiers = obj
            .get("priceTiers")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        if needs_tiers {
            if let Some(tiers) = cached.get("priceTiers").and_then(Value::as_array) {
                if !tiers.is_empty() {
                    obj.insert("priceTiers".to_owned(), Value::Array(tiers.clone()));
                    merged_any = true;
                }
            }
        }
        if obj.get("retailPrice").is_none_or(Value::is_null) {
            if let Some(retail) = cached.get("retailPrice").filter(|v| !v.is_null()) {
                obj.insert("retailPrice".to_owned(), retail.clone());
            }
        }
        if obj.get("rate").is_none_or(Value::is_null) {
            if let Some(rate) = cached.get("rate").filter(|v| !v.is_null()) {
                obj.insert("rate".to_owned(), rate.clone());
            }
        }
        if obj.get("operators").is_none_or(Value::is_null) {
            if let Some(ops) = cached.get("operators").filter(|v| v.is_array()) {
                obj.insert("operators".to_owned(), ops.clone());
            }
        }
        if obj.get("popularRank").is_none_or(Value::is_null) {
            if let Some(pr) = cached.get("popularRank").filter(|v| !v.is_null()) {
                obj.insert("popularRank".to_owned(), pr.clone());
            }
        }
        if let Some(rank) = cached.get("rank").and_then(Value::as_u64) {
            obj.insert("rank".to_owned(), json!(rank));
        }
    }
    if merged_any {
        rows.sort_by(|a, b| {
            let ra = a.get("rank").and_then(Value::as_u64).unwrap_or(u64::MAX);
            let rb = b.get("rank").and_then(Value::as_u64).unwrap_or(u64::MAX);
            ra.cmp(&rb)
        });
    }
    merged_any
}

fn verification_type_slug(verification: Option<u8>) -> &'static str {
    match verification {
        Some(1) => "call",
        Some(2) => "voice",
        _ => "sms",
    }
}

fn prices_cache_key(service: &str, verification: Option<u8>) -> String {
    match verification {
        Some(1) => format!("{service}:call"),
        Some(2) => format!("{service}:voice"),
        _ => service.to_owned(),
    }
}

#[derive(Clone, Debug)]
struct OperatorDeliverability {
    code: String,
    rate: f64,
    share: Option<f64>,
}

#[derive(Clone, Debug)]
struct CountryDeliverability {
    rate: f64,
    operators: Vec<OperatorDeliverability>,
}

fn parse_v1_deliverability_map(val: &Value, service: &str) -> HashMap<i64, CountryDeliverability> {
    let mut out = HashMap::new();
    let Some(entries) = val
        .get("data")
        .and_then(|d| d.get(service))
        .and_then(Value::as_array)
    else {
        return out;
    };
    for item in entries {
        let Some(cid) = item.get("country").and_then(parse_i64_val) else {
            continue;
        };
        let Some(rate) = parse_f64_value(item.get("successRate")) else {
            continue;
        };
        let mut operators = Vec::new();
        if let Some(ops) = item.get("operators").and_then(Value::as_array) {
            for op in ops {
                let Some(code) = op
                    .get("code")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let Some(op_rate) = parse_f64_value(op.get("successRate")) else {
                    continue;
                };
                let share = parse_f64_value(op.get("share"));
                operators.push(OperatorDeliverability {
                    code: code.to_owned(),
                    rate: (op_rate * 100.0).round() / 100.0,
                    share: share.map(|s| (s * 100.0).round() / 100.0),
                });
            }
            operators.sort_by(|a, b| {
                b.rate
                    .total_cmp(&a.rate)
                    .then_with(|| b.share.unwrap_or(-1.0).total_cmp(&a.share.unwrap_or(-1.0)))
            });
        }
        out.insert(
            cid,
            CountryDeliverability {
                rate: (rate * 100.0).round() / 100.0,
                operators,
            },
        );
    }
    out
}

async fn fetch_v1_deliverability(
    client: &reqwest::Client,
    cfg: &Config,
    service: &str,
    country: Option<i64>,
) -> HashMap<i64, CountryDeliverability> {
    let country_str = country.map(|c| c.to_string());
    let mut query: Vec<(&str, &str)> = vec![
        ("services[]", service),
        ("interval", "24"),
        ("successCount", "medium"),
        ("size", "25"),
        ("withOperators", "true"),
    ];
    if let Some(ref cid) = country_str {
        query.push(("countries[]", cid.as_str()));
    }
    let medium = match request_rest_v1_get(client, cfg, "/stats/deliverability", &query).await {
        Ok(Some(val)) => parse_v1_deliverability_map(&val, service),
        _ => HashMap::new(),
    };
    if !medium.is_empty() {
        return medium;
    }
    // 部分冷门业务在 medium（>=50 笔成功）无样本时，退回 low 统计以保留参考信号。
    let mut low_query: Vec<(&str, &str)> = vec![
        ("services[]", service),
        ("interval", "24"),
        ("successCount", "low"),
        ("size", "25"),
        ("withOperators", "true"),
    ];
    if let Some(ref cid) = country_str {
        low_query.push(("countries[]", cid.as_str()));
    }
    match request_rest_v1_get(client, cfg, "/stats/deliverability", &low_query).await {
        Ok(Some(val)) => parse_v1_deliverability_map(&val, service),
        _ => HashMap::new(),
    }
}

fn parse_v1_country_order(val: &Value, key: &str, service: &str) -> HashMap<i64, usize> {
    let mut map = HashMap::new();
    let Some(arr) = val
        .get("meta")
        .and_then(|m| m.get("order"))
        .and_then(|o| o.get(key))
        .and_then(|k| k.get("countries"))
        .and_then(|c| c.get(service))
        .and_then(Value::as_array)
    else {
        return map;
    };
    for (idx, item) in arr.iter().enumerate() {
        if let Some(cid) = parse_i64_val(item) {
            map.entry(cid).or_insert(idx);
        }
    }
    map
}

fn parse_v1_activation_offers(
    offers_val: &Value,
    service: &str,
    deliverability: &HashMap<i64, CountryDeliverability>,
    country_map: &HashMap<i64, &Country>,
) -> Vec<Value> {
    let Some(service_map) = offers_val
        .get("data")
        .and_then(|d| d.get(service))
        .and_then(Value::as_object)
    else {
        return vec![];
    };
    let deliv_order = parse_v1_country_order(offers_val, "deliverability", service);
    let popular_order = parse_v1_country_order(offers_val, "rate", service);

    let mut rows: Vec<(Value, Option<f64>, usize, usize, u64, f64)> =
        Vec::with_capacity(service_map.len());

    for (country_key, offer) in service_map {
        let Ok(country_id) = country_key.parse::<i64>() else {
            continue;
        };
        let counts = offer.get("counts");
        let count = counts
            .and_then(|c| c.get("total"))
            .and_then(parse_u64_val)
            .unwrap_or(0);
        let physical_count = counts
            .and_then(|c| c.get("physical"))
            .and_then(parse_u64_val);
        let default_price_count = counts
            .and_then(|c| c.get("defaultPrice"))
            .and_then(parse_u64_val)
            .unwrap_or(0);

        let prices = offer.get("prices");
        let default_price = prices.and_then(|p| parse_f64_value(p.get("default")));
        let retail_price = prices.and_then(|p| parse_f64_value(p.get("retail")));
        let min_price = prices.and_then(|p| parse_f64_value(p.get("min")));
        let price_tiers = parse_free_price_tiers(offer.get("map"));
        let lowest_tier_price = price_tiers
            .first()
            .and_then(|t| parse_f64_value(t.get("price")));

        // 若标准价池有库存，优先展示标准参考价；标准价池缺货时展示实际可买最低档位价。
        let Some(effective_price) = (if default_price_count > 0 {
            default_price
                .or(lowest_tier_price)
                .or(retail_price)
                .or(min_price)
        } else {
            lowest_tier_price
                .or(default_price)
                .or(retail_price)
                .or(min_price)
        }) else {
            continue;
        };

        let deliv_entry = deliverability.get(&country_id);
        let rate = deliv_entry.map(|d| d.rate);
        let operators_json: Vec<Value> = deliv_entry
            .map(|d| {
                d.operators
                    .iter()
                    .map(|op| {
                        json!({
                            "code": op.code,
                            "rate": op.rate,
                            "share": op.share,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let deliv_rank = deliv_order.get(&country_id).copied().unwrap_or(usize::MAX);
        let pop_rank = popular_order
            .get(&country_id)
            .copied()
            .unwrap_or(usize::MAX);
        let (country_name, country_eng) = country_labels(country_map, country_id);

        let mut row = json!({
            "countryId": country_id,
            "countryName": country_name,
            "countryEng": country_eng,
            "price": effective_price,
            "defaultPrice": default_price,
            "retailPrice": retail_price,
            "count": count,
            "physicalCount": physical_count,
            "defaultPriceCount": default_price_count,
            "rank": 0,
            "rate": rate,
            "operators": operators_json,
            "priceTiers": price_tiers,
        });
        if pop_rank != usize::MAX {
            row["popularRank"] = json!(pop_rank);
        }
        rows.push((row, rate, deliv_rank, pop_rank, count, effective_price));
    }

    // 成本敏感的质量分组排序（默认推荐优先控制在 1 美元以内，避免高价小库存号池排到默认首位）：
    // 0: 官方实测到达率 >= 15% 且单价 <= $1.00（按到达率降序）
    // 1: 官方 deliverability 质量榜内、无低到达率负样本且单价 <= $1.00（按质量榜顺序）
    // 2: 官方实测到达率 >= 15% 但单价 > $1.00（按到达率降序）
    // 3: 官方 deliverability 质量榜内、无低到达率负样本但单价 > $1.00
    // 4: 官方实测到达率 < 15%（压后避免误选低收码国家）
    // 5: 其余国家（1 美元以内优先 > 热门榜顺序 > 余量降序 > 价格升序）
    const RECOMMENDED_MAX_PRICE_USD: f64 = 1.0;
    let quality_bucket = |rate: Option<f64>, deliv_rank: usize, price: f64| -> u8 {
        let within_budget = price <= RECOMMENDED_MAX_PRICE_USD;
        match rate {
            Some(r) if r >= 15.0 && within_budget => 0,
            None if deliv_rank != usize::MAX && within_budget => 1,
            Some(r) if r >= 15.0 => 2,
            None if deliv_rank != usize::MAX => 3,
            Some(_) => 4,
            None => 5,
        }
    };
    rows.sort_by(|a, b| {
        let ba = quality_bucket(a.1, a.2, a.5);
        let bb = quality_bucket(b.1, b.2, b.5);
        ba.cmp(&bb)
            .then_with(|| match ba {
                0 | 2 | 4 => b.1.unwrap_or(-1.0).total_cmp(&a.1.unwrap_or(-1.0)),
                1 | 3 => a.2.cmp(&b.2),
                _ => (b.5 <= RECOMMENDED_MAX_PRICE_USD)
                    .cmp(&(a.5 <= RECOMMENDED_MAX_PRICE_USD))
                    .then_with(|| a.3.cmp(&b.3)),
            })
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| a.5.total_cmp(&b.5))
    });

    rows.into_iter()
        .enumerate()
        .map(|(idx, (mut row, _, _, _, _, _))| {
            row["rank"] = json!(idx);
            row
        })
        .collect()
}

fn cached_operator_deliverability(
    root: &Path,
    base_url: &str,
    service: &str,
    country_id: i64,
) -> HashMap<String, (f64, Option<f64>)> {
    let mut map = HashMap::new();
    let Ok(Some(cache)) = load_prices_cache(root) else {
        return map;
    };
    if cache.base_url != base_url {
        return map;
    }
    let Some(entry) = cache.services.get(service) else {
        return map;
    };
    let Some(row) = entry
        .items
        .iter()
        .find(|item| item.get("countryId").and_then(parse_i64_val) == Some(country_id))
    else {
        return map;
    };
    if let Some(ops) = row.get("operators").and_then(Value::as_array) {
        for op in ops {
            let Some(code) = op.get("code").and_then(Value::as_str) else {
                continue;
            };
            let Some(rate) = parse_f64_value(op.get("rate")) else {
                continue;
            };
            let share = parse_f64_value(op.get("share"));
            map.insert(code.to_ascii_lowercase(), (rate, share));
        }
    }
    map
}

async fn fetch_country_operator_offers(
    client: &reqwest::Client,
    root: &Path,
    cfg: &Config,
    service: &str,
    country_id: i64,
    verification: Option<u8>,
) -> Result<Option<Value>, String> {
    let ver_type = verification_type_slug(verification);
    let path = format!(
        "/activations/offers/{ver_type}/services/{service}/countries/{country_id}/operators"
    );
    let offers_opt = match request_rest_v1_get(client, cfg, &path, &[]).await {
        Ok(opt) => opt,
        Err(err) if err.contains("API 密钥无效") => return Err(err),
        Err(_) => return Ok(None),
    };
    let Some(offers_val) = offers_opt else {
        return Ok(None);
    };
    let Some(op_map) = offers_val
        .get("data")
        .and_then(|d| d.get("operators"))
        .and_then(Value::as_object)
    else {
        return Ok(None);
    };

    let base = effective_base_url(cfg);
    let mut op_rates = cached_operator_deliverability(root, &base, service, country_id);
    if op_rates.is_empty() {
        let deliv = fetch_v1_deliverability(client, cfg, service, Some(country_id)).await;
        if let Some(country_deliv) = deliv.get(&country_id) {
            for op in &country_deliv.operators {
                op_rates.insert(op.code.to_ascii_lowercase(), (op.rate, op.share));
            }
        }
    }

    struct OperatorOfferRow {
        item: Value,
        rate: Option<f64>,
        share: Option<f64>,
        price: Option<f64>,
        total: u64,
        lower: String,
    }

    let mut entries: Vec<OperatorOfferRow> = Vec::new();
    for (op_code, variants_val) in op_map {
        let Some(variants) = variants_val.as_array() else {
            continue;
        };
        let Some(act) = variants
            .iter()
            .find(|v| v.get("subtype").and_then(parse_i64_val) == Some(1))
            .or_else(|| {
                variants
                    .iter()
                    .find(|v| v.get("subtype").and_then(parse_i64_val) != Some(2))
            })
        else {
            continue;
        };
        let counts = act.get("counts");
        let total = counts
            .and_then(|c| c.get("total"))
            .and_then(parse_u64_val)
            .unwrap_or(0);
        if total == 0 {
            continue;
        }
        let default_price_count = counts
            .and_then(|c| c.get("defaultPrice"))
            .and_then(parse_u64_val)
            .unwrap_or(0);
        let prices = act.get("prices");
        let default_price = prices.and_then(|p| parse_f64_value(p.get("default")));
        let retail_price = prices.and_then(|p| parse_f64_value(p.get("retail")));
        let min_price = prices.and_then(|p| parse_f64_value(p.get("min")));
        let price_tiers = parse_free_price_tiers(act.get("map"));
        let lowest_tier_price = price_tiers
            .first()
            .and_then(|t| parse_f64_value(t.get("price")));
        let effective_price = if default_price_count > 0 {
            default_price
                .or(lowest_tier_price)
                .or(retail_price)
                .or(min_price)
        } else {
            lowest_tier_price
                .or(default_price)
                .or(retail_price)
                .or(min_price)
        };
        let lower = op_code.to_ascii_lowercase();
        let (rate, share) = op_rates
            .get(&lower)
            .copied()
            .map(|(r, s)| (Some(r), s))
            .unwrap_or((None, None));
        let item = json!({
            "code": op_code,
            "count": total,
            "defaultPriceCount": default_price_count,
            "price": effective_price,
            "retailPrice": retail_price,
            "rate": rate,
            "share": share,
            "priceTiers": price_tiers,
        });
        entries.push(OperatorOfferRow {
            item,
            rate,
            share,
            price: effective_price,
            total,
            lower,
        });
    }

    // 运营商排序兼顾到达率与 1 美元预算：
    // 0: 有到达率且单价 <= $1.00；1: 有到达率但单价 > $1.00；2: 无到达率（any 优先，1 美元以内优先，余量降序）。
    const OP_BUDGET_USD: f64 = 1.0;
    let op_bucket = |row: &OperatorOfferRow| -> u8 {
        let affordable = row.price.map(|p| p <= OP_BUDGET_USD).unwrap_or(true);
        match (row.rate.is_some(), affordable) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        }
    };
    entries.sort_by(|a, b| {
        let ba = op_bucket(a);
        let bb = op_bucket(b);
        ba.cmp(&bb)
            .then_with(|| b.rate.unwrap_or(-1.0).total_cmp(&a.rate.unwrap_or(-1.0)))
            .then_with(|| b.share.unwrap_or(-1.0).total_cmp(&a.share.unwrap_or(-1.0)))
            .then_with(|| {
                let a_any = a.rate.is_none() && a.lower == "any";
                let b_any = b.rate.is_none() && b.lower == "any";
                b_any.cmp(&a_any)
            })
            .then_with(|| {
                let a_aff = a.price.map(|p| p <= OP_BUDGET_USD).unwrap_or(true);
                let b_aff = b.price.map(|p| p <= OP_BUDGET_USD).unwrap_or(true);
                b_aff.cmp(&a_aff)
            })
            .then_with(|| b.total.cmp(&a.total))
            .then_with(|| a.lower.cmp(&b.lower))
    });

    // 若最高到达率运营商价格明显偏高（>= 2 倍），而同国 1 美元内存在到达率相差 <= 10 个百分点且余量充足（>= 20）的运营商，
    // 默认推荐性价比更稳的运营商并将其置顶，避免点进低价国家时默认价突然暴涨。
    if let Some(top_idx) = entries
        .iter()
        .position(|e| e.rate.is_some() && e.price.map(|p| p <= OP_BUDGET_USD).unwrap_or(true))
    {
        if let (Some(top_rate), Some(top_price)) = (entries[top_idx].rate, entries[top_idx].price) {
            if let Some(better_idx) =
                entries
                    .iter()
                    .enumerate()
                    .skip(top_idx + 1)
                    .find_map(|(idx, cand)| {
                        let cand_rate = cand.rate?;
                        let cand_price = cand.price?;
                        if cand_price <= OP_BUDGET_USD
                            && cand.total >= 20
                            && cand_rate >= top_rate - 10.0
                            && cand_price <= top_price * 0.5
                        {
                            Some(idx)
                        } else {
                            None
                        }
                    })
            {
                let promoted = entries.remove(better_idx);
                entries.insert(0, promoted);
            }
        }
    }

    let recommended = entries
        .first()
        .and_then(|first| {
            let affordable = first.price.map(|p| p <= OP_BUDGET_USD).unwrap_or(true);
            if first.rate.is_some() && affordable {
                first.item["code"].as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_else(|| "any".to_owned());

    let operator_codes: Vec<String> = entries
        .iter()
        .filter_map(|e| e.item["code"].as_str())
        .filter(|c| !c.eq_ignore_ascii_case("any"))
        .map(str::to_owned)
        .collect();
    let operator_offers: Vec<Value> = entries.into_iter().map(|e| e.item).collect();

    Ok(Some(json!({
        "country": country_id,
        "service": service,
        "operators": operator_codes,
        "operatorOffers": operator_offers,
        "recommendedOperator": recommended,
    })))
}

async fn fetch_activation_prices(
    client: &reqwest::Client,
    root: &Path,
    cfg: &Config,
    service: &str,
    verification: Option<u8>,
    force: bool,
    country_map: &HashMap<i64, &Country>,
) -> Result<ActivationPricesResult, String> {
    let base = effective_base_url(cfg);
    let now = now_ts();
    let cache_key = prices_cache_key(service, verification);
    let mut cache = load_prices_cache(root)
        .ok()
        .flatten()
        .filter(|c| c.base_url == base)
        .unwrap_or_else(|| PricesCache {
            version: 1,
            base_url: base.clone(),
            top_countries_rate_limited_until: 0,
            services: HashMap::new(),
        });

    let cached_entry = cache.services.get(&cache_key).cloned();
    if !force {
        if let Some(ref entry) = cached_entry {
            if entry.has_tiers
                && !entry.items.is_empty()
                && (now - entry.fetched_at) < PRICES_FRESH_TTL_SECS
            {
                return Ok(ActivationPricesResult {
                    items: entry.items.clone(),
                    cached: true,
                    tiers_degraded: false,
                    retry_after_secs: None,
                });
            }
        }
    }

    // 优先使用 HeroSMS 官方 REST API v1（自带实时到达率、质量排序与完整价格池，且不触发旧接口 429）。
    if api_v1_base_url(cfg).is_some() {
        let ver_type = verification_type_slug(verification);
        let offers_path = format!("/activations/offers/{ver_type}");
        let offers_query = [("services", service)];
        let (offers_res, deliv_map) = tokio::join!(
            request_rest_v1_get(client, cfg, &offers_path, &offers_query),
            fetch_v1_deliverability(client, cfg, service, None)
        );
        match offers_res {
            Ok(Some(offers_val)) => {
                let rows =
                    parse_v1_activation_offers(&offers_val, service, &deliv_map, country_map);
                if !rows.is_empty() {
                    let has_tiers = rows_have_tiers(&rows);
                    cache.version = 1;
                    cache.base_url = base;
                    cache.top_countries_rate_limited_until = 0;
                    cache.services.insert(
                        cache_key,
                        ServicePricesCacheEntry {
                            fetched_at: now,
                            has_tiers,
                            items: rows.clone(),
                        },
                    );
                    prune_prices_cache(&mut cache);
                    let _ = save_prices_cache(root, &cache);
                    return Ok(ActivationPricesResult {
                        items: rows,
                        cached: false,
                        tiers_degraded: false,
                        retry_after_secs: None,
                    });
                }
            }
            Err(err) if err.contains("API 密钥无效") || err.contains("Cloudflare") => {
                return Err(err);
            }
            Ok(None) | Err(_) => {}
        }
    }

    let mut rate_limit_retry: Option<u64> = None;
    let in_cooldown = cache.top_countries_rate_limited_until > now;

    if in_cooldown {
        let remaining =
            u64::try_from((cache.top_countries_rate_limited_until - now).max(1)).unwrap_or(1);
        rate_limit_retry = Some(remaining);
    } else {
        match request_top_countries_raw(client, cfg, service).await {
            Ok(text) => {
                let rows = parse_top_countries_prices(&text, country_map).unwrap_or_default();
                if !rows.is_empty() {
                    let has_tiers = rows_have_tiers(&rows);
                    cache.version = 1;
                    cache.base_url = base;
                    cache.top_countries_rate_limited_until = 0;
                    let keep_existing_tiered = !has_tiers
                        && cached_entry
                            .as_ref()
                            .is_some_and(|e| e.has_tiers && !e.items.is_empty());
                    if !keep_existing_tiered {
                        cache.services.insert(
                            cache_key,
                            ServicePricesCacheEntry {
                                fetched_at: now,
                                has_tiers,
                                items: rows.clone(),
                            },
                        );
                        prune_prices_cache(&mut cache);
                    }
                    let _ = save_prices_cache(root, &cache);
                    return Ok(ActivationPricesResult {
                        items: rows,
                        cached: false,
                        tiers_degraded: false,
                        retry_after_secs: None,
                    });
                }
            }
            Err(TopCountriesError::RateLimited { retry_after_secs }) => {
                cache.version = 1;
                cache.base_url = base;
                cache.top_countries_rate_limited_until =
                    now + i64::try_from(retry_after_secs).unwrap_or(35);
                let _ = save_prices_cache(root, &cache);
                rate_limit_retry = Some(retry_after_secs);
            }
            Err(TopCountriesError::Other) => {}
        }
    }

    let recent_tiered = cached_entry.as_ref().filter(|entry| {
        entry.has_tiers
            && !entry.items.is_empty()
            && (now - entry.fetched_at) <= PRICES_TIER_MERGE_TTL_SECS
    });

    match request_text(
        client,
        cfg,
        &[("action", "getPrices"), ("service", service)],
    )
    .await
    {
        Ok(prices_raw) => {
            let mut rows = parse_get_prices(&prices_raw, service, country_map)?;
            if let Some(entry) = recent_tiered {
                merge_cached_tiers_into_rows(&mut rows, &entry.items);
            }
            let has_tiers = rows_have_tiers(&rows);
            let degraded = rate_limit_retry.is_some() && !has_tiers;
            Ok(ActivationPricesResult {
                items: rows,
                cached: false,
                tiers_degraded: degraded,
                retry_after_secs: if degraded { rate_limit_retry } else { None },
            })
        }
        Err(err) => {
            if let Some(entry) = recent_tiered {
                Ok(ActivationPricesResult {
                    items: entry.items.clone(),
                    cached: true,
                    tiers_degraded: false,
                    retry_after_secs: None,
                })
            } else {
                Err(err)
            }
        }
    }
}

fn parse_free_price_tiers(raw_map: Option<&Value>) -> Vec<Value> {
    let Some(obj) = raw_map.and_then(Value::as_object) else {
        return vec![];
    };
    let mut entries: Vec<(f64, String, u64)> = Vec::with_capacity(obj.len());
    for (price_key, count_val) in obj {
        let trimmed_key = price_key.trim();
        let Ok(price_num) = trimmed_key.parse::<f64>() else {
            continue;
        };
        if !price_num.is_finite() || price_num <= 0.0 {
            continue;
        }
        let Some(count) = parse_u64_val(count_val) else {
            continue;
        };
        if count == 0 {
            continue;
        }
        entries.push((price_num, trimmed_key.to_owned(), count));
    }
    if entries.is_empty() {
        return vec![];
    }
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));

    // 合并数值完全相等的重复键，取较大数量。
    let mut deduped: Vec<(f64, String, u64)> = Vec::with_capacity(entries.len());
    for (price_num, price_raw, count) in entries {
        if let Some(last) = deduped.last_mut() {
            if (last.0 - price_num).abs() < 1e-9 {
                if count > last.2 {
                    last.1 = price_raw;
                    last.2 = count;
                }
                continue;
            }
        }
        deduped.push((price_num, price_raw, count));
    }

    // HeroSMS 的 freePriceMap 数值为价格 <= key 的累计余量（单调非递减）；
    // 若兼容代理返回的是每档独立余量（非单调），则自动按独立余量累加处理。
    let is_cumulative = deduped.windows(2).all(|pair| pair[1].2 >= pair[0].2);
    let mut tiers = Vec::with_capacity(deduped.len());
    let mut running: u64 = 0;
    for (price_num, price_raw, raw_count) in deduped {
        let (tier_count, cumulative_count) = if is_cumulative {
            let delta = raw_count.saturating_sub(running);
            running = raw_count;
            (delta, raw_count)
        } else {
            running = running.saturating_add(raw_count);
            (raw_count, running)
        };
        if tier_count == 0 {
            continue;
        }
        tiers.push(json!({
            "price": price_num,
            "priceRaw": price_raw,
            "count": tier_count,
            "cumulativeCount": cumulative_count,
        }));
    }
    tiers
}

fn parse_top_countries_prices(
    raw: &str,
    country_map: &HashMap<i64, &Country>,
) -> Result<Vec<Value>, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value = serde_json::from_str(trimmed).map_err(|_| "无法解析价格列表".to_string())?;
    check_json_error(&val)?;
    let entries: Vec<&Value> = if let Some(arr) = val.as_array() {
        arr.iter().collect()
    } else if let Some(obj) = val.as_object() {
        let mut pairs: Vec<((usize, &str), &Value)> = obj
            .iter()
            .map(|(k, v)| ((k.parse::<usize>().unwrap_or(usize::MAX), k.as_str()), v))
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        pairs.into_iter().map(|(_, v)| v).collect()
    } else {
        return Ok(vec![]);
    };

    let mut rows = Vec::new();
    for (idx, item) in entries.into_iter().enumerate() {
        let Some(country_id) = item
            .get("country")
            .or_else(|| item.get("countryId"))
            .and_then(parse_i64_val)
        else {
            continue;
        };
        let count = item.get("count").and_then(parse_u64_val).unwrap_or(0);
        let Some(price) = parse_f64_value(item.get("price"))
            .or_else(|| parse_f64_value(item.get("retail_price")))
            .or_else(|| parse_f64_value(item.get("cost")))
        else {
            continue;
        };
        let retail_price = parse_f64_value(item.get("retail_price"));
        let rate = parse_f64_value(item.get("rate"));
        let price_tiers = parse_free_price_tiers(item.get("freePriceMap"));
        let (country_name, country_eng) = country_labels(country_map, country_id);
        rows.push(json!({
            "countryId": country_id,
            "countryName": country_name,
            "countryEng": country_eng,
            "price": price,
            "retailPrice": retail_price,
            "count": count,
            "rank": idx,
            "rate": rate,
            "priceTiers": price_tiers,
        }));
    }
    Ok(rows)
}

fn parse_get_prices(
    raw: &str,
    service: &str,
    country_map: &HashMap<i64, &Country>,
) -> Result<Vec<Value>, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value = serde_json::from_str(trimmed).map_err(|_| "无法解析价格列表".to_string())?;
    check_json_error(&val)?;
    let Some(obj) = val.as_object() else {
        return Ok(vec![]);
    };
    let mut rows = Vec::new();
    for (country_key, services_val) in obj {
        let Ok(country_id) = country_key.parse::<i64>() else {
            continue;
        };
        let Some(info) = services_val.get(service) else {
            continue;
        };
        let Some(price) =
            parse_f64_value(info.get("cost")).or_else(|| parse_f64_value(info.get("price")))
        else {
            continue;
        };
        let count = info.get("count").and_then(parse_u64_val).unwrap_or(0);
        let physical_count = info.get("physicalCount").and_then(parse_u64_val);
        let rate = parse_f64_value(info.get("rate"));
        let price_tiers = parse_free_price_tiers(info.get("freePriceMap"));
        let (country_name, country_eng) = country_labels(country_map, country_id);
        rows.push(json!({
            "countryId": country_id,
            "countryName": country_name,
            "countryEng": country_eng,
            "price": price,
            "retailPrice": Value::Null,
            "count": count,
            "physicalCount": physical_count,
            "rank": 0,
            "rate": rate,
            "priceTiers": price_tiers,
        }));
    }
    rows.sort_by(|a, b| {
        let pa = a["price"].as_f64().unwrap_or(f64::INFINITY);
        let pb = b["price"].as_f64().unwrap_or(f64::INFINITY);
        pa.total_cmp(&pb)
            .then_with(|| b["count"].as_u64().cmp(&a["count"].as_u64()))
    });
    for (idx, row) in rows.iter_mut().enumerate() {
        row["rank"] = json!(idx);
    }
    Ok(rows)
}

fn format_price_param(value: f64) -> String {
    let formatted = format!("{value:.4}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[allow(clippy::too_many_arguments)]
async fn request_activation_number(
    client: &reqwest::Client,
    cfg: &Config,
    service: &str,
    country: i64,
    max_price: Option<f64>,
    max_price_raw: Option<&str>,
    fixed_price: bool,
    operator: Option<&str>,
    verification: Option<u8>,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Value, String> {
    if let Some(ver_code) = verification.filter(|&v| v == 1 || v == 2) {
        let ver_type = if ver_code == 1 { "call" } else { "voice" };
        let mut body = json!({
            "service": service,
            "country": country,
            "verificationType": ver_type,
            "amount": 1,
        });
        if let Some(mp) = max_price {
            body["maxPrice"] = json!(mp);
            if fixed_price {
                body["fixedPrice"] = json!(true);
            }
        }
        if let Some(op) = operator {
            body["operator"] = json!(op);
        }
        if let Some(v1_val) = request_rest_v1_post(client, cfg, "/activations", &body).await? {
            let entry = v1_val
                .get("data")
                .and_then(|d| d.as_array().and_then(|arr| arr.first()).or(Some(d)))
                .or_else(|| v1_val.as_array().and_then(|arr| arr.first()))
                .unwrap_or(&v1_val);
            if let (Some(id), Some(phone)) = (
                parse_id_field(entry, "activationId").or_else(|| parse_id_field(entry, "id")),
                parse_id_field(entry, "phoneNumber").or_else(|| parse_id_field(entry, "phone")),
            ) {
                let cost = parse_f64_value(entry.get("activationCost"))
                    .or_else(|| parse_f64_value(entry.get("cost")));
                let can_retry = entry
                    .get("canGetAnotherSms")
                    .and_then(parse_boolish)
                    .unwrap_or(true);
                let created = entry
                    .get("activationTime")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(now_iso);
                let expires_at = entry
                    .get("activationEndTime")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        (chrono::Utc::now() + chrono::Duration::minutes(20))
                            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                    });
                let resolved_country = entry
                    .get("countryCode")
                    .and_then(parse_i64_val)
                    .unwrap_or(country);
                let (country_name, _) = country_labels(country_map, resolved_country);
                let service_name = resolve_service_name(service_map, service);
                let op = entry
                    .get("activationOperator")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| operator.map(str::to_owned));
                return Ok(json!({
                    "id": id,
                    "phone": phone,
                    "service": service,
                    "serviceName": service_name,
                    "countryId": resolved_country,
                    "countryName": country_name,
                    "cost": cost,
                    "operator": op,
                    "canRetry": can_retry,
                    "status": "waiting",
                    "code": Value::Null,
                    "smsText": Value::Null,
                    "codes": [],
                    "createdAt": created,
                    "expiresAt": expires_at,
                }));
            }
        }
    }

    let country_str = country.to_string();
    let max_price_str = max_price.map(|v| {
        max_price_raw
            .map(str::to_owned)
            .unwrap_or_else(|| format_price_param(v))
    });
    let verification_str = verification.map(|v| v.to_string());
    let mut params: Vec<(&str, &str)> = vec![
        ("action", "getNumberV2"),
        ("service", service),
        ("country", country_str.as_str()),
    ];
    if let Some(ref mp) = max_price_str {
        params.push(("maxPrice", mp.as_str()));
        if fixed_price {
            params.push(("fixedPrice", "true"));
        }
    }
    if let Some(op) = operator {
        params.push(("operator", op));
    }
    if let Some(ref ver) = verification_str {
        params.push(("verification", ver.as_str()));
    }

    let raw = request_text(client, cfg, &params).await?;
    let trimmed = raw.trim();
    if trimmed == "BAD_ACTION" {
        params[0] = ("action", "getNumber");
        let legacy = request_text(client, cfg, &params).await?;
        return parse_legacy_get_number(&legacy, service, country, country_map, service_map);
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    if let Some(rest) = trimmed.strip_prefix("ACCESS_NUMBER:") {
        return parse_legacy_get_number(
            &format!("ACCESS_NUMBER:{rest}"),
            service,
            country,
            country_map,
            service_map,
        );
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析取号结果：{trimmed}"))?;
    check_json_error(&val)?;

    let id = parse_id_field(&val, "activationId")
        .or_else(|| parse_id_field(&val, "id"))
        .ok_or("取号返回缺少订单编号")?;
    let phone = parse_id_field(&val, "phoneNumber")
        .or_else(|| parse_id_field(&val, "phone"))
        .ok_or("取号返回缺少手机号")?;
    let cost = parse_f64_value(val.get("activationCost"));
    let can_retry = val
        .get("canGetAnotherSms")
        .and_then(parse_boolish)
        .unwrap_or(true);
    let created = val
        .get("activationTime")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(now_iso);
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(20))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let resolved_country = val
        .get("countryCode")
        .and_then(parse_i64_val)
        .unwrap_or(country);
    let (country_name, _) = country_labels(country_map, resolved_country);
    let service_name = resolve_service_name(service_map, service);
    let op = val
        .get("activationOperator")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| operator.map(str::to_owned));

    Ok(json!({
        "id": id,
        "phone": phone,
        "service": service,
        "serviceName": service_name,
        "countryId": resolved_country,
        "countryName": country_name,
        "cost": cost,
        "operator": op,
        "canRetry": can_retry,
        "status": "waiting",
        "code": Value::Null,
        "smsText": Value::Null,
        "codes": [],
        "createdAt": created,
        "expiresAt": expires_at,
    }))
}

fn parse_legacy_get_number(
    raw: &str,
    service: &str,
    country: i64,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Value, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let rest = trimmed
        .strip_prefix("ACCESS_NUMBER:")
        .ok_or_else(|| format!("无法解析取号结果：{trimmed}"))?;
    let (id, phone) = rest
        .split_once(':')
        .ok_or_else(|| format!("无法解析取号结果：{trimmed}"))?;
    let (country_name, _) = country_labels(country_map, country);
    let service_name = resolve_service_name(service_map, service);
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(20))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    Ok(json!({
        "id": id.trim(),
        "phone": phone.trim(),
        "service": service,
        "serviceName": service_name,
        "countryId": country,
        "countryName": country_name,
        "cost": Value::Null,
        "operator": Value::Null,
        "canRetry": true,
        "status": "waiting",
        "code": Value::Null,
        "smsText": Value::Null,
        "codes": [],
        "createdAt": now_iso(),
        "expiresAt": expires_at,
    }))
}

async fn fetch_active_activations(
    client: &reqwest::Client,
    cfg: &Config,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Vec<Value>, String> {
    let raw = request_text(client, cfg, &[("action", "getActiveActivations")]).await?;
    let trimmed = raw.trim();
    if trimmed == "NO_ACTIVATIONS" || trimmed.is_empty() {
        return Ok(vec![]);
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析进行中接码列表".to_string())?;
    if val.get("status").and_then(Value::as_str) == Some("error")
        && val
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|m| m.eq_ignore_ascii_case("NO_ACTIVATIONS"))
    {
        return Ok(vec![]);
    }
    check_json_error(&val)?;

    let list = val
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| val.get("activeActivations").and_then(Value::as_array))
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for item in list {
        // HeroSMS 统一返回一次性接码（subtype=1）和长租（subtype=2）；接码列表仅保留非长租项。
        if item.get("subtype").and_then(parse_i64_val) == Some(2) {
            continue;
        }
        let Some(id) =
            parse_id_field(&item, "activationId").or_else(|| parse_id_field(&item, "id"))
        else {
            continue;
        };
        let phone = parse_id_field(&item, "phoneNumber")
            .or_else(|| parse_id_field(&item, "phone"))
            .unwrap_or_default();
        let service = item
            .get("serviceCode")
            .or_else(|| item.get("service"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let country_id = item.get("countryCode").and_then(parse_i64_val);
        let country_name = country_id
            .map(|cid| country_labels(country_map, cid).0)
            .or_else(|| {
                item.get("countryName")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let service_name = resolve_service_name(service_map, &service);
        let cost = parse_f64_value(item.get("activationCost"));
        let codes = extract_string_list(item.get("smsCode"));
        let texts = extract_string_list(item.get("smsText"));
        let latest_code = codes.last().cloned();
        let latest_text = texts.last().cloned();
        let raw_status = item
            .get("activationStatus")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let status = match raw_status {
            "3" => "waiting_retry",
            "6" => "finished",
            "8" => "canceled",
            _ if latest_code.is_some() => "received",
            _ => "waiting",
        };
        let can_retry = item
            .get("canGetAnotherSms")
            .and_then(parse_boolish)
            .unwrap_or(true);
        let created_at = item
            .get("activationTime")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        out.push(json!({
            "id": id,
            "phone": phone,
            "service": service,
            "serviceName": service_name,
            "countryId": country_id,
            "countryName": country_name,
            "cost": cost,
            "operator": item.get("activationOperator").and_then(Value::as_str),
            "canRetry": can_retry,
            "status": status,
            "code": latest_code,
            "smsText": latest_text,
            "codes": codes,
            "createdAt": created_at,
            "expiresAt": Value::Null,
        }));
    }
    Ok(out)
}

async fn poll_activation_status(
    client: &reqwest::Client,
    cfg: &Config,
    id: &str,
) -> Result<Value, String> {
    let raw = request_text(client, cfg, &[("action", "getStatusV2"), ("id", id)]).await?;
    let trimmed = raw.trim();
    if trimmed == "BAD_ACTION" {
        let legacy = request_text(client, cfg, &[("action", "getStatus"), ("id", id)]).await?;
        return parse_activation_status_text(id, &legacy);
    }
    if trimmed.starts_with('{') {
        let val: Value =
            serde_json::from_str(trimmed).map_err(|_| format!("无法解析验证码状态：{trimmed}"))?;
        check_json_error(&val)?;
        let mut codes: Vec<String> = Vec::new();
        let mut sms_text: Option<String> = None;
        let mut date_time: Option<String> = None;

        if let Some(sms_arr) = val.get("sms").and_then(Value::as_array) {
            for entry in sms_arr {
                if let Some(s) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let extracted = extract_otp_code(s).unwrap_or_else(|| s.to_owned());
                    if !codes.contains(&extracted) {
                        codes.push(extracted);
                    }
                    sms_text = Some(s.to_owned());
                } else if entry.is_object() {
                    if let Some(c) = parse_id_field(entry, "code").filter(|s| !s.is_empty()) {
                        if !codes.contains(&c) {
                            codes.push(c);
                        }
                    } else if let Some(txt) = entry.get("text").and_then(Value::as_str) {
                        if let Some(c) = extract_otp_code(txt) {
                            if !codes.contains(&c) {
                                codes.push(c);
                            }
                        }
                    }
                    if let Some(txt) = entry.get("text").and_then(Value::as_str) {
                        sms_text = Some(txt.to_owned());
                    }
                    if let Some(dt) = entry.get("dateTime").and_then(Value::as_str) {
                        date_time = Some(dt.to_owned());
                    }
                }
            }
        } else if let Some(sms_obj) = val.get("sms").filter(|v| v.is_object()) {
            if let Some(c) = parse_id_field(sms_obj, "code").filter(|s| !s.is_empty()) {
                codes.push(c);
            }
            sms_text = sms_obj
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned);
            date_time = sms_obj
                .get("dateTime")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }

        if codes.is_empty() {
            if let Some(call) = val.get("call").filter(|v| v.is_object()) {
                if let Some(c) = parse_id_field(call, "code").filter(|s| !s.is_empty()) {
                    codes.push(c);
                }
            }
        }

        let code = codes.last().cloned();
        let status = if code.is_some() {
            "received"
        } else {
            "waiting"
        };
        return Ok(json!({
            "id": id,
            "status": status,
            "code": code,
            "codes": codes,
            "smsText": sms_text,
            "dateTime": date_time,
            "raw": trimmed,
        }));
    }
    parse_activation_status_text(id, trimmed)
}

fn parse_activation_status_text(id: &str, raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    if trimmed == "STATUS_WAIT_CODE" {
        return Ok(json!({
            "id": id,
            "status": "waiting",
            "code": Value::Null,
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    if trimmed == "STATUS_WAIT_RESEND" {
        return Ok(json!({
            "id": id,
            "status": "waiting_retry",
            "code": Value::Null,
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    if let Some(prev) = trimmed.strip_prefix("STATUS_WAIT_RETRY:") {
        let code = prev.trim();
        return Ok(json!({
            "id": id,
            "status": "waiting_retry",
            "code": if code.is_empty() { Value::Null } else { json!(code) },
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    if let Some(code) = trimmed.strip_prefix("STATUS_OK:") {
        return Ok(json!({
            "id": id,
            "status": "received",
            "code": code.trim(),
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    if trimmed == "STATUS_CANCEL" {
        return Ok(json!({
            "id": id,
            "status": "canceled",
            "code": Value::Null,
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    if trimmed == "STATUS_FINISH" {
        return Ok(json!({
            "id": id,
            "status": "finished",
            "code": Value::Null,
            "smsText": Value::Null,
            "dateTime": Value::Null,
            "raw": trimmed,
        }));
    }
    Err(format!("未识别的接码状态：{trimmed}"))
}

// ---------- 租号协议 ----------

async fn fetch_rent_catalog(
    client: &reqwest::Client,
    cfg: &Config,
    hours: u32,
    country: Option<i64>,
    operator: Option<&str>,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Value, String> {
    let time_str = hours.to_string();
    let country_str = country.map(|c| c.to_string());
    let mut params: Vec<(&str, &str)> = vec![
        ("action", "getRentServicesAndCountries"),
        ("duration", time_str.as_str()),
        ("time", time_str.as_str()),
    ];
    if let Some(ref c) = country_str {
        params.push(("country", c.as_str()));
    }
    if let Some(op) = operator {
        params.push(("operator", op));
    }

    let raw = request_text(client, cfg, &params).await?;
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析租号目录与报价".to_string())?;
    check_json_error(&val)?;

    let mut country_ids: Vec<i64> = Vec::new();
    if let Some(arr) = val.get("countries").and_then(Value::as_array) {
        for item in arr {
            if let Some(cid) = parse_i64_val(item) {
                if !country_ids.contains(&cid) {
                    country_ids.push(cid);
                }
            }
        }
    } else if let Some(obj) = val.get("countries").and_then(Value::as_object) {
        for v in obj.values() {
            if let Some(cid) = parse_i64_val(v) {
                if !country_ids.contains(&cid) {
                    country_ids.push(cid);
                }
            }
        }
    }
    country_ids.sort_unstable();
    let countries: Vec<Value> = country_ids
        .iter()
        .map(|cid| {
            let (name, eng) = country_labels(country_map, *cid);
            json!({ "id": cid, "name": name, "eng": eng })
        })
        .collect();

    let mut operators: Vec<String> = Vec::new();
    if let Some(arr) = val.get("operators").and_then(Value::as_array) {
        for v in arr {
            if let Some(op) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !operators.iter().any(|x| x == op) {
                    operators.push(op.to_owned());
                }
            }
        }
    } else if let Some(obj) = val.get("operators").and_then(Value::as_object) {
        for v in obj.values() {
            if let Some(op) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !operators.iter().any(|x| x == op) {
                    operators.push(op.to_owned());
                }
            }
        }
    }

    let mut services: Vec<Value> = Vec::new();
    if let Some(obj) = val.get("services").and_then(Value::as_object) {
        for (code, info) in obj {
            let Some(cost) =
                parse_f64_value(info.get("cost")).or_else(|| parse_f64_value(info.get("price")))
            else {
                continue;
            };
            let quant = info
                .get("quantity")
                .or_else(|| info.get("quant"))
                .or_else(|| info.get("count"))
                .and_then(parse_u64_val)
                .unwrap_or(0);
            let retail_cost = parse_f64_value(info.get("retail_price"))
                .or_else(|| parse_f64_value(info.get("retail_cost")));
            let name = resolve_service_name(service_map, code);
            services.push(json!({
                "code": code,
                "name": name,
                "cost": cost,
                "retailCost": retail_cost,
                "quant": quant,
            }));
        }
    }
    services.sort_by(|a, b| {
        let a_full = a["code"].as_str() == Some("full");
        let b_full = b["code"].as_str() == Some("full");
        b_full.cmp(&a_full).then_with(|| {
            let pa = a["cost"].as_f64().unwrap_or(f64::INFINITY);
            let pb = b["cost"].as_f64().unwrap_or(f64::INFINITY);
            pa.total_cmp(&pb)
        })
    });

    let selected_country = country.or_else(|| country_ids.first().copied());
    Ok(json!({
        "time": hours,
        "selectedCountry": selected_country,
        "countries": countries,
        "operators": operators,
        "services": services,
    }))
}

#[allow(clippy::too_many_arguments)]
async fn request_rent_number(
    client: &reqwest::Client,
    cfg: &Config,
    service: &str,
    country: i64,
    hours: u32,
    operator: Option<&str>,
    expected_cost: Option<f64>,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Value, String> {
    let country_str = country.to_string();
    let time_str = hours.to_string();
    let mut params: Vec<(&str, &str)> = vec![
        ("action", "getRentNumber"),
        ("service", service),
        ("country", country_str.as_str()),
        ("duration", time_str.as_str()),
        ("time", time_str.as_str()),
    ];
    if let Some(op) = operator {
        params.push(("operator", op));
    }
    let raw = request_text(client, cfg, &params).await?;
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析租号结果：{trimmed}"))?;
    check_json_error(&val)?;

    let phone_obj = val.get("phone").unwrap_or(&val);
    let id = parse_id_field(phone_obj, "activationId")
        .or_else(|| parse_id_field(phone_obj, "id"))
        .ok_or("租号返回缺少订单编号")?;
    let phone = parse_id_field(phone_obj, "phoneNumber")
        .or_else(|| parse_id_field(phone_obj, "number"))
        .or_else(|| parse_id_field(phone_obj, "phone"))
        .ok_or("租号返回缺少手机号")?;
    let end_date = phone_obj
        .get("activationEndTime")
        .or_else(|| phone_obj.get("endDate"))
        .or_else(|| phone_obj.get("end_date"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let cost = parse_f64_value(phone_obj.get("activationCost")).or(expected_cost);
    let (country_name, _) = country_labels(country_map, country);
    let service_name = resolve_service_name(service_map, service);
    Ok(json!({
        "id": id,
        "phone": phone,
        "service": service,
        "serviceName": service_name,
        "countryId": country,
        "countryName": country_name,
        "operator": operator.unwrap_or("any"),
        "endDate": end_date,
        "cost": cost,
        "status": "active",
        "rentHours": hours,
        "createdAt": now_iso(),
    }))
}

async fn fetch_rent_list(
    client: &reqwest::Client,
    cfg: &Config,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Vec<Value>, String> {
    // HeroSMS 统一通过 getActiveActivations 的 data 数组返回进行中的租赁（subtype=2），不提供 getRentList。
    if let Ok(active_raw) = request_text(client, cfg, &[("action", "getActiveActivations")]).await {
        if let Ok(val) = serde_json::from_str::<Value>(active_raw.trim()) {
            if let Some(arr) = val.get("data").and_then(Value::as_array) {
                let mut rents = Vec::new();
                for item in arr {
                    if item.get("subtype").and_then(parse_i64_val) != Some(2) {
                        continue;
                    }
                    let Some(id) =
                        parse_id_field(item, "activationId").or_else(|| parse_id_field(item, "id"))
                    else {
                        continue;
                    };
                    let phone = parse_id_field(item, "phoneNumber")
                        .or_else(|| parse_id_field(item, "phone"))
                        .unwrap_or_default();
                    let service = item
                        .get("serviceCode")
                        .or_else(|| item.get("service"))
                        .and_then(Value::as_str)
                        .unwrap_or("full")
                        .to_owned();
                    let end_date = item
                        .get("activationEndTime")
                        .or_else(|| item.get("endDate"))
                        .or_else(|| item.get("end_date"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let country_id = item
                        .get("countryCode")
                        .or_else(|| item.get("country"))
                        .and_then(parse_i64_val);
                    let country_name = country_id
                        .map(|cid| country_labels(country_map, cid).0)
                        .unwrap_or_default();
                    let service_name = resolve_service_name(service_map, &service);
                    let operator = item
                        .get("activationOperator")
                        .or_else(|| item.get("operator"))
                        .and_then(Value::as_str)
                        .unwrap_or("any");
                    rents.push(json!({
                        "id": id,
                        "phone": phone,
                        "service": service,
                        "serviceName": service_name,
                        "countryId": country_id,
                        "countryName": country_name,
                        "operator": operator,
                        "endDate": end_date,
                        "status": "active",
                    }));
                }
                return Ok(rents);
            }
        }
    }

    let raw = request_text(client, cfg, &[("action", "getRentList")]).await?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "NO_NUMBERS" {
        return Ok(vec![]);
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "无法解析已租号码列表".to_string())?;
    if val.get("status").and_then(Value::as_str) == Some("error")
        && val
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|m| m.eq_ignore_ascii_case("NO_NUMBERS"))
    {
        return Ok(vec![]);
    }
    check_json_error(&val)?;

    let source = val.get("values").unwrap_or(&val);
    let entries: Vec<&Value> = if let Some(arr) = source.as_array() {
        arr.iter().collect()
    } else if let Some(obj) = source.as_object() {
        obj.values().collect()
    } else {
        vec![]
    };

    let mut out = Vec::new();
    for item in entries {
        let Some(id) = parse_id_field(item, "id") else {
            continue;
        };
        let phone = parse_id_field(item, "phone")
            .or_else(|| parse_id_field(item, "number"))
            .unwrap_or_default();
        let service = item
            .get("service")
            .and_then(Value::as_str)
            .unwrap_or("full")
            .to_owned();
        let end_date = item
            .get("endDate")
            .or_else(|| item.get("end_date"))
            .or_else(|| item.get("time"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let country_id = item
            .get("country")
            .or_else(|| item.get("countryCode"))
            .and_then(parse_i64_val);
        let country_name = country_id
            .map(|cid| country_labels(country_map, cid).0)
            .unwrap_or_default();
        let service_name = resolve_service_name(service_map, &service);
        let operator = item
            .get("operator")
            .and_then(Value::as_str)
            .unwrap_or("any");
        out.push(json!({
            "id": id,
            "phone": phone,
            "service": service,
            "serviceName": service_name,
            "countryId": country_id,
            "countryName": country_name,
            "operator": operator,
            "endDate": end_date,
            "status": "active",
        }));
    }
    Ok(out)
}

async fn fetch_rent_status(
    client: &reqwest::Client,
    cfg: &Config,
    id: &str,
) -> Result<Value, String> {
    let raw = match request_text(client, cfg, &[("action", "getRentStatus"), ("id", id)]).await {
        Ok(text) if !is_bad_action_response(&text) => text,
        Ok(_) | Err(_) => {
            request_text(
                client,
                cfg,
                &[("action", "getAllSms"), ("id", id), ("size", "50")],
            )
            .await?
        }
    };
    let trimmed = raw.trim();
    if trimmed == "STATUS_WAIT_CODE" {
        return Ok(json!({
            "id": id,
            "status": "active",
            "quantity": 0,
            "messages": [],
        }));
    }
    if trimmed == "STATUS_FINISH" {
        return Ok(json!({
            "id": id,
            "status": "finished",
            "quantity": 0,
            "messages": [],
        }));
    }
    if trimmed == "STATUS_CANCEL" {
        return Ok(json!({
            "id": id,
            "status": "canceled",
            "quantity": 0,
            "messages": [],
        }));
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析租号短信列表：{trimmed}"))?;
    if val.get("status").and_then(Value::as_str) == Some("error") {
        let msg = val
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if msg.eq_ignore_ascii_case("STATUS_WAIT_CODE") {
            return Ok(json!({
                "id": id,
                "status": "active",
                "quantity": 0,
                "messages": [],
            }));
        }
        if msg.eq_ignore_ascii_case("STATUS_FINISH") {
            return Ok(json!({
                "id": id,
                "status": "finished",
                "quantity": 0,
                "messages": [],
            }));
        }
        if msg.eq_ignore_ascii_case("STATUS_CANCEL") {
            return Ok(json!({
                "id": id,
                "status": "canceled",
                "quantity": 0,
                "messages": [],
            }));
        }
    }
    check_json_error(&val)?;

    let mut messages = Vec::new();
    let entries: Vec<&Value> = if let Some(arr) = val.get("data").and_then(Value::as_array) {
        arr.iter().collect()
    } else if let Some(arr) = val.get("values").and_then(Value::as_array) {
        arr.iter().collect()
    } else if let Some(obj) = val.get("values").and_then(Value::as_object) {
        // 按数字索引排序，保证最新或原始顺序稳定。
        let mut keyed: BTreeMap<i64, &Value> = BTreeMap::new();
        let mut extras = Vec::new();
        for (k, v) in obj {
            if let Ok(idx) = k.parse::<i64>() {
                keyed.insert(idx, v);
            } else {
                extras.push(v);
            }
        }
        let mut combined: Vec<&Value> = keyed.into_values().collect();
        combined.extend(extras);
        combined
    } else {
        vec![]
    };

    for (idx, item) in entries.into_iter().enumerate() {
        let msg_id = parse_id_field(item, "id").unwrap_or_else(|| idx.to_string());
        let phone_from = item
            .get("phoneFrom")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let service = item
            .get("service")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let text = item.get("text").and_then(Value::as_str).unwrap_or_default();
        let date = item.get("date").and_then(Value::as_str).unwrap_or_default();
        let extracted = item
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| extract_otp_code(text));
        messages.push(json!({
            "id": msg_id,
            "phoneFrom": phone_from,
            "service": service,
            "text": text,
            "date": date,
            "extractedCode": extracted,
        }));
    }
    let quantity = val
        .get("quantity")
        .and_then(parse_u64_val)
        .unwrap_or(messages.len() as u64);
    Ok(json!({
        "id": id,
        "status": "active",
        "quantity": quantity,
        "messages": messages,
    }))
}

async fn fetch_continue_rent_info(
    client: &reqwest::Client,
    cfg: &Config,
    id: &str,
    hours: u32,
) -> Result<Value, String> {
    let hours_str = hours.to_string();
    let raw = match request_text(
        client,
        cfg,
        &[
            ("action", "continueRentInfo"),
            ("id", id),
            ("hours", hours_str.as_str()),
            ("time", hours_str.as_str()),
        ],
    )
    .await
    {
        Ok(text) if !is_bad_action_response(&text) => text,
        Ok(_) | Err(_) => {
            request_text(client, cfg, &[("action", "prolongOptions"), ("id", id)]).await?
        }
    };
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析续租报价：{trimmed}"))?;
    check_json_error(&val)?;
    let mut price = parse_f64_value(val.get("price")).or_else(|| parse_f64_value(val.get("cost")));
    if price.is_none() {
        let options = val
            .get("data")
            .and_then(Value::as_array)
            .or_else(|| val.as_array());
        if let Some(arr) = options {
            let matched = arr
                .iter()
                .find(|item| {
                    item.get("hours")
                        .or_else(|| item.get("duration"))
                        .and_then(parse_u64_val)
                        == Some(u64::from(hours))
                })
                .or_else(|| arr.first());
            if let Some(item) = matched {
                price = parse_f64_value(item.get("price"))
                    .or_else(|| parse_f64_value(item.get("userPrice")))
                    .or_else(|| parse_f64_value(item.get("cost")));
            }
        }
    }
    let currency = val
        .get("currency")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(json!({
        "id": id,
        "hours": hours,
        "price": price,
        "currency": currency,
    }))
}

async fn request_continue_rent(
    client: &reqwest::Client,
    cfg: &Config,
    id: &str,
    hours: u32,
) -> Result<Value, String> {
    let hours_str = hours.to_string();
    let raw = match request_text(
        client,
        cfg,
        &[
            ("action", "continueRentNumber"),
            ("id", id),
            ("time", hours_str.as_str()),
        ],
    )
    .await
    {
        Ok(text) if !is_bad_action_response(&text) => text,
        Ok(_) | Err(_) => {
            request_post_text(
                client,
                cfg,
                &[
                    ("action", "prolong"),
                    ("id", id),
                    ("duration", hours_str.as_str()),
                ],
            )
            .await?
        }
    };
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析续租结果：{trimmed}"))?;
    check_json_error(&val)?;
    let phone_obj = val.get("phone").unwrap_or(&val);
    let phone = parse_id_field(phone_obj, "phoneNumber")
        .or_else(|| parse_id_field(phone_obj, "number"))
        .or_else(|| parse_id_field(phone_obj, "phone"))
        .unwrap_or_default();
    let end_date = phone_obj
        .get("activationEndTime")
        .or_else(|| phone_obj.get("endDate"))
        .or_else(|| phone_obj.get("end_date"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok(json!({
        "id": id,
        "phone": phone,
        "endDate": end_date,
    }))
}

fn parse_rent_status_change(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    if trimmed.starts_with("ACCESS_") || trimmed.eq_ignore_ascii_case("OK") {
        return Ok(());
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| format!("无法解析租号操作结果：{trimmed}"))?;
    check_json_error(&val)?;
    Ok(())
}

async fn fetch_remote_history(
    client: &reqwest::Client,
    cfg: &Config,
    country_map: &HashMap<i64, &Country>,
    service_map: &HashMap<String, String>,
) -> Result<Vec<HistoryRecord>, String> {
    let raw = request_text(client, cfg, &[("action", "getHistory"), ("limit", "50")]).await?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(vec![]);
    }
    if let Some(mapped) = translate_error_token(trimmed) {
        return Err(mapped);
    }
    let val: Value =
        serde_json::from_str(trimmed).map_err(|_| "平台未返回可解析的历史记录".to_string())?;
    check_json_error(&val)?;

    let list = val
        .as_array()
        .or_else(|| val.get("history").and_then(Value::as_array))
        .or_else(|| val.get("items").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let mut records = Vec::new();
    for item in list {
        let Some(id) =
            parse_id_field(&item, "id").or_else(|| parse_id_field(&item, "activationId"))
        else {
            continue;
        };
        let phone = parse_id_field(&item, "phone")
            .or_else(|| parse_id_field(&item, "phoneNumber"))
            .unwrap_or_default();
        let service = item
            .get("service")
            .or_else(|| item.get("serviceCode"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let country_id = item
            .get("country")
            .or_else(|| item.get("countryCode"))
            .and_then(parse_i64_val);
        let country_name = country_id
            .map(|cid| country_labels(country_map, cid).0)
            .unwrap_or_default();
        let service_name = resolve_service_name(service_map, &service);
        let cost = parse_f64_value(item.get("cost"))
            .or_else(|| parse_f64_value(item.get("activationCost")));
        let codes = extract_string_list(item.get("sms"));
        let code = codes
            .last()
            .cloned()
            .or_else(|| item.get("code").and_then(Value::as_str).map(str::to_owned));
        let raw_status = item
            .get("status")
            .and_then(Value::as_str)
            .or_else(|| item.get("activationStatus").and_then(Value::as_str))
            .unwrap_or_default();
        let status = match raw_status {
            "6" | "finished" | "finish" | "STATUS_FINISH" => "finished",
            "8" | "canceled" | "cancel" | "STATUS_CANCEL" => "canceled",
            _ if code.is_some() => "received",
            _ => "finished",
        };
        let created_at = item
            .get("date")
            .or_else(|| item.get("activationTime"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(now_iso);
        records.push(HistoryRecord {
            id,
            kind: "activation".into(),
            phone,
            service,
            service_name,
            country_id,
            country_name,
            cost,
            status: status.into(),
            code,
            sms_text: item.get("text").and_then(Value::as_str).map(str::to_owned),
            codes,
            created_at: created_at.clone(),
            updated_at: created_at,
            end_date: None,
            operator: None,
            rent_hours: None,
        });
    }
    Ok(records)
}

// ---------- 本地私有存储与历史维护 ----------

fn dir(root: &Path) -> PathBuf {
    root.join("hero-sms")
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err("HeroSMS 存储路径不允许符号链接".into()),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn read_json_file<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    reject_symlink(path)?;
    match fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| "HeroSMS 本地配置文件已损坏".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.to_string()),
    }
}

fn write_private_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path.parent().ok_or("缺少存储目录")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    reject_symlink(parent)?;
    reject_symlink(path)?;

    let mut rand = [0u8; 8];
    getrandom::fill(&mut rand).map_err(|e| e.to_string())?;
    let suffix: String = rand.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = path.with_extension(format!("{suffix}.tmp"));

    let payload = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write_res = options.open(&tmp).and_then(|mut file| {
        file.write_all(&payload)?;
        file.sync_all()
    });
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("无法写入 HeroSMS 本地数据：{err}"));
    }
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt < 7 {
                    std::thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(format!(
        "无法保存 HeroSMS 本地数据：{}",
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}

fn load_config(root: &Path) -> Result<Config, String> {
    read_json_file(&dir(root).join("config.json"))
}

fn save_config(root: &Path, cfg: &Config) -> Result<(), String> {
    write_private_json(&dir(root).join("config.json"), cfg)
}

fn require_key(root: &Path) -> Result<Config, String> {
    let cfg = load_config(root)?;
    if effective_api_key(&cfg).is_empty() {
        return Err("请先在设置中填写 HeroSMS API 密钥".into());
    }
    Ok(cfg)
}

fn config_json(cfg: &Config) -> Value {
    let has_custom = !cfg.api_key.trim().is_empty();
    json!({
        "configured": has_custom,
        "apiKey": cfg.api_key,
        "baseUrl": cfg.base_url,
        "defaultBaseUrl": DEFAULT_BASE_URL,
        "defaultMaxPrice": cfg.default_max_price,
        "recentServices": cfg.recent_services,
    })
}

fn load_catalog_cache(root: &Path) -> Result<Option<CatalogCache>, String> {
    let path = dir(root).join("catalog-cache.json");
    reject_symlink(&path)?;
    match fs::read(&path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn save_catalog_cache(root: &Path, cache: &CatalogCache) -> Result<(), String> {
    write_private_json(&dir(root).join("catalog-cache.json"), cache)
}

fn load_prices_cache(root: &Path) -> Result<Option<PricesCache>, String> {
    let path = dir(root).join("prices-cache.json");
    reject_symlink(&path)?;
    match fs::read(&path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn prune_prices_cache(cache: &mut PricesCache) {
    if cache.services.len() <= MAX_CACHED_PRICE_SERVICES {
        return;
    }
    let mut keys_by_age: Vec<(String, i64)> = cache
        .services
        .iter()
        .map(|(k, v)| (k.clone(), v.fetched_at))
        .collect();
    keys_by_age.sort_by_key(|(_, fetched_at)| *fetched_at);
    let drop_count = cache
        .services
        .len()
        .saturating_sub(MAX_CACHED_PRICE_SERVICES);
    for (key, _) in keys_by_age.into_iter().take(drop_count) {
        cache.services.remove(&key);
    }
}

fn save_prices_cache(root: &Path, cache: &PricesCache) -> Result<(), String> {
    write_private_json(&dir(root).join("prices-cache.json"), cache)
}

fn load_history(root: &Path) -> Result<HistoryFile, String> {
    read_json_file(&dir(root).join("history.json"))
}

fn save_history(root: &Path, history: &HistoryFile) -> Result<(), String> {
    write_private_json(&dir(root).join("history.json"), history)
}

fn upsert_history(root: &Path, record: HistoryRecord) -> Result<(), String> {
    let mut history = load_history(root).unwrap_or_default();
    history.version = 1;
    if let Some(pos) = history
        .items
        .iter()
        .position(|item| item.id == record.id && item.kind == record.kind)
    {
        history.items[pos] = record;
    } else {
        history.items.insert(0, record);
    }
    history.items.truncate(MAX_HISTORY_ITEMS);
    save_history(root, &history)
}

fn merge_remote_history(root: &Path, incoming: HistoryRecord) -> Result<(), String> {
    let mut history = load_history(root).unwrap_or_default();
    history.version = 1;
    if let Some(existing) = history
        .items
        .iter_mut()
        .find(|item| item.id == incoming.id && item.kind == incoming.kind)
    {
        if existing.code.is_none() && incoming.code.is_some() {
            existing.code = incoming.code;
        }
        if existing.sms_text.is_none() && incoming.sms_text.is_some() {
            existing.sms_text = incoming.sms_text;
        }
        if existing.cost.is_none() && incoming.cost.is_some() {
            existing.cost = incoming.cost;
        }
        if existing.status == "waiting" || existing.status == "waiting_retry" {
            existing.status = incoming.status;
        }
    } else {
        history.items.push(incoming);
    }
    history
        .items
        .sort_by(|a, b| b.created_at.cmp(&a.created_at));
    history.items.truncate(MAX_HISTORY_ITEMS);
    save_history(root, &history)
}

fn sync_activation_into_history(root: &Path, item: &Value) {
    let Some(id) = item["id"].as_str() else {
        return;
    };
    let mut history = load_history(root).unwrap_or_default();
    history.version = 1;
    if let Some(existing) = history
        .items
        .iter_mut()
        .find(|row| row.id == id && row.kind == "activation")
    {
        if let Some(status) = item["status"].as_str() {
            existing.status = status.to_owned();
        }
        if let Some(code) = item["code"].as_str() {
            existing.code = Some(code.to_owned());
            if !existing.codes.iter().any(|c| c == code) {
                existing.codes.push(code.to_owned());
            }
        }
        if let Some(text) = item["smsText"].as_str() {
            existing.sms_text = Some(text.to_owned());
        }
        existing.updated_at = now_iso();
    } else {
        let codes = item["codes"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        history.items.insert(
            0,
            HistoryRecord {
                id: id.to_owned(),
                kind: "activation".into(),
                phone: item["phone"].as_str().unwrap_or_default().to_owned(),
                service: item["service"].as_str().unwrap_or_default().to_owned(),
                service_name: item["serviceName"].as_str().unwrap_or_default().to_owned(),
                country_id: item["countryId"].as_i64(),
                country_name: item["countryName"].as_str().unwrap_or_default().to_owned(),
                cost: item["cost"].as_f64(),
                status: item["status"].as_str().unwrap_or("waiting").to_owned(),
                code: item["code"].as_str().map(str::to_owned),
                sms_text: item["smsText"].as_str().map(str::to_owned),
                codes,
                created_at: item["createdAt"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(now_iso),
                updated_at: now_iso(),
                end_date: None,
                operator: item["operator"].as_str().map(str::to_owned),
                rent_hours: None,
            },
        );
    }
    history.items.truncate(MAX_HISTORY_ITEMS);
    let _ = save_history(root, &history);
}

fn update_activation_history_status(
    root: &Path,
    id: &str,
    status: &str,
    code: Option<&str>,
    sms_text: Option<&str>,
) -> Result<(), String> {
    let mut history = load_history(root).unwrap_or_default();
    if let Some(existing) = history
        .items
        .iter_mut()
        .find(|row| row.id == id && row.kind == "activation")
    {
        existing.status = status.to_owned();
        if let Some(c) = code.filter(|s| !s.is_empty()) {
            existing.code = Some(c.to_owned());
            if !existing.codes.iter().any(|x| x == c) {
                existing.codes.push(c.to_owned());
            }
        }
        if let Some(t) = sms_text.filter(|s| !s.is_empty()) {
            existing.sms_text = Some(t.to_owned());
        }
        existing.updated_at = now_iso();
        save_history(root, &history)?;
    }
    Ok(())
}

fn sync_rent_into_history(root: &Path, item: &Value) {
    let Some(id) = item["id"].as_str() else {
        return;
    };
    let mut history = load_history(root).unwrap_or_default();
    history.version = 1;
    if let Some(existing) = history
        .items
        .iter_mut()
        .find(|row| row.id == id && row.kind == "rent")
    {
        if let Some(end) = item["endDate"].as_str().filter(|s| !s.is_empty()) {
            existing.end_date = Some(end.to_owned());
        }
        existing.status = "active".into();
        existing.updated_at = now_iso();
    } else {
        history.items.insert(
            0,
            HistoryRecord {
                id: id.to_owned(),
                kind: "rent".into(),
                phone: item["phone"].as_str().unwrap_or_default().to_owned(),
                service: item["service"].as_str().unwrap_or("full").to_owned(),
                service_name: item["serviceName"].as_str().unwrap_or("全业务").to_owned(),
                country_id: item["countryId"].as_i64(),
                country_name: item["countryName"].as_str().unwrap_or_default().to_owned(),
                cost: item["cost"].as_f64(),
                status: "active".into(),
                code: None,
                sms_text: None,
                codes: vec![],
                created_at: now_iso(),
                updated_at: now_iso(),
                end_date: item["endDate"].as_str().map(str::to_owned),
                operator: item["operator"].as_str().map(str::to_owned),
                rent_hours: None,
            },
        );
    }
    history.items.truncate(MAX_HISTORY_ITEMS);
    let _ = save_history(root, &history);
}

fn update_rent_history(
    root: &Path,
    id: &str,
    status: &str,
    end_date: Option<&str>,
    code: Option<&str>,
    sms_text: Option<&str>,
) -> Result<(), String> {
    let mut history = load_history(root).unwrap_or_default();
    if let Some(existing) = history
        .items
        .iter_mut()
        .find(|row| row.id == id && row.kind == "rent")
    {
        existing.status = status.to_owned();
        if let Some(end) = end_date.filter(|s| !s.is_empty()) {
            existing.end_date = Some(end.to_owned());
        }
        if let Some(c) = code.filter(|s| !s.is_empty()) {
            existing.code = Some(c.to_owned());
            if !existing.codes.iter().any(|x| x == c) {
                existing.codes.push(c.to_owned());
            }
        }
        if let Some(t) = sms_text.filter(|s| !s.is_empty()) {
            existing.sms_text = Some(t.to_owned());
        }
        existing.updated_at = now_iso();
        save_history(root, &history)?;
    }
    Ok(())
}

// ---------- 辅助解析 ----------

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn country_lookup(countries: &[Country]) -> HashMap<i64, &Country> {
    countries.iter().map(|c| (c.id, c)).collect()
}

fn service_lookup(services: &[Service]) -> HashMap<String, String> {
    services
        .iter()
        .map(|s| (s.code.clone(), s.name.clone()))
        .collect()
}

fn country_labels(map: &HashMap<i64, &Country>, id: i64) -> (String, String) {
    if let Some(country) = map.get(&id) {
        (country.name.clone(), country.eng.clone())
    } else {
        (format!("国家 #{id}"), String::new())
    }
}

fn resolve_service_name(map: &HashMap<String, String>, code: &str) -> String {
    if code == "full" {
        return "全业务（任意服务）".into();
    }
    if let Some(name) = map.get(code) {
        return name.clone();
    }
    match code {
        "tg" => "Telegram".into(),
        "dr" => "OpenAI / ChatGPT".into(),
        "go" => "Google".into(),
        "wa" => "WhatsApp".into(),
        "ds" => "Discord".into(),
        "mm" => "Microsoft".into(),
        "tw" => "X (Twitter)".into(),
        "wx" => "Apple".into(),
        "ot" => "其他服务".into(),
        other => other.to_owned(),
    }
}

fn parse_i64_val(val: &Value) -> Option<i64> {
    val.as_i64()
        .or_else(|| val.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn parse_u64_val(val: &Value) -> Option<u64> {
    val.as_u64()
        .or_else(|| val.as_i64().and_then(|i| u64::try_from(i).ok()))
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn parse_i64_field(obj: &Value, key: &str) -> Option<i64> {
    obj.get(key).and_then(parse_i64_val)
}

fn parse_u32_field(obj: &Value, key: &str) -> Option<u32> {
    obj.get(key)
        .and_then(parse_u64_val)
        .and_then(|u| u32::try_from(u).ok())
}

fn parse_id_field(obj: &Value, key: &str) -> Option<String> {
    let val = obj.get(key)?;
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    } else if let Some(n) = val.as_i64() {
        Some(n.to_string())
    } else {
        val.as_u64().map(|n| n.to_string())
    }
}

fn parse_f64_value(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|n| n.is_finite())
}

fn parse_optional_positive_f64(val: Option<&Value>) -> Result<Option<f64>, String> {
    let Some(v) = val else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let parsed = trimmed
            .parse::<f64>()
            .map_err(|_| "最高单价必须是大于 0 的数字")?;
        if !parsed.is_finite() || parsed <= 0.0 {
            return Err("最高单价必须是大于 0 的数字".into());
        }
        return Ok(Some(parsed));
    }
    let Some(num) = v.as_f64() else {
        return Err("最高单价必须是大于 0 的数字".into());
    };
    if !num.is_finite() || num <= 0.0 {
        return Err("最高单价必须是大于 0 的数字".into());
    }
    Ok(Some(num))
}

fn parse_boolish(val: &Value) -> Option<bool> {
    val.as_bool()
        .or_else(|| val.as_i64().map(|n| n != 0))
        .or_else(|| {
            val.as_str()
                .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "1" | "true" | "yes" => Some(true),
                    "0" | "false" | "no" => Some(false),
                    _ => None,
                })
        })
}

fn extract_string_list(val: Option<&Value>) -> Vec<String> {
    let Some(v) = val else {
        return vec![];
    };
    if let Some(arr) = v.as_array() {
        arr.iter()
            .filter_map(|item| {
                item.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| item.as_i64().map(|n| n.to_string()))
            })
            .collect()
    } else if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        vec![s.to_owned()]
    } else if let Some(n) = v.as_i64() {
        vec![n.to_string()]
    } else {
        vec![]
    }
}

/// 从租号短信正文中提取常见 4 至 8 位数字验证码（支持 123-456 形式）。
fn extract_otp_code(text: &str) -> Option<String> {
    static OTP_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = OTP_RE
        .get_or_init(|| regex::Regex::new(r"\b(\d{3}-\d{3}|\d{4,8})\b").expect("valid regex"));
    re.find(text).map(|m| m.as_str().replace('-', ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::Uri, response::IntoResponse, routing::get, Router};

    fn query_map(uri: &Uri) -> HashMap<String, String> {
        reqwest::Url::parse(&format!("http://localhost{uri}"))
            .map(|u| u.query_pairs().into_owned().collect())
            .unwrap_or_default()
    }

    #[test]
    fn redacts_api_key_in_errors_and_urls() {
        let raw = "error sending request for url (https://hero-sms.com/stubs/handler_api.php?api_key=secret-key-999&action=getBalance)";
        let cleaned = redact_key(raw, "secret-key-999");
        assert!(!cleaned.contains("secret-key-999"));
        assert!(cleaned.contains("[redacted]"));
    }

    #[test]
    fn parses_balance_and_error_tokens() {
        assert_eq!(parse_balance("ACCESS_BALANCE:15.75").unwrap(), 15.75);
        assert!(parse_balance("BAD_KEY")
            .unwrap_err()
            .contains("API 密钥无效"));
        assert!(translate_error_token("EARLY_CANCEL_DENIED")
            .unwrap()
            .contains("冷却时间"));
        assert!(translate_error_token("CANT_CANCEL")
            .unwrap()
            .contains("20 分钟"));
    }

    #[test]
    fn detects_cloudflare_challenge_html() {
        let html = "<!DOCTYPE html><html><head><title>Just a moment...</title></head><body>challenges.cloudflare.com</body></html>";
        assert!(looks_like_cloudflare_challenge(
            reqwest::StatusCode::FORBIDDEN,
            html
        ));
        assert!(!looks_like_cloudflare_challenge(
            reqwest::StatusCode::OK,
            "ACCESS_BALANCE:10.00"
        ));
    }

    #[test]
    fn extracts_otp_codes_from_rent_sms() {
        assert_eq!(
            extract_otp_code("Your Telegram code is 582914. Do not share.").as_deref(),
            Some("582914")
        );
        assert_eq!(
            extract_otp_code("Use code 123-456 to sign in").as_deref(),
            Some("123456")
        );
        assert_eq!(extract_otp_code("Welcome aboard!"), None);
    }

    #[tokio::test]
    async fn end_to_end_activation_and_rent_against_mock_server() {
        async fn mock_handler(uri: Uri) -> impl IntoResponse {
            let params = query_map(&uri);
            if params.get("api_key").map(String::as_str) != Some("test-secret-key") {
                return "BAD_KEY".to_owned();
            }
            match params.get("action").map(String::as_str).unwrap_or("") {
                "getBalance" => "ACCESS_BALANCE:42.50".to_owned(),
                "getCountries" => json!({
                    "0": {"id": 0, "chn": "俄罗斯", "eng": "Russia", "visible": 1, "rent": 1, "retry": 1},
                    "187": {"id": 187, "chn": "美国", "eng": "USA", "visible": 1, "rent": 1, "retry": 1}
                })
                .to_string(),
                "getServicesList" => json!({
                    "status": "success",
                    "services": [
                        {"code": "tg", "name": "Telegram"},
                        {"code": "dr", "name": "OpenAI"}
                    ]
                })
                .to_string(),
                "getTopCountriesByService" => json!({
                    "0": {"country": 187, "count": 500, "price": 0.45, "retail_price": 0.50, "rate": 96.4},
                    "1": {"country": 0, "count": 120, "price": 0.25, "rate": 88.2}
                })
                .to_string(),
                "getNumberV2" => json!({
                    "activationId": "9001",
                    "phoneNumber": "12025550199",
                    "activationCost": 0.45,
                    "countryCode": 187,
                    "canGetAnotherSms": true,
                    "activationOperator": "any"
                })
                .to_string(),
                "getStatusV2" => json!({
                    "verificationType": 2,
                    "sms": {
                        "dateTime": "2026-12-02T12:05:00Z",
                        "code": "774129",
                        "text": "Your code is 774129"
                    }
                })
                .to_string(),
                "setStatus" => "ACCESS_ACTIVATION".to_owned(),
                "getActiveActivations" => "NO_ACTIVATIONS".to_owned(),
                "getRentServicesAndCountries" => json!({
                    "countries": {"0": 187, "1": 0},
                    "operators": {"0": "any", "1": "tmobile"},
                    "services": {
                        "full": {"cost": 8.5, "quant": 14},
                        "tg": {"cost": 3.2, "quant": 9}
                    }
                })
                .to_string(),
                "getRentNumber" => json!({
                    "status": "success",
                    "phone": {
                        "id": 88001,
                        "number": "12025550888",
                        "endDate": "2026-12-03 12:00:00"
                    }
                })
                .to_string(),
                "getRentList" => json!({
                    "status": "success",
                    "values": {
                        "0": {
                            "id": 88001,
                            "phone": "12025550888",
                            "service": "full",
                            "endDate": "2026-12-03 12:00:00",
                            "country": 187,
                            "operator": "any"
                        }
                    }
                })
                .to_string(),
                "getRentStatus" => json!({
                    "status": "success",
                    "quantity": "1",
                    "values": {
                        "0": {
                            "id": 501,
                            "phoneFrom": "OpenAI",
                            "service": "dr",
                            "text": "Your OpenAI verification code is 619204",
                            "date": "2026-12-02 12:10:00"
                        }
                    }
                })
                .to_string(),
                "continueRentInfo" => json!({"status": "success", "price": 4.25, "currency": "USD"}).to_string(),
                "continueRentNumber" => json!({
                    "status": "success",
                    "phone": {
                        "id": 88001,
                        "number": "12025550888",
                        "endDate": "2026-12-04 12:00:00"
                    }
                })
                .to_string(),
                "setRentStatus" => json!({"status": "success"}).to_string(),
                _ => "BAD_ACTION".to_owned(),
            }
        }

        let app = Router::new().route("/stubs/handler_api.php", get(mock_handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");

        // 1. 保存配置并查余额与目录
        let saved = call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "test-secret-key", "baseUrl": base_url, "defaultMaxPrice": 1.5}),
        )
        .await
        .unwrap();
        assert_eq!(saved["configured"], true);

        let balance = call_with_client(&client, temp.path(), "getBalance", &Value::Null)
            .await
            .unwrap();
        assert_eq!(balance["balance"], 42.5);

        let catalog = call_with_client(&client, temp.path(), "getCatalog", &json!({"force": true}))
            .await
            .unwrap();
        assert_eq!(catalog["countries"].as_array().unwrap().len(), 2);
        assert_eq!(catalog["services"].as_array().unwrap().len(), 2);

        // 2. 一次性接码完整闭环：查价 -> 取号 -> 轮询收码 -> 完成
        let prices = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "tg"}),
        )
        .await
        .unwrap();
        assert_eq!(prices["items"][0]["countryId"], 187);
        assert_eq!(prices["items"][0]["countryName"], "美国");
        assert_eq!(prices["items"][0]["rank"], 0);
        assert_eq!(prices["items"][0]["rate"], 96.4);
        assert_eq!(prices["items"][1]["countryId"], 0);
        assert_eq!(prices["items"][1]["rank"], 1);

        let order = call_with_client(
            &client,
            temp.path(),
            "requestNumber",
            &json!({"service": "tg", "country": 187}),
        )
        .await
        .unwrap();
        assert_eq!(order["id"], "9001");
        assert_eq!(order["phone"], "12025550199");

        let polled = call_with_client(
            &client,
            temp.path(),
            "pollActivation",
            &json!({"id": "9001"}),
        )
        .await
        .unwrap();
        assert_eq!(polled["status"], "received");
        assert_eq!(polled["code"], "774129");

        let finished = call_with_client(
            &client,
            temp.path(),
            "setActivationStatus",
            &json!({"id": "9001", "status": 6}),
        )
        .await
        .unwrap();
        assert_eq!(finished["status"], "finished");

        // 3. 租号完整闭环：查目录 -> 租号 -> 列表 -> 收短信 -> 续租询价 -> 续租 -> 结束
        let rent_cat = call_with_client(
            &client,
            temp.path(),
            "getRentCatalog",
            &json!({"time": 24, "country": 187}),
        )
        .await
        .unwrap();
        assert_eq!(rent_cat["services"][0]["code"], "full");
        assert_eq!(rent_cat["services"][0]["name"], "全业务（任意服务）");

        let rent = call_with_client(
            &client,
            temp.path(),
            "rentNumber",
            &json!({"service": "full", "country": 187, "time": 24, "cost": 8.5}),
        )
        .await
        .unwrap();
        assert_eq!(rent["id"], "88001");
        assert_eq!(rent["phone"], "12025550888");

        let rents = call_with_client(&client, temp.path(), "listRents", &Value::Null)
            .await
            .unwrap();
        assert_eq!(rents["items"].as_array().unwrap().len(), 1);

        let inbox = call_with_client(
            &client,
            temp.path(),
            "getRentStatus",
            &json!({"id": "88001"}),
        )
        .await
        .unwrap();
        assert_eq!(inbox["messages"][0]["extractedCode"], "619204");

        let quote = call_with_client(
            &client,
            temp.path(),
            "continueRentInfo",
            &json!({"id": "88001", "hours": 24}),
        )
        .await
        .unwrap();
        assert_eq!(quote["price"], 4.25);

        let extended = call_with_client(
            &client,
            temp.path(),
            "continueRentNumber",
            &json!({"id": "88001", "time": 24}),
        )
        .await
        .unwrap();
        assert_eq!(extended["endDate"], "2026-12-04 12:00:00");

        let closed = call_with_client(
            &client,
            temp.path(),
            "setRentStatus",
            &json!({"id": "88001", "status": 1}),
        )
        .await
        .unwrap();
        assert_eq!(closed["status"], "finished");

        // 4. 本地历史记录同时保存接码与租号并可清空
        let history = call_with_client(&client, temp.path(), "getHistory", &Value::Null)
            .await
            .unwrap();
        let rows = history["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .any(|r| r["id"] == "9001" && r["code"] == "774129"));
        assert!(rows
            .iter()
            .any(|r| r["id"] == "88001" && r["kind"] == "rent"));

        server.abort();
    }

    #[tokio::test]
    async fn handles_legacy_fallbacks_and_cloudflare_challenge() {
        async fn legacy_handler(uri: Uri) -> impl IntoResponse {
            let params = query_map(&uri);
            if params.get("api_key").map(String::as_str) == Some("cf-trigger") {
                return (
                    axum::http::StatusCode::FORBIDDEN,
                    "<!DOCTYPE html><html><title>Just a moment...</title>challenges.cloudflare.com</html>",
                )
                    .into_response();
            }
            let body = match params.get("action").map(String::as_str).unwrap_or("") {
                "getCountries" => json!([{"id": 16, "eng": "United Kingdom", "chn": "英国", "visible": 1, "rent": 1}]).to_string(),
                "getServicesList" => json!({"tg": {"name": "Telegram", "enabled": true}}).to_string(),
                "getTopCountriesByService" => "BAD_ACTION".to_owned(),
                "getPrices" => json!({"16": {"tg": {"cost": 0.35, "count": 40}}}).to_string(),
                "getNumberV2" => "BAD_ACTION".to_owned(),
                "getNumber" => "ACCESS_NUMBER:7712:447700900777".to_owned(),
                "getStatusV2" => "BAD_ACTION".to_owned(),
                "getStatus" => "STATUS_OK:482910".to_owned(),
                "setStatus" => "EARLY_CANCEL_DENIED".to_owned(),
                _ => "BAD_ACTION".to_owned(),
            };
            body.into_response()
        }

        let app = Router::new().route("/stubs/handler_api.php", get(legacy_handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");

        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "legacy-key", "baseUrl": base_url}),
        )
        .await
        .unwrap();

        let prices = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "tg"}),
        )
        .await
        .unwrap();
        assert_eq!(prices["items"][0]["countryName"], "英国");
        assert_eq!(prices["items"][0]["price"], 0.35);

        let order = call_with_client(
            &client,
            temp.path(),
            "requestNumber",
            &json!({"service": "tg", "country": 16}),
        )
        .await
        .unwrap();
        assert_eq!(order["id"], "7712");
        assert_eq!(order["phone"], "447700900777");

        let polled = call_with_client(
            &client,
            temp.path(),
            "pollActivation",
            &json!({"id": "7712"}),
        )
        .await
        .unwrap();
        assert_eq!(polled["code"], "482910");

        let cancel_err = call_with_client(
            &client,
            temp.path(),
            "setActivationStatus",
            &json!({"id": "7712", "status": 8}),
        )
        .await
        .unwrap_err();
        assert!(cancel_err.contains("冷却时间"));

        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "cf-trigger", "baseUrl": base_url}),
        )
        .await
        .unwrap();
        let cf_err = call_with_client(&client, temp.path(), "getBalance", &Value::Null)
            .await
            .unwrap_err();
        assert!(cf_err.contains("Cloudflare"));
        assert!(!cf_err.contains("cf-trigger"));

        server.abort();
    }

    #[tokio::test]
    async fn custom_key_config_requires_explicit_user_key_and_clears_cleanly() {
        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();

        let cfg = call_with_client(&client, temp.path(), "getConfig", &Value::Null)
            .await
            .unwrap();
        assert_eq!(cfg["configured"], false);
        assert_eq!(cfg["apiKey"], "");
        assert_eq!(cfg["defaultBaseUrl"], DEFAULT_BASE_URL);
        assert!(require_key(temp.path()).is_err());

        let saved = call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({ "apiKey": "user-custom-key" }),
        )
        .await
        .unwrap();
        assert_eq!(saved["configured"], true);
        assert!(require_key(temp.path()).is_ok());

        let cleared = call_with_client(&client, temp.path(), "clearKey", &Value::Null)
            .await
            .unwrap();
        assert_eq!(cleared["configured"], false);
        assert!(require_key(temp.path()).is_err());
    }

    #[tokio::test]
    async fn list_active_activations_backfills_expires_at_from_local_history() {
        async fn mock_handler(uri: Uri) -> impl IntoResponse {
            let params = query_map(&uri);
            match params.get("action").map(String::as_str).unwrap_or("") {
                "getBalance" => "ACCESS_BALANCE:15.00".to_owned(),
                "getCountries" => {
                    json!({"187": {"id": 187, "eng": "USA", "chn": "美国", "rent": 1}}).to_string()
                }
                "getServicesList" => {
                    json!({"status": "success", "services": [{"code": "dr", "name": "OpenAI"}]})
                        .to_string()
                }
                "getNumberV2" => json!({
                    "activationId": "9102",
                    "phoneNumber": "12025550910",
                    "activationCost": 0.55,
                    "countryCode": 187,
                    "canGetAnotherSms": true
                })
                .to_string(),
                "getActiveActivations" => json!({
                    "status": "success",
                    "activeActivations": [{
                        "activationId": "9102",
                        "phoneNumber": "12025550910",
                        "serviceCode": "dr",
                        "countryCode": 187,
                        "activationCost": 0.55,
                        "activationStatus": "1",
                        "activationTime": "2026-12-16 10:00:00",
                        "canGetAnotherSms": "1",
                        "subtype": 1
                    }]
                })
                .to_string(),
                _ => "BAD_ACTION".to_owned(),
            }
        }

        let app = Router::new().route("/stubs/handler_api.php", get(mock_handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");
        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "expiry-key", "baseUrl": base_url}),
        )
        .await
        .unwrap();

        let order = call_with_client(
            &client,
            temp.path(),
            "requestNumber",
            &json!({"service": "dr", "country": 187}),
        )
        .await
        .unwrap();
        let expected_expiry = order["expiresAt"].as_str().unwrap().to_owned();
        assert!(!expected_expiry.is_empty());

        let active = call_with_client(&client, temp.path(), "listActiveActivations", &Value::Null)
            .await
            .unwrap();
        assert_eq!(active["items"][0]["id"], "9102");
        assert_eq!(active["items"][0]["expiresAt"], expected_expiry);

        server.abort();
    }

    #[test]
    fn parses_cumulative_and_independent_free_price_maps() {
        let cumulative = json!({
            "0.9363": 3178,
            "0.4505": 2685,
            "0.1000": 2136,
            "0.0891": 2136,
            "0.0338": 11
        });
        let tiers = parse_free_price_tiers(Some(&cumulative));
        assert_eq!(tiers.len(), 4);
        assert_eq!(tiers[0]["priceRaw"], "0.0338");
        assert_eq!(tiers[0]["count"], 11);
        assert_eq!(tiers[0]["cumulativeCount"], 11);
        assert_eq!(tiers[1]["priceRaw"], "0.0891");
        assert_eq!(tiers[1]["count"], 2125);
        assert_eq!(tiers[1]["cumulativeCount"], 2136);
        // 0.1000 has 0 incremental stock (2136 - 2136) so it is omitted
        assert_eq!(tiers[2]["priceRaw"], "0.4505");
        assert_eq!(tiers[2]["count"], 549);
        assert_eq!(tiers[3]["priceRaw"], "0.9363");
        assert_eq!(tiers[3]["count"], 493);

        let independent = json!({
            "0.25": 1000,
            "0.50": 200,
            "1.00": 50
        });
        let ind_tiers = parse_free_price_tiers(Some(&independent));
        assert_eq!(ind_tiers.len(), 3);
        assert_eq!(ind_tiers[0]["count"], 1000);
        assert_eq!(ind_tiers[1]["count"], 200);
        assert_eq!(ind_tiers[1]["cumulativeCount"], 1200);
        assert_eq!(ind_tiers[2]["count"], 50);
        assert_eq!(ind_tiers[2]["cumulativeCount"], 1250);
    }

    #[tokio::test]
    async fn forwards_price_tiers_fixed_price_and_operators() {
        use std::sync::{Arc, Mutex};

        let captured: Arc<Mutex<Vec<HashMap<String, String>>>> = Arc::new(Mutex::new(Vec::new()));
        let captured_handler = Arc::clone(&captured);

        let app = Router::new().route(
            "/stubs/handler_api.php",
            get(move |uri: Uri| {
                let captured = Arc::clone(&captured_handler);
                async move {
                    let params = query_map(&uri);
                    if let Ok(mut guard) = captured.lock() {
                        guard.push(params.clone());
                    }
                    match params.get("action").map(String::as_str).unwrap_or("") {
                        "getCountries" => {
                            json!({"187": {"id": 187, "eng": "USA", "chn": "美国", "rent": 1}})
                                .to_string()
                        }
                        "getServicesList" => {
                            json!({"status": "success", "services": [{"code": "dr", "name": "OpenAI"}]})
                                .to_string()
                        }
                        "getOperators" => json!({
                            "status": "success",
                            "countryOperators": {
                                "187": ["any", "physic", "tmobile", "verizon"]
                            }
                        })
                        .to_string(),
                        "getTopCountriesByService" => json!({
                            "0": {
                                "country": 187,
                                "price": 0.2475,
                                "retail_price": 0.715,
                                "count": 1500,
                                "freePriceMap": {
                                    "0.2475": 1000,
                                    "0.5500": 1350,
                                    "0.7570": 1500
                                }
                            }
                        })
                        .to_string(),
                        "getNumberV2" => json!({
                            "activationId": "9201",
                            "phoneNumber": "12025550920",
                            "activationCost": 0.757,
                            "countryCode": 187,
                            "canGetAnotherSms": true,
                            "activationOperator": "physic"
                        })
                        .to_string(),
                        _ => "BAD_ACTION".to_owned(),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");
        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "tier-key", "baseUrl": base_url, "defaultMaxPrice": 1.2}),
        )
        .await
        .unwrap();

        let catalog = call_with_client(&client, temp.path(), "getCatalog", &json!({"force": true}))
            .await
            .unwrap();
        assert_eq!(
            catalog["operatorsByCountry"]["187"],
            json!(["physic", "tmobile", "verizon"])
        );

        let ops = call_with_client(
            &client,
            temp.path(),
            "getOperators",
            &json!({"country": 187}),
        )
        .await
        .unwrap();
        assert_eq!(ops["operators"], json!(["physic", "tmobile", "verizon"]));

        let prices = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr"}),
        )
        .await
        .unwrap();
        let tiers = prices["items"][0]["priceTiers"].as_array().unwrap();
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0]["priceRaw"], "0.2475");
        assert_eq!(tiers[0]["count"], 1000);
        assert_eq!(tiers[1]["priceRaw"], "0.5500");
        assert_eq!(tiers[1]["count"], 350);
        assert_eq!(tiers[2]["priceRaw"], "0.7570");
        assert_eq!(tiers[2]["count"], 150);

        // Fixed tier + operator order
        let order = call_with_client(
            &client,
            temp.path(),
            "requestNumber",
            &json!({
                "service": "dr",
                "country": 187,
                "maxPrice": 0.757,
                "maxPriceRaw": "0.7570",
                "fixedPrice": true,
                "operator": "physic"
            }),
        )
        .await
        .unwrap();
        assert_eq!(order["operator"], "physic");
        assert_eq!(order["cost"], 0.757);

        // Default order with fixedPrice=true but no explicit maxPrice must NOT send fixedPrice
        let _default_order = call_with_client(
            &client,
            temp.path(),
            "requestNumber",
            &json!({
                "service": "dr",
                "country": 187,
                "fixedPrice": true
            }),
        )
        .await
        .unwrap();

        let requests = captured.lock().unwrap();
        let top_req = requests
            .iter()
            .find(|r| r.get("action").map(String::as_str) == Some("getTopCountriesByService"))
            .unwrap();
        assert_eq!(top_req.get("freePrice").map(String::as_str), Some("true"));

        let num_reqs: Vec<_> = requests
            .iter()
            .filter(|r| r.get("action").map(String::as_str) == Some("getNumberV2"))
            .collect();
        assert_eq!(num_reqs.len(), 2);
        assert_eq!(
            num_reqs[0].get("maxPrice").map(String::as_str),
            Some("0.7570")
        );
        assert_eq!(
            num_reqs[0].get("fixedPrice").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            num_reqs[0].get("operator").map(String::as_str),
            Some("physic")
        );

        assert_eq!(num_reqs[1].get("maxPrice").map(String::as_str), Some("1.2"));
        assert_eq!(num_reqs[1].get("fixedPrice"), None);

        server.abort();
    }

    #[tokio::test]
    async fn preserves_cached_price_tiers_when_top_countries_rate_limited() {
        use axum::http::{HeaderValue, StatusCode};
        use axum::response::IntoResponse;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let top_hits = Arc::new(AtomicUsize::new(0));
        let prices_hits = Arc::new(AtomicUsize::new(0));
        let top_hits_handler = Arc::clone(&top_hits);
        let prices_hits_handler = Arc::clone(&prices_hits);

        let app = Router::new().route(
            "/stubs/handler_api.php",
            get(move |uri: Uri| {
                let top_hits = Arc::clone(&top_hits_handler);
                let prices_hits = Arc::clone(&prices_hits_handler);
                async move {
                    let params = query_map(&uri);
                    match params.get("action").map(String::as_str).unwrap_or("") {
                        "getCountries" => {
                            json!({"187": {"id": 187, "eng": "USA", "chn": "美国", "rent": 1}})
                                .to_string()
                                .into_response()
                        }
                        "getServicesList" => {
                            json!({"status": "success", "services": [{"code": "dr", "name": "OpenAI"}]})
                                .to_string()
                                .into_response()
                        }
                        "getOperators" => json!({"status": "success", "countryOperators": {}})
                            .to_string()
                            .into_response(),
                        "getTopCountriesByService" => {
                            let n = top_hits.fetch_add(1, Ordering::SeqCst);
                            if n == 0 {
                                json!({
                                    "0": {
                                        "country": 187,
                                        "price": 0.2475,
                                        "retail_price": 0.715,
                                        "count": 1500,
                                        "freePriceMap": {
                                            "0.2475": 1000,
                                            "0.5500": 1350,
                                            "0.7570": 1500
                                        }
                                    }
                                })
                                .to_string()
                                .into_response()
                            } else {
                                let mut resp = (
                                    StatusCode::TOO_MANY_REQUESTS,
                                    json!({"title": "RATE_LIMIT", "details": ""}).to_string(),
                                )
                                    .into_response();
                                resp.headers_mut().insert(
                                    axum::http::header::RETRY_AFTER,
                                    HeaderValue::from_static("31"),
                                );
                                resp
                            }
                        }
                        "getPrices" => {
                            prices_hits.fetch_add(1, Ordering::SeqCst);
                            json!({
                                "187": {
                                    "dr": {
                                        "cost": 0.25,
                                        "count": 1420
                                    }
                                }
                            })
                            .to_string()
                            .into_response()
                        }
                        _ => "BAD_ACTION".into_response(),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");
        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "tier-key", "baseUrl": base_url}),
        )
        .await
        .unwrap();

        // 1. Initial call gets full tiers and writes disk cache.
        let first = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr"}),
        )
        .await
        .unwrap();
        assert_eq!(first["cached"], false);
        assert_eq!(first["tiersDegraded"], false);
        assert_eq!(first["items"][0]["priceTiers"].as_array().unwrap().len(), 3);
        assert_eq!(top_hits.load(Ordering::SeqCst), 1);

        // 2. Second non-forced call hits fresh cache with 0 upstream calls.
        let second = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr"}),
        )
        .await
        .unwrap();
        assert_eq!(second["cached"], true);
        assert_eq!(
            second["items"][0]["priceTiers"].as_array().unwrap().len(),
            3
        );
        assert_eq!(top_hits.load(Ordering::SeqCst), 1);
        assert_eq!(prices_hits.load(Ordering::SeqCst), 0);

        // 3. Forced refresh triggers 429 -> falls back to getPrices -> merges cached tiers seamlessly.
        let third = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr", "force": true}),
        )
        .await
        .unwrap();
        assert_eq!(top_hits.load(Ordering::SeqCst), 2);
        assert_eq!(prices_hits.load(Ordering::SeqCst), 1);
        assert_eq!(third["tiersDegraded"], false);
        assert_eq!(third["items"][0]["count"], 1420);
        assert_eq!(third["items"][0]["priceTiers"].as_array().unwrap().len(), 3);

        // 4. Subsequent forced call during Retry-After cooldown skips getTopCountriesByService completely.
        let fourth = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr", "force": true}),
        )
        .await
        .unwrap();
        assert_eq!(top_hits.load(Ordering::SeqCst), 2);
        assert_eq!(prices_hits.load(Ordering::SeqCst), 2);
        assert_eq!(fourth["tiersDegraded"], false);
        assert_eq!(
            fourth["items"][0]["priceTiers"].as_array().unwrap().len(),
            3
        );

        server.abort();
    }

    #[tokio::test]
    async fn reports_tiers_degraded_on_cold_429_fallback() {
        use axum::http::{HeaderValue, StatusCode};
        use axum::response::IntoResponse;

        let app = Router::new().route(
            "/stubs/handler_api.php",
            get(move |uri: Uri| async move {
                let params = query_map(&uri);
                match params.get("action").map(String::as_str).unwrap_or("") {
                    "getCountries" => {
                        json!({"187": {"id": 187, "eng": "USA", "chn": "美国", "rent": 1}})
                            .to_string()
                            .into_response()
                    }
                    "getServicesList" => {
                        json!({"status": "success", "services": [{"code": "dr", "name": "OpenAI"}]})
                            .to_string()
                            .into_response()
                    }
                    "getOperators" => json!({"status": "success", "countryOperators": {}})
                        .to_string()
                        .into_response(),
                    "getTopCountriesByService" => {
                        let mut resp = (
                            StatusCode::TOO_MANY_REQUESTS,
                            json!({"title": "RATE_LIMIT", "details": ""}).to_string(),
                        )
                            .into_response();
                        resp.headers_mut().insert(
                            axum::http::header::RETRY_AFTER,
                            HeaderValue::from_static("25"),
                        );
                        resp
                    }
                    "getPrices" => json!({
                        "187": {
                            "dr": {
                                "cost": 0.55,
                                "count": 400
                            }
                        }
                    })
                    .to_string()
                    .into_response(),
                    _ => "BAD_ACTION".into_response(),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");
        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "tier-key", "baseUrl": base_url}),
        )
        .await
        .unwrap();

        let prices = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr"}),
        )
        .await
        .unwrap();
        assert_eq!(prices["tiersDegraded"], true);
        assert_eq!(prices["retryAfterSecs"], 25);
        assert_eq!(prices["items"][0]["count"], 400);
        assert!(prices["items"][0]["priceTiers"]
            .as_array()
            .unwrap()
            .is_empty());

        server.abort();
    }

    #[tokio::test]
    async fn fetches_rest_v1_offers_deliverability_and_operator_offers() {
        use axum::http::HeaderMap;

        let app = Router::new()
            .route(
                "/stubs/handler_api.php",
                get(|uri: Uri| async move {
                    let params = query_map(&uri);
                    match params.get("action").map(String::as_str).unwrap_or("") {
                        "getCountries" => json!({
                            "52": {"id": 52, "eng": "Thailand", "chn": "泰国", "rent": 1},
                            "73": {"id": 73, "eng": "Brazil", "chn": "巴西", "rent": 1},
                            "67": {"id": 67, "eng": "New Zealand", "chn": "新西兰", "rent": 0}
                        })
                        .to_string(),
                        "getServicesList" => {
                            json!({"status": "success", "services": [{"code": "dr", "name": "OpenAI"}]})
                                .to_string()
                        }
                        "getOperators" => json!({"status": "success", "countryOperators": {}}).to_string(),
                        _ => "BAD_ACTION".to_owned(),
                    }
                }),
            )
            .route(
                "/api/v1/activations/offers/sms",
                get(|headers: HeaderMap| async move {
                    assert_eq!(
                        headers.get("authorization").and_then(|v| v.to_str().ok()),
                        Some("ApiKey v1-test-key")
                    );
                    json!({
                        "data": {
                            "dr": {
                                "73": {
                                    "prices": {"default": 0.045, "retail": 0.0585, "min": 0.04},
                                    "counts": {"total": 90000, "physical": 100, "defaultPrice": 500},
                                    "map": {"0.0610": 100, "0.5625": 90000}
                                },
                                "52": {
                                    "prices": {"default": 0.175, "retail": 0.2275, "min": 0.1575},
                                    "counts": {"total": 18000, "physical": 1200, "defaultPrice": 358},
                                    "map": {"0.1575": 358, "0.3220": 17000, "2.1863": 18000}
                                },
                                "182": {
                                    "prices": {"default": 0.35, "retail": 0.45, "min": 0.35},
                                    "counts": {"total": 1500, "physical": 0, "defaultPrice": 500},
                                    "map": {"0.3500": 500, "0.5500": 1500}
                                },
                                "67": {
                                    "prices": {"default": 0.2, "retail": 0.26, "min": 0.18},
                                    "counts": {"total": 13, "physical": 3, "defaultPrice": 0},
                                    "map": {"1.7912": 10, "2.5000": 13}
                                }
                            }
                        },
                        "meta": {
                            "order": {
                                "rate": {"countries": {"dr": [73, 52, 182, 67]}},
                                "deliverability": {"countries": {"dr": ["67", "52", "182", "73"]}}
                            }
                        }
                    })
                    .to_string()
                }),
            )
            .route(
                "/api/v1/stats/deliverability",
                get(|| async move {
                    json!({
                        "data": {
                            "dr": [
                                {
                                    "country": 52,
                                    "successRate": 62.41,
                                    "operators": [
                                        {"code": "ais", "successRate": 77.89, "share": 5.62},
                                        {"code": "truemove", "successRate": 72.88, "share": 61.6},
                                        {"code": "any", "successRate": 44.02, "share": 15.93},
                                        {"code": "dtac", "successRate": 72.01, "share": 8.89}
                                    ]
                                },
                                {
                                    "country": 67,
                                    "successRate": 65.0,
                                    "operators": []
                                },
                                {
                                    "country": 182,
                                    "successRate": 41.0,
                                    "operators": []
                                },
                                {
                                    "country": 73,
                                    "successRate": 8.09,
                                    "operators": []
                                }
                            ]
                        }
                    })
                    .to_string()
                }),
            )
            .route(
                "/api/v1/activations/offers/sms/services/dr/countries/52/operators",
                get(|| async move {
                    json!({
                        "data": {
                            "operators": {
                                "ais": [{
                                    "subtype": 1,
                                    "prices": {"default": 0.617, "retail": 0.8, "min": 0.617},
                                    "counts": {"total": 9, "physical": 9, "defaultPrice": 9},
                                    "map": {"0.6170": 9}
                                }],
                                "truemove": [{
                                    "subtype": 1,
                                    "prices": {"default": 0.175, "retail": 0.2275, "min": 0.1575},
                                    "counts": {"total": 1214, "physical": 1214, "defaultPrice": 358},
                                    "map": {"0.1575": 358, "0.3220": 1214}
                                }],
                                "dtac": [{
                                    "subtype": 1,
                                    "prices": {"default": 0.175, "retail": 0.2275, "min": 0.1575},
                                    "counts": {"total": 0, "physical": 0, "defaultPrice": 0},
                                    "map": {}
                                }],
                                "any": [{
                                    "subtype": 1,
                                    "prices": {"default": 0.175, "retail": 0.2275, "min": 0.1575},
                                    "counts": {"total": 18000, "physical": 1200, "defaultPrice": 358},
                                    "map": {"0.1575": 358, "0.3220": 17000, "2.1863": 18000}
                                }]
                            }
                        }
                    })
                    .to_string()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}/stubs/handler_api.php");
        call_with_client(
            &client,
            temp.path(),
            "saveConfig",
            &json!({"apiKey": "v1-test-key", "baseUrl": base_url}),
        )
        .await
        .unwrap();

        let prices = call_with_client(
            &client,
            temp.path(),
            "getActivationPrices",
            &json!({"service": "dr"}),
        )
        .await
        .unwrap();
        let items = prices["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        // <= $1.00 high-deliverability countries (Thailand 62.41% $0.175, Japan 41% $0.35) rank ahead of
        // > $1.00 NZ (65% $1.7912), while low-rate Brazil (8.09%) stays last.
        assert_eq!(items[0]["countryId"], 52);
        assert_eq!(items[0]["rate"], 62.41);
        assert_eq!(items[0]["price"], 0.175);
        assert_eq!(items[0]["popularRank"], 1);
        assert_eq!(items[1]["countryId"], 182);
        assert_eq!(items[1]["price"], 0.35);
        // NZ has defaultPriceCount=0 so effective price honestly reflects lowest purchasable tier (1.7912)
        assert_eq!(items[2]["countryId"], 67);
        assert_eq!(items[2]["price"], 1.7912);
        assert_eq!(items[3]["countryId"], 73);
        assert_eq!(items[3]["rate"], 8.09);
        assert_eq!(items[3]["popularRank"], 0);

        let ops = call_with_client(
            &client,
            temp.path(),
            "getOperators",
            &json!({"country": 52, "service": "dr"}),
        )
        .await
        .unwrap();
        // dtac has count=0 so it is excluded; truemove (72.88%, $0.175, stock 1214) is promoted ahead of
        // expensive thin-stock ais (77.89%, $0.617, stock 9) and beats any (44.02%).
        assert_eq!(ops["recommendedOperator"], "truemove");
        let op_offers = ops["operatorOffers"].as_array().unwrap();
        assert_eq!(op_offers.len(), 3);
        assert_eq!(op_offers[0]["code"], "truemove");
        assert_eq!(op_offers[0]["rate"], 72.88);
        assert_eq!(op_offers[0]["priceTiers"].as_array().unwrap().len(), 2);
        assert_eq!(op_offers[1]["code"], "ais");
        assert_eq!(op_offers[1]["rate"], 77.89);
        assert_eq!(op_offers[2]["code"], "any");
        assert_eq!(op_offers[2]["rate"], 44.02);

        server.abort();
    }
}
