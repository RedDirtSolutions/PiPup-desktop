//! Pictures, scaled down while decoding so a 20 MP snapshot does not fill memory.

use crate::web;
use gtk::{
    gdk,
    gdk::prelude::TextureExt,
    gdk_pixbuf::{Pixbuf, PixbufLoader, prelude::*},
    gio, glib,
};

const MAX_SIDE: i32 = 3840;

#[derive(Debug, Clone)]
pub struct Picture {
    pub texture: gdk::Texture,
    /// Height divided by width.
    pub aspect: f64,
}

impl Picture {
    pub async fn fetch(uri: &str) -> Option<Self> {
        Self::decode(web::fetch(uri).await?).await
    }

    pub async fn decode(data: impl AsRef<[u8]> + Send + 'static) -> Option<Self> {
        gio::spawn_blocking(move || unpack(data.as_ref())).await.ok()?
    }

    /// Width and height. None when it is not a picture.
    pub async fn measure(data: impl AsRef<[u8]> + Send + 'static) -> Option<(u32, u32)> {
        let picture = Self::decode(data).await?;
        Some((picture.texture.width() as u32, picture.texture.height() as u32))
    }
}

fn unpack(data: &[u8]) -> Option<Picture> {
    let loader = PixbufLoader::new();
    loader.connect_size_prepared(|loader, width, height| {
        let most = width.max(height);
        if most > MAX_SIDE {
            let fit = |side: i32| (i64::from(side) * i64::from(MAX_SIDE) / i64::from(most)).max(1) as i32;
            loader.set_size(fit(width), fit(height));
        }
    });
    // a loader has to be closed, whatever became of the data
    let written = loader.write(data);
    let closed = loader.close();
    written.and(closed).ok()?;
    let picture = loader.pixbuf()?;
    let upright = picture.apply_embedded_orientation().unwrap_or(picture);
    Some(Picture { aspect: f64::from(upright.height()) / f64::from(upright.width().max(1)), texture: texture(&upright) })
}

fn texture(picture: &Pixbuf) -> gdk::Texture {
    let format = if picture.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let bytes = glib::Bytes::from_owned(picture.read_pixel_bytes());
    gdk::MemoryTexture::new(picture.width(), picture.height(), format, &bytes, picture.rowstride() as usize).upcast()
}
