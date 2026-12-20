use crate::app::{AppEvent, AppState, ConfirmAction};
use crate::database::models::AccountType;
use crate::services::{complete_ms_device_code, create_offline_account, start_ms_device_code};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, status_pill,
};
use crate::ui::theme::{card_frame, page_header, HgPalette};
use egui::{RichText, Ui, Vec2};

pub fn render_accounts(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    page_header(
        ui,
        "Accounts & Authentication",
        "Manage Microsoft OAuth 2.0 accounts (Windows DPAPI encrypted) and Offline profiles",
        pal,
    );

    ui.columns(2, |cols| {
        card_frame(pal).show(&mut cols[0], |ui| {
            ui.set_min_height(126.0);
            ui.label(
                RichText::new("Create Offline Profile")
                    .size(15.0)
                    .strong()
                    .color(pal.text),
            );
            ui.label(
                RichText::new(
                    "Uses Mojang v3 OfflinePlayer UUID. Clearly labeled OFFLINE PROFILE.",
                )
                .small()
                .color(pal.muted),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_offline_user)
                        .hint_text("Username (2–16 chars)")
                        .desired_width(180.0),
                );
                if primary_button(ui, "Create Offline", Vec2::new(124.0, 30.0), pal).clicked() {
                    let name = state.new_offline_user.clone();
                    match create_offline_account(&state.db, &name) {
                        Ok(acc) => {
                            state.new_offline_user.clear();
                            state.refresh_all_db();
                            state
                                .notify(format!("Created offline profile {}", acc.username), false);
                        }
                        Err(e) => state.notify(format!("{e}"), true),
                    }
                }
            });
        });

        card_frame(pal).show(&mut cols[1], |ui| {
            ui.set_min_height(126.0);
            ui.label(
                RichText::new("Microsoft Account (OAuth 2.0)")
                    .size(15.0)
                    .strong()
                    .color(pal.text),
            );
            ui.label(
                RichText::new("Device Code flow — tokens encrypted at rest via Windows DPAPI.")
                    .small()
                    .color(pal.muted),
            );
            ui.add_space(8.0);
            if primary_button(
                ui,
                "Start Microsoft Device Code Login",
                Vec2::new(230.0, 30.0),
                pal,
            )
            .clicked()
            {
                let c = state.http.clone();
                let cid = state.settings.ms_client_id.clone();
                let tx = state.tx.clone();
                state.runtime.spawn(async move {
                    match start_ms_device_code(&c, &cid).await {
                        Ok(prompt) => {
                            let _ = open::that(&prompt.verification_uri);
                            let _ = tx.send(AppEvent::MsDeviceCodePrompt(prompt));
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::Toast(format!("{e}"), true));
                        }
                    }
                });
            }

            if let Some(prompt) = state.device_code_prompt.clone() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "Code: {}  (at {})",
                        prompt.user_code, prompt.verification_uri
                    ))
                    .strong()
                    .color(pal.warning),
                );
                if secondary_button(ui, "Complete Sign-In", Vec2::new(140.0, 28.0), pal).clicked() {
                    let c = state.http.clone();
                    let db = state.db.clone();
                    let prot = crate::security::SecretProtector::new(Some(state.data_dir.clone()));
                    let cid = state.settings.ms_client_id.clone();
                    let dc = prompt.device_code.clone();
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        match complete_ms_device_code(&c, &db, &prot, &cid, &dc).await {
                            Ok(acc) => {
                                let _ = tx.send(AppEvent::MsLoginSuccess(acc));
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::Toast(format!("MS Login: {e}"), true));
                            }
                        }
                    });
                }
            }
        });
    });

    ui.add_space(10.0);

    let list = state.accounts.clone();
    if list.is_empty() {
        empty_state_card(
            ui,
            "No Accounts Saved",
            "Create an offline profile or sign in with your Microsoft account above.",
            None,
            pal,
        );
        return;
    }

    for acc in list {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&acc.username).size(15.5).strong().color(
                            if acc.is_active {
                                pal.accent_secondary
                            } else {
                                pal.text
                            },
                        ));
                        status_pill(
                            ui,
                            if acc.account_type == AccountType::Offline {
                                "OFFLINE PROFILE"
                            } else {
                                "MICROSOFT"
                            },
                            if acc.account_type == AccountType::Offline {
                                pal.muted
                            } else {
                                pal.accent_secondary
                            },
                            pal,
                        );
                        if acc.is_active {
                            status_pill(ui, "ACTIVE", pal.success, pal);
                        }
                    });
                    ui.label(
                        RichText::new(format!("UUID: {}", acc.uuid))
                            .small()
                            .color(pal.muted),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(ui, "Delete", Vec2::new(76.0, 28.0), pal).clicked() {
                        state.confirm_action = Some(ConfirmAction::DeleteAccount {
                            id: acc.id.clone(),
                            username: acc.username.clone(),
                        });
                    }
                    if !acc.is_active
                        && primary_button(ui, "Set Active", Vec2::new(92.0, 28.0), pal).clicked()
                    {
                        let _ = state.db.switch_account(&acc.id);
                        state.refresh_all_db();
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
}
