//! Blood on the screen in the frame ([`crate::screen_blood`]): the two
//! atlases read off the frame ahead of the first blow, the splats aged
//! and handed to the renderer.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use sky_dds::Dds;
use sky_render::TextureUpload;

use super::Session;
use crate::audio::AudioOut;
use crate::screen_blood::{ALPHA_TEXTURE, COLOR_TEXTURE, ScreenBlood};
use crate::sink::RenderSink;

/// The screen's blood and the pictures it is drawn with.
#[derive(Default)]
pub(super) struct BloodView {
    pub(super) blood: ScreenBlood,
    /// The atlases being read on a worker; none once they were taken.
    loading: Option<Receiver<Vec<(&'static str, TextureUpload)>>>,
}

impl<A: AudioOut> Session<A> {
    /// Reads the settings and starts reading the atlases on a worker.
    pub(super) fn start_screen_blood(&mut self) {
        self.screen_blood
            .blood
            .set_settings(crate::screen_blood::ScreenBloodSettings::read(&self.world));
        let vfs = Arc::clone(&self.vfs);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for path in [COLOR_TEXTURE, ALPHA_TEXTURE] {
                let up = vfs.read(path).ok().and_then(|b| {
                    let dds = Dds::parse(&b).ok()?;
                    TextureUpload::from_dds(&dds).ok()
                });
                match up {
                    Some(up) => out.push((path, up)),
                    None => eprintln!("screen blood: {path} could not be read"),
                }
            }
            let _ = tx.send(out);
        });
        self.screen_blood.loading = Some(rx);
    }

    /// The splats age and go to the renderer; the atlases are uploaded
    /// once the worker has them.
    pub(super) fn update_screen_blood(&mut self, dt: f32, render: &mut dyn RenderSink) {
        if let Some(rx) = &self.screen_blood.loading {
            match rx.try_recv() {
                Ok(textures) => {
                    for (path, up) in textures {
                        if !render.has_texture(path)
                            && let Err(e) = render.upload_texture(path, &up)
                        {
                            eprintln!("screen blood: {path}: {e}");
                        }
                    }
                    self.screen_blood.loading = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.screen_blood.loading = None,
            }
        }
        self.screen_blood.blood.update(dt);
        render.set_screen_blood(self.screen_blood.blood.frame());
    }
}
