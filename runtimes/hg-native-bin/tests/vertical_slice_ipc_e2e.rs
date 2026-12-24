//! Live end-to-end IPC integration test executing the complete playable vertical slice
//! through the real compiled `hg-native.exe` process over an authenticated Windows Named Pipe.

#[cfg(windows)]
#[tokio::test]
async fn live_hg_native_ipc_vertical_slice_roundtrip() {
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use hg_ipc::{
        build_pipe_name, generate_session_token, send_request, windows_pipe, IpcCommand,
        IpcRequest, SESSION_TOKEN_ENV_VAR,
    };

    let tmp = tempfile::tempdir().expect("temp dir");
    let exe = env!("CARGO_BIN_EXE_hg-native");
    let pipe = build_pipe_name("phase14-slice").expect("pipe name");
    let token = generate_session_token();

    let mut child = Command::new(exe)
        .args(["--pipe", &pipe, "--data-dir"])
        .arg(tmp.path())
        .env(SESSION_TOKEN_ENV_VAR, &token)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hg-native.exe");

    let timeout = Duration::from_secs(5);
    let mut client = windows_pipe::connect_client(&pipe, timeout)
        .await
        .expect("connect to hg-native pipe");

    let hello = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Hello {
                client_name: "phase14-e2e".to_owned(),
                client_version: "1.0.0".to_owned(),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("hello");
    assert!(hello.ok);

    // 1. Initialize runtime with confined temp dir.
    let init = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::Initialize {
                data_dir: tmp.path().to_string_lossy().into_owned(),
                profile_id: Some("phase14-test".to_owned()),
                session_token: Some(token.clone()),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("init");
    assert!(init.ok, "init failed: {init:?}");

    // 2. Start playable vertical-slice session.
    let created = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::CreateGameSession {
                scene_id: "vertical_slice".to_owned(),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("create session");
    assert!(created.ok, "create session failed: {created:?}");

    // 3. Submit validated player input (move right toward beacon + jump).
    let moved = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::SubmitInput {
                player_id: 1,
                sequence: 1,
                move_x_milli: 800,
                move_z_milli: 0,
                jump: true,
                sprint: false,
                yaw_milli_rad: 0,
                pitch_milli_rad: 0,
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("submit input");
    assert!(moved.ok, "submit input failed: {moved:?}");

    // 4. Advance simulation ticks (physics + entity sync + gameplay + script + frame packet).
    let stepped = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::StepSession { steps: 10 }, token.clone()),
        timeout,
    )
    .await
    .expect("step");
    assert!(stepped.ok, "step failed: {stepped:?}");
    let s_payload = stepped.payload.expect("step payload");
    assert_eq!(s_payload["session"]["framesSubmitted"], 1);
    assert!(s_payload["session"]["simulationTick"].as_u64().unwrap() >= 10);

    // 5. Interact with beacon (player started at x=0, beacon at x=2, range=4.5m).
    let inter = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::TriggerInteract { player_id: 1 }, token.clone()),
        timeout,
    )
    .await
    .expect("interact");
    assert!(inter.ok, "interact failed: {inter:?}");
    let i_payload = inter.payload.expect("interact payload");
    assert_eq!(i_payload["session"]["beaconActivated"], true);
    assert_eq!(i_payload["session"]["rewardItemCount"], 1);

    // 6. Save state atomically.
    let saved = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::SaveSession {
                slot: "slice_save".to_owned(),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("save");
    assert!(saved.ok, "save failed: {saved:?}");

    // 7. Stop session, start fresh session, confirm beacon starts false, then load saved state.
    let stop_s = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::StopGameSession, token.clone()),
        timeout,
    )
    .await
    .expect("stop session");
    assert!(stop_s.ok);

    let fresh = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::CreateGameSession {
                scene_id: "vertical_slice".to_owned(),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("fresh session");
    assert!(fresh.ok);
    assert_eq!(fresh.payload.unwrap()["session"]["beaconActivated"], false);

    let loaded = send_request(
        &mut client,
        &IpcRequest::with_token(
            IpcCommand::LoadSession {
                slot: "slice_save".to_owned(),
            },
            token.clone(),
        ),
        timeout,
    )
    .await
    .expect("load");
    assert!(loaded.ok, "load failed: {loaded:?}");
    assert_eq!(loaded.payload.unwrap()["session"]["beaconActivated"], true);

    // 8. Query snapshot and shut down cleanly.
    let snap = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::GetSessionSnapshot, token.clone()),
        timeout,
    )
    .await
    .expect("snapshot");
    assert!(snap.ok);
    assert_eq!(snap.payload.unwrap()["active"], true);

    let shut = send_request(
        &mut client,
        &IpcRequest::with_token(IpcCommand::Shutdown, token),
        timeout,
    )
    .await
    .expect("shutdown");
    assert!(shut.ok);

    let status = tokio::time::timeout(timeout, async {
        loop {
            if let Some(st) = child.try_wait().expect("try_wait") {
                break st;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("hg-native shutdown timeout");
    assert!(status.success(), "unexpected exit status: {status:?}");
}
