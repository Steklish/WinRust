//! Lightweight RGBA image buffer with WIC decoding and fast pure-Rust PNG encoding.
use flate2::{Compression, write::ZlibEncoder};
use std::{fs, io::Write, path::Path};

#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>, // tightly packed RGBA8
}

impl Image {
    pub fn new(w: u32, h: u32) -> Self {
        Self { w, h, data: vec![0u8; (w as usize) * (h as usize) * 4] }
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y as usize) * (self.w as usize) + (x as usize)) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = ((y as usize) * (self.w as usize) + (x as usize)) * 4;
        self.data[i..i + 4].copy_from_slice(&rgba);
    }
}

/// Decodes PNG/JPG/BMP/WebP via Windows Imaging Component (WIC) directly into straight RGBA8.
pub fn load_rgba(path: &Path) -> Result<Image, String> {
    use windows::{
        Win32::{Graphics::Imaging::*, System::Com::*},
        core::PCWSTR,
    };
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory: {e}"))?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        let frame = decoder.GetFrame(0).map_err(|e| format!("frame {}: {e}", path.display()))?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(|e| format!("size: {e}"))?;
        let conv = factory.CreateFormatConverter().map_err(|e| format!("converter: {e}"))?;
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .map_err(|e| format!("convert: {e}"))?;
        let stride = w * 4;
        let mut img = Image::new(w, h);
        conv.CopyPixels(std::ptr::null(), stride, &mut img.data)
            .map_err(|e| format!("pixels: {e}"))?;
        Ok(img)
    }
}

fn write_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(tag);
    hasher.update(payload);
    out.extend_from_slice(&hasher.finalize().to_be_bytes());
}

/// Fast, lossless RGBA8 PNG encoder (filter 0, fast deflate) — zero external PNG crate needed.
pub fn save_png(path: &Path, img: &Image) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    let row_bytes = (img.w as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * img.h as usize);
    for y in 0..img.h as usize {
        raw.push(0); // filter type: None
        let start = y * row_bytes;
        raw.extend_from_slice(&img.data[start..start + row_bytes]);
    }
    let mut enc = ZlibEncoder::new(Vec::with_capacity(raw.len() / 2), Compression::fast());
    enc.write_all(&raw).map_err(|e| format!("zlib: {e}"))?;
    let idat = enc.finish().map_err(|e| format!("zlib finish: {e}"))?;

    let mut out = Vec::with_capacity(idat.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]); // PNG signature
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&img.w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&img.h.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &idat);
    write_chunk(&mut out, b"IEND", &[]);
    fs::write(path, out).map_err(|e| format!("write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trips_via_wic() {
        let mut img = Image::new(8, 6);
        let i = (2 * 8 + 3) * 4;
        img.data[i..i + 4].copy_from_slice(&[12, 200, 99, 180]);
        let path = std::env::temp_dir().join("cyber_bg_test_rt.png");
        save_png(&path, &img).unwrap();
        let loaded = load_rgba(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!((loaded.w, loaded.h), (8, 6));
        assert_eq!(&loaded.data[i..i + 4], &[12, 200, 99, 180]);
    }
}
