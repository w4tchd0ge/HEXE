//! The `ratatui-image` backend (cargo feature `render-ratatui-image`,
//! needs Rust ≥ 1.90 for `ratatui-image`'s Sixel encoder).
//!
//! The `Picker` is built from the A6 probe's cell size and the protocol
//! hexe already chose ([`Picker::from_fontsize`] + `set_protocol_type`),
//! never with `Picker::from_query_stdio` (that would be a second stdin
//! reader). Every `Picker` constructor runs `tmux set -p allow-passthrough
//! on` when it believes it is inside tmux, which changes the user's pane
//! option; [`super::select`] only lets this backend run there when
//! `[render] allow_tmux_passthrough = true`, and the picker is built here,
//! inside the encode job on tokio's blocking pool, so that child process
//! never runs on the UI thread. One picker is kept per (cell size,
//! protocol, background).

use std::sync::{Mutex, PoisonError};

use hexe_core::render::{GraphicsProtocol, PixelPage};
use ratatui::layout::Size;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::Resize;

use super::ImageKey;

type PickerKey = ((u16, u16), GraphicsProtocol, [u8; 3]);

static PICKER: Mutex<Option<(PickerKey, Picker)>> = Mutex::new(None);

fn protocol_type(p: GraphicsProtocol) -> ProtocolType {
    match p {
        GraphicsProtocol::Halfblocks => ProtocolType::Halfblocks,
        GraphicsProtocol::Sixel => ProtocolType::Sixel,
        GraphicsProtocol::Kitty => ProtocolType::Kitty,
        GraphicsProtocol::Iterm2 => ProtocolType::Iterm2,
    }
}

/// A picker for `key`'s mode (blocking: may run `tmux`, see the module
/// docs).
fn picker(key: &ImageKey) -> Picker {
    let (cw, ch) = key.mode.cell_px();
    let cell = (
        u16::try_from(cw).unwrap_or(super::MAX_CELL_PX),
        u16::try_from(ch).unwrap_or(super::MAX_CELL_PX),
    );
    let pk: PickerKey = (cell, key.mode.protocol, key.mode.bg);
    let mut slot = PICKER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((k, p)) = slot.as_ref() {
        if *k == pk {
            return p.clone();
        }
    }
    // `from_fontsize` is deprecated upstream in favour of the stdio query,
    // which hexe must not use (A6); it is the supported way to build a
    // picker from a known cell size.
    #[allow(deprecated)]
    let mut p = Picker::from_fontsize(ratatui_image::FontSize::from(cell));
    p.set_protocol_type(protocol_type(key.mode.protocol));
    let [r, g, b] = key.mode.bg;
    p.set_background_color(Some(image::Rgba([r, g, b, 255])));
    *slot = Some((pk, p.clone()));
    p
}

/// `page` as a `ratatui-image` protocol over `key.cols × key.rows` cells;
/// `None` if it could not be encoded (the half blocks show instead).
pub fn encode(page: &PixelPage, key: &ImageKey) -> Option<Protocol> {
    let img = image::RgbaImage::from_raw(page.width, page.height, page.rgba.clone())?;
    let p = picker(key);
    let area = Size::new(key.cols.max(1), key.rows.max(1));
    p.new_protocol(
        image::DynamicImage::ImageRgba8(img),
        area,
        Resize::Fit(None),
    )
    .ok()
}
