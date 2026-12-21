use crate::app::{AppEvent, AppState, ConfirmAction};
use crate::database::models::ServerEntry;
use crate::minecraft::{ping_minecraft_server, ServerStatusResult};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, status_pill,
};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui, Vec2};
use hg_logging::unix_millis_now;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use uuid::Uuid;

const MAX_CONCURRENT_SERVER_PINGS: usize = 4;
const SERVER_PING_TIMEOUT: Duration = Duration::from_secs(10);

fn ping_semaphore() -> Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_SERVER_PINGS)))
        .clone()
}

fn spawn_bounded_ping(state: &AppState, srv: ServerEntry) {
    let tx = state.tx.clone();
    let sem = ping_semaphore();
    state.runtime.spawn(async move {
        let Ok(_permit) = sem.acquire_owned().await else {
            return;
        };
        let id = srv.id.clone();
        let addr = srv.address.clone();
        let port = srv.port;
        let res = tokio::time::timeout(
            SERVER_PING_TIMEOUT,
            tokio::task::spawn_blocking(move || ping_minecraft_server(&id, &addr, port)),
        )
        .await;
        let status = match res {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => ServerStatusResult {
                server_id: srv.id,
                online: false,
                latency_ms: None,
                motd_text: String::new(),
                players_online: None,
                players_max: None,
                version_name: String::new(),
                protocol_version: None,
                error: Some(format!("Ping task failed: {e}")),
            },
            Err(_) => ServerStatusResult {
                server_id: srv.id,
                online: false,
                latency_ms: None,
                motd_text: String::new(),
                players_online: None,
                players_max: None,
                version_name: String::new(),
                protocol_version: None,
                error: Some("Server ping timed out (10s)".to_owned()),
            },
        };
        let _ = tx.send(AppEvent::ServerPinged(status));
    });
}

pub fn render_multiplayer(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Add Server:")
                    .strong()
                    .color(pal.accent_secondary),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_server_name)
                    .hint_text("Server Name")
                    .desired_width(140.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_server_addr)
                    .hint_text("play.example.net")
                    .desired_width(180.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_server_port)
                    .hint_text("25565")
                    .desired_width(64.0),
            );

            if primary_button(ui, "Add Server", Vec2::new(104.0, 30.0), pal).clicked() {
                let port = state.new_server_port.trim().parse::<u16>().unwrap_or(25565);
                let addr = state.new_server_addr.trim().to_string();
                if !addr.is_empty() {
                    let srv = ServerEntry {
                        id: Uuid::new_v4().to_string(),
                        name: if state.new_server_name.trim().is_empty() {
                            addr.clone()
                        } else {
                            state.new_server_name.trim().to_string()
                        },
                        address: addr,
                        port,
                        is_favorite: false,
                        offline_permitted: false,
                        notes: None,
                        created_at: unix_millis_now(),
                    };
                    let _ = state.db.upsert_server(&srv);
                    state.new_server_name.clear();
                    state.new_server_addr.clear();
                    state.refresh_all_db();
                }
            }

            if secondary_button(ui, "Ping All", Vec2::new(90.0, 30.0), pal).clicked() {
                for s in state.servers.clone() {
                    spawn_bounded_ping(state, s);
                }
            }
        });
    });

    ui.add_space(10.0);

    let servers = state.servers.clone();
    if servers.is_empty() {
        empty_state_card(
            ui,
            "No Servers Added",
            "Add your favorite Minecraft server address above to monitor player count and latency.",
            None,
            pal,
        );
        return;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for s in servers {
                let status_opt = state.server_statuses.get(&s.id).cloned();
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&s.name).size(15.5).strong().color(pal.text),
                                );
                                if let Some(st) = &status_opt {
                                    if st.online {
                                        status_pill(
                                            ui,
                                            &format!("ONLINE • {} ms", st.latency_ms.unwrap_or(0)),
                                            pal.success,
                                            pal,
                                        );
                                    } else {
                                        status_pill(ui, "OFFLINE", pal.danger, pal);
                                    }
                                }
                            });
                            ui.label(
                                RichText::new(format!("{}:{}", s.address, s.port))
                                    .small()
                                    .color(pal.muted),
                            );
                            if let Some(st) = &status_opt {
                                if st.online {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}/{} players • {} • {}",
                                            st.players_online.unwrap_or(0),
                                            st.players_max.unwrap_or(0),
                                            st.version_name,
                                            st.motd_text
                                        ))
                                        .small()
                                        .color(pal.accent_secondary),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(
                                            st.error.as_deref().unwrap_or("Server unreachable"),
                                        )
                                        .small()
                                        .color(pal.danger),
                                    );
                                }
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, "Delete", Vec2::new(78.0, 30.0), pal).clicked() {
                                state.confirm_action = Some(ConfirmAction::DeleteServer {
                                    id: s.id.clone(),
                                    name: s.name.clone(),
                                });
                            }
                            if secondary_button(ui, "Ping", Vec2::new(72.0, 30.0), pal).clicked() {
                                spawn_bounded_ping(state, s.clone());
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
}
