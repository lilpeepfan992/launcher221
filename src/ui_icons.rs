// ui_icons.rs — fetch catalog icons into core.icon_pixels (UI reads them from snapshots)
use crate::core::*;
use crate::net::Net;
use crate::core::SharedCore;

pub fn fetch_icon(core: &SharedCore, net: &Net, url: &str) {
    {
        let c = core.lock().unwrap();
        if c.icon_pixels.contains_key(url) || c.icon_failed.contains(url) { return; }
    }
    let icons_cache = core.lock().unwrap().paths.icons_cache.clone();
    crate::util::mkdir_p(&icons_cache);
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut h);
        h.finish()
    };
    let dest = icons_cache.join(format!("{:x}.bin", hash));
    let bytes = if dest.is_file() {
        crate::util::read_file(&dest)
    } else {
        match net.http_get(url) {
            Ok(b) => { crate::util::write_file(&dest, &b); Some(b) }
            Err(_) => None,
        }
    };
    let mut c = core.lock().unwrap();
    match bytes {
        Some(b) => {
            match image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format()
                .and_then(|r| r.decode().map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e)))
            {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    if size[0] > 0 && size[1] > 0 {
                        c.icon_pixels.insert(url.to_string(), (rgba.into_raw(), size));
                    } else {
                        c.icon_failed.insert(url.to_string());
                    }
                }
                Err(_) => { c.icon_failed.insert(url.to_string()); }
            }
        }
        None => { c.icon_failed.insert(url.to_string()); }
    }
}
