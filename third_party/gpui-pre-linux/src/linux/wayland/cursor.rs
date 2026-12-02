use crate::linux::Globals;
use crate::linux::{DEFAULT_CURSOR_ICON_NAME, log_cursor_icon_warning};
use anyhow::{Context as _, anyhow};
use gpui_util::ResultExt;

use std::collections::HashMap;
use std::io::Write as _;
use std::os::fd::{AsFd as _, FromRawFd as _, OwnedFd};

use super::WaylandClientStatePtr;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::protocol::{wl_pointer::WlPointer, wl_shm::WlShm};
use wayland_client::{Connection, QueueHandle};
use wayland_cursor::{CursorImageBuffer, CursorTheme};

pub(crate) struct Cursor {
    loaded_theme: Option<LoadedTheme>,
    size: u32,
    scaled_size: u32,
    surface: WlSurface,
    shm: WlShm,
    connection: Connection,
    qh: QueueHandle<WaylandClientStatePtr>,
    /// shm buffers for custom cursors, by (cursor id, registration serial, variant scale).
    custom_buffers: HashMap<(u16, u64, u32), WlBuffer>,
}

pub(crate) struct LoadedTheme {
    theme: CursorTheme,
    name: Option<String>,
    scaled_size: u32,
}

impl Drop for Cursor {
    fn drop(&mut self) {
        for (_, buffer) in self.custom_buffers.drain() {
            buffer.destroy();
        }
        self.loaded_theme.take();
        self.surface.destroy();
    }
}

impl Cursor {
    pub fn new(connection: &Connection, globals: &Globals, size: u32) -> Self {
        let mut this = Self {
            loaded_theme: None,
            size,
            scaled_size: size,
            surface: globals.compositor.create_surface(&globals.qh, ()),
            shm: globals.shm.clone(),
            connection: connection.clone(),
            qh: globals.qh.clone(),
            custom_buffers: HashMap::new(),
        };
        this.set_theme_internal(None);
        this
    }

    fn set_theme_internal(&mut self, theme_name: Option<String>) {
        if let Some(loaded_theme) = self.loaded_theme.as_ref()
            && loaded_theme.name == theme_name
            && loaded_theme.scaled_size == self.scaled_size
        {
            return;
        }
        let result = if let Some(theme_name) = theme_name.as_ref() {
            CursorTheme::load_from_name(
                &self.connection,
                self.shm.clone(),
                theme_name,
                self.scaled_size,
            )
        } else {
            CursorTheme::load(&self.connection, self.shm.clone(), self.scaled_size)
        };
        if let Some(theme) = result
            .context("Wayland: Failed to load cursor theme")
            .log_err()
        {
            self.loaded_theme = Some(LoadedTheme {
                theme,
                name: theme_name,
                scaled_size: self.scaled_size,
            });
        }
    }

    pub fn set_theme(&mut self, theme_name: String) {
        self.set_theme_internal(Some(theme_name));
    }

    fn set_scaled_size(&mut self, scaled_size: u32) {
        self.scaled_size = scaled_size;
        let theme_name = self
            .loaded_theme
            .as_ref()
            .and_then(|loaded_theme| loaded_theme.name.clone());
        self.set_theme_internal(theme_name);
    }

    pub fn set_size(&mut self, size: u32) {
        self.size = size;
        self.set_scaled_size(size);
    }

    pub fn set_icon(
        &mut self,
        wl_pointer: &WlPointer,
        serial_id: u32,
        cursor_icon_names: &[&str],
        scale: i32,
    ) {
        self.set_scaled_size(self.size * scale as u32);

        let Some(loaded_theme) = &mut self.loaded_theme else {
            log::warn!("Wayland: Unable to load cursor themes");
            return;
        };
        let theme = &mut loaded_theme.theme;

        let buffer: &CursorImageBuffer;
        'outer: {
            for cursor_icon_name in cursor_icon_names {
                if let Some(cursor) = theme.get_cursor(cursor_icon_name) {
                    buffer = &cursor[0];
                    break 'outer;
                }
            }

            if let Some(cursor) = theme.get_cursor(DEFAULT_CURSOR_ICON_NAME) {
                buffer = &cursor[0];
                log_cursor_icon_warning(anyhow!(
                    "wayland: Unable to get cursor icon {:?}. \
                    Using default cursor icon: '{}'",
                    cursor_icon_names,
                    DEFAULT_CURSOR_ICON_NAME
                ));
            } else {
                log_cursor_icon_warning(anyhow!(
                    "wayland: Unable to fallback on default cursor icon '{}' for theme '{}'",
                    DEFAULT_CURSOR_ICON_NAME,
                    loaded_theme.name.as_deref().unwrap_or("default")
                ));
                return;
            }
        }

        let (width, height) = buffer.dimensions();
        let (hot_x, hot_y) = buffer.hotspot();

        self.surface.set_buffer_scale(scale);

        wl_pointer.set_cursor(
            serial_id,
            Some(&self.surface),
            hot_x as i32 / scale,
            hot_y as i32 / scale,
        );

        self.surface.attach(Some(buffer), 0, 0);
        self.surface.damage(0, 0, width as i32, height as i32);
        self.surface.commit();
    }
}

impl Cursor {
    /// Shows the image registered for `CursorStyle::Custom(id)` by attaching an shm buffer to
    /// the cursor surface. Named shapes (`wp_cursor_shape_v1`) cannot carry an image, so this
    /// path is taken even when the compositor offers cursor-shape.
    pub fn set_custom(&mut self, wl_pointer: &WlPointer, serial_id: u32, id: u16, scale: i32) {
        let Some(custom) = gpui::custom_cursor(id) else {
            log::warn!("Wayland: custom cursor {id} is not registered");
            return;
        };
        let Some(variant) = custom.variant_for_buffer_scale(scale as f32) else {
            log::warn!("Wayland: custom cursor {id} has no variant whose size is a multiple of its scale");
            return;
        };
        let key = (id, custom.serial, variant.scale);
        let (width, height) = variant.image.dimensions();
        if !self.custom_buffers.contains_key(&key) {
            match self.create_custom_buffer(variant) {
                Ok(buffer) => {
                    self.custom_buffers.insert(key, buffer);
                }
                Err(error) => {
                    log::warn!("Wayland: failed to create custom cursor buffer: {error:#}");
                    return;
                }
            }
        }
        let buffer = &self.custom_buffers[&key];
        let buffer_scale = variant.scale as i32;
        self.surface.set_buffer_scale(buffer_scale);
        wl_pointer.set_cursor(
            serial_id,
            Some(&self.surface),
            variant.hotspot.0 as i32 / buffer_scale,
            variant.hotspot.1 as i32 / buffer_scale,
        );
        self.surface.attach(Some(buffer), 0, 0);
        self.surface
            .damage_buffer(0, 0, width as i32, height as i32);
        self.surface.commit();
        self.custom_buffers.retain(|&(cached_id, serial, _), buffer| {
            if cached_id == id && serial != custom.serial {
                buffer.destroy();
                false
            } else {
                true
            }
        });
    }

    fn create_custom_buffer(&self, variant: &gpui::CursorVariant) -> anyhow::Result<WlBuffer> {
        let (width, height) = variant.image.dimensions();
        // wl_shm ARGB8888 is premultiplied, little-endian: B, G, R, A in memory.
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for pixel in variant.image.pixels() {
            let [r, g, b, a] = pixel.0;
            let premultiply = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
            data.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
        }
        let fd = unsafe { libc::memfd_create(c"gpui-cursor".as_ptr(), libc::MFD_CLOEXEC) };
        anyhow::ensure!(
            fd >= 0,
            "memfd_create failed: {}",
            std::io::Error::last_os_error()
        );
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        std::fs::File::from(fd.try_clone()?).write_all(&data)?;
        let pool = self
            .shm
            .create_pool(fd.as_fd(), data.len() as i32, &self.qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            (width * 4) as i32,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            &self.qh,
            (),
        );
        // The buffer keeps the memory alive; the pool is no longer needed.
        pool.destroy();
        Ok(buffer)
    }
}
