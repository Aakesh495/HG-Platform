#[cfg(windows)]
#[tokio::test]
async fn native_executable_authenticated_ipc_lifecycle() {
    use hg_ipc::{
        build_pipe_name, generate_session_token, send_request, windows_pipe, IpcCommand,
        IpcRequest, DEFAULT_IPC_TIMEOUT, SESSION_TOKEN_ENV_VAR,
    };
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use uuid::Uuid;

    let exe = env!("CARGO_BIN_EXE_hg-native");
    let temp = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside");
    let pipe = build_pipe_name(&format!("it-{}", Uuid::new_v4().simple())).expect("pipe");
    let token = generate_session_token();

    let mut child = Command::new(exe)
        .arg("--pipe")
        .arg(&pipe)
        .arg("--data-dir")
        .arg(temp.path())
        .env(SESSION_TOKEN_ENV_VAR, &token)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hg-native");

    let mut client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
        .await
        .expect("connect pipe");

    // 1. Missing token must be rejected
    let unauth = send_request(
        &mut client,
        &IpcRequest::new(IpcCommand::Hello {
            client_name: "Rogue".into(),
            client_version: "0.0.1".into(),
        }),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("unauth resp");
    assert!(!unauth.ok);
    assert_eq!(unauth.error_code.as_deref(), Some("MISSING_TOKEN"));

    // 2. Wrong token must be rejected
    let wrong_tok = generate_session_token();
    let bad = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::GetStatus, &wrong_tok),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("bad tok resp");
    assert!(!bad.ok);
    assert_eq!(bad.error_code.as_deref(), Some("INVALID_TOKEN"));

    // 3. Valid authenticated HELLO succeeds
    let hello = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Hello {
                client_name: "HG Test Harness".into(),
                client_version: "0.1.0".into(),
            },
            &token,
        ),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("hello");
    assert!(hello.ok);
    let hello_payload = hello.payload.unwrap();
    assert_eq!(hello_payload["runtimeId"], "hg-native");
    assert!(hello_payload["simd"]["activeIsa"].is_string());
    assert!(hello_payload["simd"]["f32Lanes"].as_u64().unwrap() >= 1);

    // 4. Calling START before INITIALIZE must fail cleanly
    let early_start = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::Start { profile_id: None }, &token),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("early start resp");
    assert!(!early_start.ok);
    assert_eq!(early_start.error_code.as_deref(), Some("NOT_INITIALIZED"));

    // 5. Escaping data_dir outside base root must be rejected
    let escaped_init = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Initialize {
                data_dir: outside.path().to_string_lossy().to_string(),
                profile_id: Some("default".into()),
                session_token: Some(token.clone()),
            },
            &token,
        ),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("escaped init resp");
    assert!(!escaped_init.ok);
    assert_eq!(escaped_init.error_code.as_deref(), Some("PATH_VIOLATION"));

    // 6. Confined INITIALIZE succeeds and activates chunk store probe
    let init = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Initialize {
                data_dir: temp.path().to_string_lossy().to_string(),
                profile_id: Some("default".into()),
                session_token: Some(token.clone()),
            },
            &token,
        ),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("init");
    assert!(init.ok);

    let info = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::GetRuntimeInfo, &token),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("info");
    assert!(info.ok);
    assert_eq!(info.payload.unwrap()["pid"], child.id());

    let start = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Start {
                profile_id: Some("default".into()),
            },
            &token,
        ),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("start");
    assert!(start.ok);

    let hb = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::Heartbeat { seq: 42 }, &token),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("hb");
    assert!(hb.ok);
    assert_eq!(hb.payload.unwrap()["seq"], 42);

    let st = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::GetStatus, &token),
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
    assert!(
        st_payload["telemetry"]["timings"]["count"]
            .as_u64()
            .unwrap()
            >= 1
    );

    let stop = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::Stop, &token),
        DEFAULT_IPC_TIMEOUT,
    )
    .await
    .expect("stop");
    assert!(stop.ok);

    let sd = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::Shutdown, &token),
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

    // Log must exist and must NEVER contain the plaintext session token
    let log_text =
        std::fs::read_to_string(temp.path().join("logs").join("hg-native.log")).expect("read log");
    assert!(!log_text.contains(&token));
}
