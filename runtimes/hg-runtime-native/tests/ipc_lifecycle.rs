#[cfg(windows)]
#[tokio::test]
async fn native_executable_full_ipc_lifecycle() {
    use hg_ipc::{
        build_pipe_name, send_request, windows_pipe, IpcCommand, IpcRequest, DEFAULT_IPC_TIMEOUT,
    };
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use uuid::Uuid;

    let exe = env!("CARGO_BIN_EXE_hg-native");
    let temp = tempfile::tempdir().expect("tempdir");
    let pipe = build_pipe_name(&format!("it-{}", Uuid::new_v4().simple())).expect("pipe");

    let mut child = Command::new(exe)
        .arg("--pipe")
        .arg(&pipe)
        .arg("--data-dir")
        .arg(temp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hg-native");

    let mut client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
        .await
        .expect("connect pipe");

    let hello = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Hello {
            client_name: "HG Test Harness".into(),
            client_version: "0.1.0".into(),
        }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("hello");
    assert!(hello.ok);
    let hello_payload = hello.payload.unwrap();
    assert_eq!(hello_payload["runtimeId"], "hg-native");
    assert!(hello_payload["simd"]["activeIsa"].is_string());
    assert!(hello_payload["simd"]["f32Lanes"].as_u64().unwrap() >= 1);

    // Calling START before INITIALIZE must fail cleanly
    let early_start = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Start { profile_id: None }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("early start resp");
    assert!(!early_start.ok);
    assert_eq!(early_start.error_code.as_deref(), Some("NOT_INITIALIZED"));

    let init = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Initialize {
            data_dir: temp.path().to_string_lossy().to_string(),
            profile_id: Some("default".into()),
            session_token: None,
        }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("init");
    assert!(init.ok);

    let info = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::GetRuntimeInfo),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("info");
    assert!(info.ok);
    assert_eq!(info.payload.unwrap()["pid"], child.id());

    let start = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Start {
            profile_id: Some("default".into()),
        }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("start");
    assert!(start.ok);

    let hb = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Heartbeat { seq: 42 }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("hb");
    assert!(hb.ok);
    assert_eq!(hb.payload.unwrap()["seq"], 42);

    let st = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::GetStatus),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("status");
    assert!(st.ok);
    let st_payload = st.payload.unwrap();
    assert_eq!(st_payload["state"], "Running");
    assert_eq!(st_payload["chunkStore"]["ready"], true);
    assert!(st_payload["chunkStore"]["records"].as_u64().unwrap() >= 1);
    assert!(st_payload["telemetry"]["counters"].is_array());
    assert!(st_payload["telemetry"]["timings"]["count"].as_u64().unwrap() >= 1);

    let stop = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Stop),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("stop");
    assert!(stop.ok);

    let sd = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Shutdown),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("shutdown");
    assert!(sd.ok);

    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut exit_status = None;
    while std::time::Instant::now() < deadline {
        if let Some(s) = child.try_wait().expect("try_wait") {
            exit_status = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let final_status = exit_status.unwrap_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        panic!("hg-native did not exit cleanly after SHUTDOWN");
    });
    assert!(final_status.success());
    assert!(temp.path().join("logs").join("hg-native.log").is_file());
}
