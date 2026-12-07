//! The menus a game frame shows: the HUD under the message box, their
//! input, drawing and timing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::gpu::{UiCompositor, UiGpu, UiTexture};
use crate::hud::{Hud, HudState};
use crate::menu::{Menu, UiKey, UiMouse};
use crate::message_box::{MessageAnswer, MessageBox};
use crate::{UiAssets, UiError};

/// Wall time spent in the UI per frame (advance and render, CPU side,
/// including submitting Ruffle's GPU work), over the last frames.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UiTimings {
    pub last: Duration,
    pub mean: Duration,
    pub max: Duration,
}

impl UiTimings {
    /// Frames of UI time the timings are over.
    pub const WINDOW: usize = 120;
}

struct Drawn {
    menu_texture: UiTexture,
}

/// The HUD and the message box, drawn over the game.
pub struct UiLayer {
    hud: Hud,
    hud_texture: Option<Drawn>,
    message: MessageBox,
    message_texture: Option<Drawn>,
    gpu: Option<(UiGpu, UiCompositor)>,
    times: std::collections::VecDeque<Duration>,
}

impl UiLayer {
    /// Loads `hudmenu.swf` and `messagebox.swf`. With `gpu` they draw
    /// into textures blended over frames of `target` format; without,
    /// they run headless.
    pub fn new(
        assets: Arc<UiAssets>,
        gpu: Option<(UiGpu, wgpu::TextureFormat)>,
        size: (u32, u32),
    ) -> Result<UiLayer, UiError> {
        let load = |path: &str| -> Result<(Menu, Option<Drawn>), UiError> {
            match &gpu {
                Some((g, _)) => {
                    let (renderer, menu_texture) = g.renderer(size)?;
                    let menu = Menu::load(Arc::clone(&assets), path, renderer, size)?;
                    Ok((menu, Some(Drawn { menu_texture })))
                }
                None => {
                    let renderer = ruffle_render::backend::null::NullRenderer::new(
                        ruffle_render::backend::ViewportDimensions {
                            width: size.0,
                            height: size.1,
                            scale_factor: 1.0,
                        },
                    );
                    let menu = Menu::load(Arc::clone(&assets), path, Box::new(renderer), size)?;
                    Ok((menu, None))
                }
            }
        };
        let (hud, hud_texture) = load("interface/hudmenu.swf")?;
        let (message, message_texture) = load("interface/messagebox.swf")?;
        let gpu = gpu.map(|(g, format)| {
            let c = UiCompositor::new(g.device(), format);
            (g, c)
        });
        Ok(UiLayer {
            hud: Hud::new(hud),
            hud_texture,
            message: MessageBox::new(message),
            message_texture,
            gpu,
            times: Default::default(),
        })
    }

    pub fn hud(&mut self) -> &mut Hud {
        &mut self.hud
    }

    pub fn message_box(&mut self) -> &mut MessageBox {
        &mut self.message
    }

    /// Whether a menu takes the keyboard and mouse from the game.
    pub fn wants_input(&self) -> bool {
        self.message.is_open()
    }

    /// `Debug.Notification`.
    pub fn notify(&mut self, text: &str) {
        self.hud.notify(text);
    }

    /// `Debug.MessageBox` (one `Ok` button) or a message with buttons.
    pub fn message(&mut self, text: &str, buttons: &[&str]) {
        self.message.show(text, buttons);
    }

    /// Message box answers since the last take.
    pub fn take_answers(&mut self) -> Vec<MessageAnswer> {
        self.message.take_answers()
    }

    /// A key, for the open menu (the HUD takes none).
    pub fn key(&mut self, key: UiKey, down: bool) {
        self.message.key(key, down);
    }

    pub fn mouse(&mut self, m: UiMouse) {
        self.message.mouse(m);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.hud.menu_mut().resize(width, height);
        self.message.menu_mut().resize(width, height);
    }

    /// Advances the menus by `dt` with the game's `state`.
    pub fn update(&mut self, dt: Duration, state: &HudState) {
        let t = Instant::now();
        self.hud.update(state);
        self.hud.menu_mut().advance(dt);
        self.message.update(dt);
        self.record(t.elapsed());
    }

    /// Draws the menus over `view` (the frame the game just drew).
    pub fn render(&mut self, view: &wgpu::TextureView) {
        let t = Instant::now();
        self.hud.menu_mut().render();
        let open = self.message.is_open();
        self.message.render();
        if let Some((g, c)) = &self.gpu {
            let mut menus: Vec<&UiTexture> = Vec::new();
            if let Some(d) = &self.hud_texture {
                menus.push(&d.menu_texture);
            }
            if open && let Some(d) = &self.message_texture {
                menus.push(&d.menu_texture);
            }
            let mut enc = g
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui") });
            c.draw(g.device(), &mut enc, view, &menus);
            g.queue().submit([enc.finish()]);
        }
        // Rendering is part of the same frame's UI time.
        if let Some(last) = self.times.back_mut() {
            *last += t.elapsed();
        }
    }

    fn record(&mut self, d: Duration) {
        if self.times.len() == UiTimings::WINDOW {
            self.times.pop_front();
        }
        self.times.push_back(d);
    }

    pub fn timings(&self) -> UiTimings {
        let n = self.times.len().max(1) as u32;
        UiTimings {
            last: self.times.back().copied().unwrap_or_default(),
            mean: self.times.iter().sum::<Duration>() / n,
            max: self.times.iter().max().copied().unwrap_or_default(),
        }
    }
}
