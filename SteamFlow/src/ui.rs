use crate::config::opensteam_image_cache_dir;
use crate::models::LibraryGame;
use crate::steam_client::{LaunchTarget, SteamClient};
use eframe::egui;
use egui::{ColorImage, TextureHandle};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use tokio::runtime::Runtime;

pub type AppId = u32;

pub struct SteamLauncher {
    runtime: Runtime,
    pub client: SteamClient,
    pub library: Vec<LibraryGame>,
    pub image_cache: HashMap<AppId, TextureHandle>,
    pending_images: HashSet<AppId>,
    image_tx: Sender<(AppId, String)>,
    image_rx: Receiver<(AppId, String)>,
    selected_app: Option<AppId>,
    show_installed_only: bool,
    proton_path_for_windows: String,
    status: String,
}

impl SteamLauncher {
    pub fn new(runtime: Runtime, client: SteamClient, library: Vec<LibraryGame>) -> Self {
        let (image_tx, image_rx) = mpsc::channel();
        Self {
            runtime,
            client,
            library,
            image_cache: HashMap::new(),
            pending_images: HashSet::new(),
            image_tx,
            image_rx,
            selected_app: None,
            show_installed_only: false,
            proton_path_for_windows: String::new(),
            status: "Ready".to_string(),
        }
    }

    fn visible_games(&self) -> Vec<&LibraryGame> {
        self.library
            .iter()
            .filter(|g| !self.show_installed_only || g.is_installed)
            .collect()
    }

    fn selected_game(&self) -> Option<&LibraryGame> {
        let appid = self.selected_app?;
        self.library.iter().find(|g| g.app_id == appid)
    }

    fn poll_image_results(&mut self, ctx: &egui::Context) {
        while let Ok((appid, path)) = self.image_rx.try_recv() {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    let texture = ctx.load_texture(
                        format!("cover_{appid}"),
                        color,
                        egui::TextureOptions::LINEAR,
                    );
                    self.image_cache.insert(appid, texture);
                }
            }
            self.pending_images.remove(&appid);
        }
    }

    fn ensure_image_requested(&mut self, appid: AppId) {
        if self.image_cache.contains_key(&appid) || self.pending_images.contains(&appid) {
            return;
        }

        self.pending_images.insert(appid);
        let tx = self.image_tx.clone();

        self.runtime.spawn(async move {
            let Ok(cache_dir) = opensteam_image_cache_dir() else {
                return;
            };

            if tokio::fs::create_dir_all(&cache_dir).await.is_err() {
                return;
            }

            let path = cache_dir.join(format!("{appid}_library_600x900.jpg"));
            if tokio::fs::metadata(&path).await.is_err() {
                let url = format!(
                    "https://steamcdn-a.akamaihd.net/steam/apps/{appid}/library_600x900.jpg"
                );

                if let Ok(response) = reqwest::get(url).await {
                    if response.status().is_success() {
                        if let Ok(bytes) = response.bytes().await {
                            let _ = tokio::fs::write(&path, bytes).await;
                        }
                    }
                }
            }

            if tokio::fs::metadata(&path).await.is_ok() {
                let _ = tx.send((appid, path.to_string_lossy().to_string()));
            }
        });
    }

    fn handle_play_click(&mut self, game: &LibraryGame) {
        let launch_info = match self
            .runtime
            .block_on(self.client.get_launch_info(game.app_id))
        {
            Ok(info) => info,
            Err(err) => {
                self.status = format!("Failed to get launch info: {err}");
                return;
            }
        };

        let proton_path = match launch_info.target {
            LaunchTarget::NativeLinux => None,
            LaunchTarget::WindowsProton => Some(self.proton_path_for_windows.as_str()),
        };

        match self.client.launch_game(game, &launch_info, proton_path) {
            Ok(_) => {
                self.status = format!("Launched {} ({})", game.name, launch_info.app_id);
            }
            Err(err) => {
                self.status = format!("Launch failed for {}: {err}", game.name);
            }
        }
    }
}

impl eframe::App for SteamLauncher {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_image_results(ctx);

        egui::TopBottomPanel::top("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.separator();
                ui.label("Proton path (for Windows games):");
                ui.text_edit_singleline(&mut self.proton_path_for_windows);
            });
        });

        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(280.0)
            .show(ctx, |ui| {
                ui.heading("Games");
                ui.checkbox(&mut self.show_installed_only, "Show Installed Only");
                ui.separator();

                let visible_games: Vec<(u32, String)> = self
                    .visible_games()
                    .into_iter()
                    .map(|g| (g.app_id, g.name.clone()))
                    .collect();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (app_id, name) in &visible_games {
                        let selected = self.selected_app == Some(*app_id);
                        if ui.selectable_label(selected, name).clicked() {
                            self.selected_app = Some(*app_id);
                        }
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(game) = self.selected_game().cloned() {
                self.ensure_image_requested(game.app_id);

                if let Some(texture) = self.image_cache.get(&game.app_id) {
                    ui.image(texture);
                } else {
                    ui.label("Loading cover...");
                    ui.add_space(8.0);
                }

                ui.heading(egui::RichText::new(game.name.clone()).size(30.0));
                ui.label(format!("AppID: {}", game.app_id));

                ui.add_space(12.0);
                if game.is_installed {
                    let button = egui::Button::new(
                        egui::RichText::new("PLAY")
                            .color(egui::Color32::WHITE)
                            .strong(),
                    )
                    .fill(egui::Color32::from_rgb(46, 125, 50))
                    .min_size(egui::vec2(160.0, 42.0));

                    if ui.add(button).clicked() {
                        self.handle_play_click(&game);
                    }
                } else {
                    let button = egui::Button::new(
                        egui::RichText::new("INSTALL")
                            .color(egui::Color32::WHITE)
                            .strong(),
                    )
                    .fill(egui::Color32::from_rgb(33, 150, 243))
                    .min_size(egui::vec2(160.0, 42.0));

                    if ui.add(button).clicked() {
                        println!("Clicked Play on {}", game.app_id);
                    }
                }
            } else {
                ui.heading("SteamFlow");
                ui.label("Select a game from the sidebar.");
            }
        });

        ctx.request_repaint();
    }
}
