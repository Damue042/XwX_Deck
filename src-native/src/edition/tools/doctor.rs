//! On-demand local environment health check ("Doctor"):
//! Zero startup overhead; runs only when triggered from Settings -> Diagnostics & Repair.
//! Checks data directory write permissions, Gateway port, proxy env vars, and installed AI clients.
use crate::Shared;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::Path;

fn check_directory_writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("无法创建目录：{e}"))?;
    let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("目录不可写：{e}"))?;
    drop(tmp);
    Ok(())
}

pub(crate) async fn run_check(pilot: &Shared) -> Value {
    let (data_root, trace_active, gateway_port, codex_diag, model_clients) = {
        let state = pilot.lock().await;
        (
            state.data_root(),
            state.active(),
            crate::edition::config::GATEWAY_PORT,
            state.host_codex_candidate_diagnostics(),
            state.host_model_clients(),
        )
    };
    let mut checks: Vec<Value> = Vec::new();

    match check_directory_writable(&data_root) {
        Ok(()) => checks.push(json!({
            "id": "data-dir",
            "label": "本地数据目录权限",
            "status": "ok",
            "detail": "可正常读写",
        })),
        Err(err) => checks.push(json!({
            "id": "data-dir",
            "label": "本地数据目录权限",
            "status": "error",
            "detail": err,
        })),
    }

    let port_status = if trace_active {
        ("ok", format!("Trace 正在运行（默认端口 {gateway_port}）"))
    } else if TcpListener::bind(("127.0.0.1", gateway_port)).is_ok() {
        ("ok", format!("默认端口 {gateway_port} 空闲可用"))
    } else {
        (
            "warn",
            format!("默认端口 {gateway_port} 已被其他进程占用，开启 Trace 时将自动顺延空闲端口"),
        )
    };
    checks.push(json!({
        "id": "gateway-port",
        "label": "本地 Gateway 端口",
        "status": port_status.0,
        "detail": port_status.1,
    }));

    let proxy_vars: Vec<&str> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
    ]
    .into_iter()
    .filter(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
    .collect();
    checks.push(json!({
        "id": "proxy-env",
        "label": "代理环境变量",
        "status": "ok",
        "detail": if proxy_vars.is_empty() {
            "未设置进程代理变量（按系统网络直连）".to_owned()
        } else {
            format!("检测到代理变量：{}", proxy_vars.join(", "))
        },
    }));

    let installed_count = model_clients.len();
    let zero_byte_codex = codex_diag
        .iter()
        .any(|c| c["zeroByteAlias"] == true || c["size"] == 0);
    checks.push(json!({
        "id": "ai-clients",
        "label": "本机 AI 客户端环境",
        "status": if zero_byte_codex { "warn" } else { "ok" },
        "detail": if zero_byte_codex {
            format!("已检测到 {installed_count} 个客户端；发现 0 字节 WindowsApps Codex 别名，登录时将自动回退其他候选")
        } else {
            format!("已检测到 {installed_count} 个可用客户端")
        },
    }));

    let has_error = checks.iter().any(|c| c["status"] == "error");
    let has_warn = checks.iter().any(|c| c["status"] == "warn");
    json!({
        "checkedAt": chrono::Utc::now().to_rfc3339(),
        "overall": if has_error { "error" } else if has_warn { "warn" } else { "ok" },
        "checks": checks,
    })
}
