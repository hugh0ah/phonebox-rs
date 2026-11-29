use serde_json::Value;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

async fn get(url: &str) -> Option<Value> {
    reqwest::Client::new().get(url).send().await.ok()?.json::<Value>().await.ok()
}

#[tokio::test]
async fn state_reports_real_cpu_gpu_and_ram() {
    let port = free_port();
    let root = std::env::temp_dir().join(format!("phonebox-state-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();

    let mut child: Child = Command::new(env!("CARGO_BIN_EXE_phonebox-agent"))
        .args(["--port", &port.to_string()])
        .env("PHONEBOX_CONFIG_DIR", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn agent");

    let base = format!("http://127.0.0.1:{port}");
    let mut ready = false;
    for _ in 0..40 {
        if get(&format!("{base}/api/info")).await.is_some() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(ready, "agent did not start");

    let state = get(&format!("{base}/api/state")).await.expect("state response");
    let pc = &state["pc"];
    assert!(pc["cpu"].is_number(), "cpu must be numeric, got {pc}");
    assert!(pc["cpu"].as_f64().unwrap_or(0.0) >= 0.0);
    assert!(pc["cpuName"].as_str().unwrap_or("").len() > 3, "cpuName must be present");
    assert!(pc["ramTotalGb"].as_f64().unwrap_or(0.0) > 0.0, "ramTotalGb must be real");
    assert!(pc["ramUsedGb"].as_f64().unwrap_or(0.0) > 0.0, "ramUsedGb must be real");
    assert!(pc["uptimeSec"].as_i64().unwrap_or(0) > 0, "uptimeSec must be real");
    assert!(pc["disks"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "disks must be populated");

    let gpu = &pc["gpu"];
    assert!(!gpu.is_null(), "gpu must be present");
    assert!(gpu["name"].as_str().unwrap_or("").len() > 3, "gpu name must be present");
    assert!(gpu["vramTotal"].as_f64().unwrap_or(0.0) > 0.0, "vramTotal must be real");
    assert!(gpu["util"].is_number(), "gpu util must be numeric");
    assert!(pc["gpus"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "gpus must be populated");

    child.kill().ok();
    child.wait().ok();
    let _ = std::fs::remove_dir_all(&root);
}
