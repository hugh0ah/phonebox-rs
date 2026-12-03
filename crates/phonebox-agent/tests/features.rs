use serde_json::Value;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

struct Agent {
    child: Child,
    root: std::path::PathBuf,
    base: String,
}

impl Agent {
    async fn start() -> Agent {
        static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let port = free_port();
        let root = std::env::temp_dir().join(format!(
            "phonebox-features-test-{}-{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();

        let child = Command::new(env!("CARGO_BIN_EXE_phonebox-agent"))
            .args(["--port", &port.to_string()])
            .env("PHONEBOX_CONFIG_DIR", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn agent");

        let base = format!("http://127.0.0.1:{port}");
        let agent = Agent { child, root, base };
        let mut ready = false;
        for _ in 0..40 {
            if request("GET", &format!("{}/api/info", agent.base), None)
                .await
                .0
                == 200
            {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(ready, "agent did not start");
        agent
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        request("GET", &format!("{}{}", self.base, path), None).await
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        request("POST", &format!("{}{}", self.base, path), Some(body)).await
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn request(method: &str, url: &str, body: Option<Value>) -> (u16, Value) {
    let client = reqwest::Client::new();
    let req = match method {
        "POST" => client.post(url).json(&body.unwrap_or(Value::Null)),
        _ => client.get(url),
    };
    match req.send().await {
        Ok(res) => {
            let status = res.status().as_u16();
            let value = res.json::<Value>().await.unwrap_or(Value::Null);
            (status, value)
        }
        Err(_) => (0, Value::Null),
    }
}

#[tokio::test]
async fn profiles_default_to_three_entries() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/profiles").await;
    assert_eq!(status, 200, "profiles status: {body}");
    let profiles = body["profiles"]
        .as_array()
        .expect("profiles must be an array");
    assert_eq!(profiles.len(), 3, "expected three profiles, got {body}");
    let ids: Vec<&str> = profiles.iter().filter_map(|p| p["id"].as_str()).collect();
    assert_eq!(ids, vec!["gaming", "studio", "night"]);
}

#[tokio::test]
async fn profile_apply_rejects_unknown_id() {
    let agent = Agent::start().await;
    let (status, body) = agent
        .post("/api/profiles/apply", serde_json::json!({ "id": "nope" }))
        .await;
    assert_eq!(status, 400, "body: {body}");
}

#[tokio::test]
async fn processes_returns_entries() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/processes").await;
    assert_eq!(status, 200, "processes status: {body}");
    let processes = body["processes"]
        .as_array()
        .expect("processes must be an array");
    assert!(!processes.is_empty(), "processes must not be empty");
    let first = &processes[0];
    assert!(first["pid"].is_u64(), "pid must be numeric, got {first}");
    assert!(
        first["name"].is_string(),
        "name must be present, got {first}"
    );
    assert!(first["cpu"].is_number(), "cpu must be numeric, got {first}");
    assert!(
        first["memMb"].is_number(),
        "memMb must be numeric, got {first}"
    );
}

#[tokio::test]
async fn config_uses_the_phone_envelope() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/config").await;
    assert_eq!(status, 200, "config status: {body}");
    assert!(
        body["version"].is_string(),
        "version must be present, got {body}"
    );
    let config = body["config"]
        .as_object()
        .expect("config must be an object");
    if let Some(pages) = config.get("pages") {
        assert!(
            pages.is_array(),
            "config.pages must be an array when present, got {body}"
        );
    }
}

#[tokio::test]
async fn work_feed_keeps_the_github_widget_shape() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/work").await;
    assert_eq!(status, 200, "work status: {body}");
    let github = body["github"]
        .as_object()
        .expect("github must be an object, not an array");
    assert!(
        github["reviewRequests"].is_array(),
        "reviewRequests must be an array: {body}"
    );
    assert!(
        github["myPrs"].is_array(),
        "myPrs must be an array: {body}"
    );
    assert!(
        github["notifications"].is_u64(),
        "notifications must be numeric: {body}"
    );
}

#[tokio::test]
async fn quotas_use_the_phone_provider_shape() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/quotas").await;
    assert_eq!(status, 200, "quotas status: {body}");
    let providers = body["providers"]
        .as_array()
        .expect("providers must be an array");
    for provider in providers {
        assert!(provider["id"].is_string(), "id must be a string: {provider}");
        assert!(
            provider["limits"].is_array(),
            "limits must be an array: {provider}"
        );
    }
    let (status, approvals) = agent.get("/api/approvals").await;
    assert_eq!(status, 200, "approvals status: {approvals}");
    assert!(
        approvals["items"].is_array(),
        "approvals.items must be an array: {approvals}"
    );
    assert!(
        approvals["now"].is_u64(),
        "approvals.now must be numeric: {approvals}"
    );
}

#[tokio::test]
async fn phone_process_list_is_grouped() {
    let agent = Agent::start().await;
    let (status, body) = agent.get("/api/procs?top=5").await;
    assert_eq!(status, 200, "procs status: {body}");
    assert!(body["total"].is_u64(), "total must be numeric, got {body}");
    assert!(
        body["groupCount"].is_u64(),
        "groupCount must be numeric, got {body}"
    );
    let groups = body["groups"].as_array().expect("groups must be an array");
    assert!(!groups.is_empty(), "groups must not be empty");
    assert!(groups.len() <= 5, "top must cap the groups, got {body}");
    let first = &groups[0];
    for key in ["name", "title"] {
        assert!(first[key].is_string(), "{key} must be a string: {first}");
    }
    for key in ["count"] {
        assert!(first[key].is_u64(), "{key} must be numeric: {first}");
    }
    for key in ["cpu", "memMb"] {
        assert!(first[key].is_number(), "{key} must be numeric: {first}");
    }
}

#[tokio::test]
async fn phone_process_detail_and_kill_validation() {
    let agent = Agent::start().await;
    let (_, list) = agent.get("/api/procs?top=1").await;
    let name = list["groups"][0]["name"]
        .as_str()
        .expect("a process name");
    let (status, detail) = agent
        .get(&format!("/api/procs/detail?name={name}"))
        .await;
    assert_eq!(status, 200, "detail status: {detail}");
    assert_eq!(detail["name"].as_str(), Some(name));
    assert!(
        detail["instances"].is_array(),
        "instances must be an array, got {detail}"
    );
    let (status, body) = agent.post("/api/procs/kill", Value::Null).await;
    assert_eq!(status, 400, "a kill without pid/name must be rejected: {body}");
}

#[tokio::test]
async fn kill_rejects_pid_zero() {
    let agent = Agent::start().await;
    let (status, body) = agent
        .post("/api/processes/kill", serde_json::json!({ "pid": 0 }))
        .await;
    assert_eq!(status, 400, "body: {body}");
}

#[tokio::test]
async fn power_rejects_unknown_action() {
    let agent = Agent::start().await;
    let (status, body) = agent.post("/api/power/explode", Value::Null).await;
    assert_eq!(status, 400, "body: {body}");
}

#[tokio::test]
async fn launch_rejects_missing_directory() {
    let agent = Agent::start().await;
    let (status, body) = agent
        .post(
            "/api/work/launch",
            serde_json::json!({ "tool": "opencode", "directory": "C:\\__phonebox_missing_dir__" }),
        )
        .await;
    assert_eq!(status, 400, "body: {body}");
}
