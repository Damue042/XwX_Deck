use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{process::Command, time::timeout};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Simulator {
    id: String,
    name: String,
    os: String,
    state: String,
}

pub(super) fn handles(op: &str) -> bool {
    matches!(
        op,
        "listIosSimulators" | "bootIosSimulator" | "shutdownIosSimulator"
    )
}

async fn simctl(args: &[&str], deadline: Duration) -> Result<Vec<u8>, String> {
    let result = timeout(
        deadline,
        Command::new("/usr/bin/xcrun")
            .arg("simctl")
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| format!("模拟器操作 {} 超时，请重试。", args[0]))?
    .map_err(|error| format!("无法启动 Xcode 模拟器工具：{error}"))?;
    if !result.status.success() {
        let reason = String::from_utf8_lossy(&result.stderr);
        return Err(format!(
            "模拟器操作 {} 失败（{}）：{}",
            args[0],
            result.status,
            reason.trim()
        ));
    }
    Ok(result.stdout)
}

fn rows(data: &Value) -> Result<Vec<Simulator>, String> {
    let devices = data["devices"]
        .as_object()
        .ok_or("Xcode 未返回模拟器列表")?;
    let mut simulators = Vec::new();
    for (runtime, group) in devices {
        let Some(version) = runtime.strip_prefix("com.apple.CoreSimulator.SimRuntime.iOS-") else {
            continue;
        };
        let os = version.replace('-', ".");
        for row in group.as_array().into_iter().flatten() {
            if row["isAvailable"] == false {
                continue;
            }
            let (Some(id), Some(name), Some(state)) = (
                row["udid"].as_str(),
                row["name"].as_str(),
                row["state"].as_str(),
            ) else {
                continue;
            };
            simulators.push(Simulator {
                id: id.into(),
                name: name.into(),
                os: os.clone(),
                state: state.into(),
            });
        }
    }
    simulators.sort_by(|a, b| (&a.name, &a.os, &a.id).cmp(&(&b.name, &b.os, &b.id)));
    Ok(simulators)
}

async fn list() -> Result<Vec<Simulator>, String> {
    let output = simctl(
        &["list", "-j", "devices", "available"],
        Duration::from_secs(12),
    )
    .await?;
    let data =
        serde_json::from_slice(&output).map_err(|error| format!("无法读取模拟器列表：{error}"))?;
    rows(&data)
}

async fn selected(id: &str) -> Result<Simulator, String> {
    list()
        .await?
        .into_iter()
        .find(|row| row.id.eq_ignore_ascii_case(id))
        .ok_or_else(|| "所选 iOS 模拟器不可用。请刷新列表后重试。".into())
}

#[allow(dead_code)]
pub(super) async fn require(id: &str) -> Result<(), String> {
    selected(id).await.map(|_| ())
}

pub(super) async fn call(op: &str, data: &Value) -> Result<Value, String> {
    if op == "listIosSimulators" {
        return Ok(json!(list().await?));
    }
    let device = selected(
        data["device"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("请选择一个 iOS 模拟器")?,
    )
    .await?;
    let (command, desired) = match op {
        "bootIosSimulator" => (vec!["bootstatus", device.id.as_str(), "-b"], "Booted"),
        "shutdownIosSimulator" => (vec!["shutdown", device.id.as_str()], "Shutdown"),
        _ => return Err("未知 iOS 模拟器操作".into()),
    };
    if device.state == desired {
        return Ok(json!(device));
    }
    let result = simctl(&command, Duration::from_secs(120)).await;
    let updated = selected(&device.id).await?;
    if updated.state == desired {
        return Ok(json!(updated));
    }
    result?;
    Err(format!(
        "模拟器当前状态为 {}，请刷新后重试。",
        updated.state
    ))
}
