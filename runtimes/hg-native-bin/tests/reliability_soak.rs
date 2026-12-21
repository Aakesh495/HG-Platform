//! Repeatable, isolated native runtime IPC reliability and soak harness.
//!
//! Uses exclusively temporary directories (`tempfile::tempdir()`) and unique Named Pipe names
//! so tests never touch user data or interfere with running launcher instances.

#[cfg(windows)]
mod windows_soak {
    use hg_ipc::{
        build_pipe_name, generate_session_token, send_request, windows_pipe, IpcCommand,
        IpcRequest, DEFAULT_IPC_TIMEOUT, MAX_FRAME_BYTES, SESSION_TOKEN_ENV_VAR,
    };
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    use tokio::io::AsyncWriteExt;
    use uuid::Uuid;

    fn spawn_isolated_native(pipe: &str, data_dir: &std::path::Path, token: &str) -> Child {
        let exe = env!("CARGO_BIN_EXE_hg-native");
        Command::new(exe)
            .arg("--pipe")
            .arg(pipe)
            .arg("--data-dir")
            .arg(data_dir)
            .env(SESSION_TOKEN_ENV_VAR, token)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated hg-native")
    }

    async fn wait_clean_exit(mut child: Child) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().expect("try_wait") {
                assert!(status.success(), "hg-native exited non-zero: {status}");
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("hg-native failed to exit cleanly within 3s");
    }

    async fn full_handshake(
        pipe: &str,
        data_dir: &std::path::Path,
        token: &str,
    ) -> tokio::net::windows::named_pipe::NamedPipeClient {
        let mut client = windows_pipe::connect_client(pipe, DEFAULT_IPC_TIMEOUT)
            .await
            .expect("connect pipe");
        let hello = send_request(
            &mut client,
            &IpcRequest::with_token(
                IpcCommand::Hello {
                    client_name: "HG Soak Harness".to_owned(),
                    client_version: "0.1.0".to_owned(),
                },
                token,
            ),
            DEFAULT_IPC_TIMEOUT,
        )
        .await
        .expect("hello");
        assert!(hello.ok);

        let init = send_request(
            &mut client,
            &IpcRequest::with_token(
                IpcCommand::Initialize {
                    data_dir: data_dir.to_string_lossy().into_owned(),
                    profile_id: Some("soak".to_owned()),
                    session_token: Some(token.to_owned()),
                },
                token,
            ),
            DEFAULT_IPC_TIMEOUT,
        )
        .await
        .expect("init");
        assert!(init.ok);

        let start = send_request(
            &mut client,
            &IpcRequest::with_token(
                IpcCommand::Start {
                    profile_id: Some("soak".to_owned()),
                },
                token,
            ),
            DEFAULT_IPC_TIMEOUT,
        )
        .await
        .expect("start");
        assert!(start.ok);
        client
    }

    async fn stop_and_shutdown(
        client: &mut tokio::net::windows::named_pipe::NamedPipeClient,
        token: &str,
    ) {
        let stop = send_request(
            client,
            &IpcRequest::with_token(IpcCommand::Stop, token),
            DEFAULT_IPC_TIMEOUT,
        )
        .await
        .expect("stop");
        assert!(stop.ok);

        let sd = send_request(
            client,
            &IpcRequest::with_token(IpcCommand::Shutdown, token),
            DEFAULT_IPC_TIMEOUT,
        )
        .await
        .expect("shutdown");
        assert!(sd.ok);
    }

    #[tokio::test]
    async fn native_ipc_repeated_start_stop_and_malformed_frames() {
        for cycle in 0..3 {
            let temp = tempfile::tempdir().expect("tempdir");
            let pipe = build_pipe_name(&format!("soak-c{cycle}-{}", Uuid::new_v4().simple()))
                .expect("pipe name");
            let token = generate_session_token();
            let child = spawn_isolated_native(&pipe, temp.path(), &token);

            // Probe 1: oversized frame header must be rejected without crashing the server.
            {
                let mut bad_client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
                    .await
                    .expect("connect oversized");
                let oversized = ((MAX_FRAME_BYTES as u32) + 1024).to_le_bytes();
                let _ = bad_client.write_all(&oversized).await;
                let _ = bad_client.flush().await;
                drop(bad_client);
            }

            // Probe 2: zero-length frame must be rejected cleanly.
            {
                let mut zero_client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
                    .await
                    .expect("connect zero");
                let _ = zero_client.write_all(&0u32.to_le_bytes()).await;
                let _ = zero_client.flush().await;
                drop(zero_client);
            }

            // Probe 3: malformed JSON payload must be rejected cleanly.
            {
                let mut mal_client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
                    .await
                    .expect("connect malformed");
                let garbage = b"{not-valid-json";
                let _ = mal_client
                    .write_all(&(garbage.len() as u32).to_le_bytes())
                    .await;
                let _ = mal_client.write_all(garbage).await;
                let _ = mal_client.flush().await;
                drop(mal_client);
            }

            // Probe 4: legitimate client reconnects, runs handshake, queries status, shuts down.
            let mut client = full_handshake(&pipe, temp.path(), &token).await;
            let st = send_request(
                &mut client,
                &IpcRequest::with_token(IpcCommand::GetStatus, &token),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .expect("status");
            assert!(st.ok);
            stop_and_shutdown(&mut client, &token).await;
            drop(client);
            wait_clean_exit(child).await;

            // Secret token must never appear in logs.
            let log_path = temp.path().join("logs").join("hg-native.log");
            if let Ok(text) = std::fs::read_to_string(log_path) {
                assert!(!text.contains(&token), "session token leaked into log!");
            }
        }
    }

    #[tokio::test]
    async fn native_ipc_sustained_heartbeat_and_status_burst() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pipe =
            build_pipe_name(&format!("soak-hb-{}", Uuid::new_v4().simple())).expect("pipe name");
        let token = generate_session_token();
        let child = spawn_isolated_native(&pipe, temp.path(), &token);
        let mut client = full_handshake(&pipe, temp.path(), &token).await;

        for seq in 1..=200u64 {
            let hb = send_request(
                &mut client,
                &IpcRequest::with_token(IpcCommand::Heartbeat { seq }, &token),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .expect("hb");
            assert!(hb.ok);
            assert_eq!(hb.payload.unwrap()["seq"], seq);

            if seq % 50 == 0 {
                let st = send_request(
                    &mut client,
                    &IpcRequest::with_token(IpcCommand::GetStatus, &token),
                    DEFAULT_IPC_TIMEOUT,
                )
                .await
                .expect("status");
                assert!(st.ok);
            }
        }

        stop_and_shutdown(&mut client, &token).await;
        drop(client);
        wait_clean_exit(child).await;
    }

    #[tokio::test]
    #[ignore = "Extended 10,000-heartbeat soak test; run explicitly with --ignored"]
    async fn native_ipc_extended_10k_heartbeat_soak() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pipe =
            build_pipe_name(&format!("soak-10k-{}", Uuid::new_v4().simple())).expect("pipe name");
        let token = generate_session_token();
        let child = spawn_isolated_native(&pipe, temp.path(), &token);
        let mut client = full_handshake(&pipe, temp.path(), &token).await;

        for seq in 1..=10_000u64 {
            let hb = send_request(
                &mut client,
                &IpcRequest::with_token(IpcCommand::Heartbeat { seq }, &token),
                DEFAULT_IPC_TIMEOUT,
            )
            .await
            .expect("hb");
            assert!(hb.ok);

            if seq % 1_000 == 0 {
                // Verify reconnect resilience under sustained load.
                drop(client);
                client = windows_pipe::connect_client(&pipe, DEFAULT_IPC_TIMEOUT)
                    .await
                    .expect("reconnect");
                let st = send_request(
                    &mut client,
                    &IpcRequest::with_token(IpcCommand::GetStatus, &token),
                    DEFAULT_IPC_TIMEOUT,
                )
                .await
                .expect("status");
                assert!(st.ok);
            }
        }

        stop_and_shutdown(&mut client, &token).await;
        drop(client);
        wait_clean_exit(child).await;

        let log_path = temp.path().join("logs").join("hg-native.log");
        if let Ok(text) = std::fs::read_to_string(log_path) {
            assert!(!text.contains(&token), "session token leaked into log!");
        }
    }
}
