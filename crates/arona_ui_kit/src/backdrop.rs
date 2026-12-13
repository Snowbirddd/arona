//! Live blurred backdrop of the website view, shown behind the Command Bar (`Ctrl+T`).
//!
//! The web view is a native child window that GPUI cannot blur, and the OS blur-behind effect is
//! not reliable (it paints solid black when transparency effects are off). Instead, the Command Bar
//! popup marks itself `WDA_EXCLUDEFROMCAPTURE` and refreshes a downscaled, smoothed screen copy on
//! a background timer whenever the underlying pixels move.

/// How much the snapshot is shrunk before it is smoothed and stretched back up.
const SHRINK: usize = 6;

/// Captures `area` (`[x, y, width, height]` in physical pixels) and returns `(blurred_bmp, raw_bgr)`.
pub fn blurred_snapshot_with_state(area: [i32; 4]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (bgr, sw, sh) = capture_and_blur(area)?;
    let bmp = encode_bmp24(&bgr, sw, sh);
    Some((bmp, bgr))
}

/// Captures `area` and returns:
/// - `None` if screen capture failed,
/// - `Some(None)` if the blurred pixels are unchanged from `prev_bgr` (skip decode & redraw),
/// - `Some(Some(bmp))` (updating `prev_bgr`) when the underlying view changed.
pub fn blurred_frame_if_changed(area: [i32; 4], prev_bgr: &mut Vec<u8>) -> Option<Option<Vec<u8>>> {
    let (bgr, sw, sh) = capture_and_blur(area)?;
    if bgr == *prev_bgr {
        return Some(None);
    }
    let bmp = encode_bmp24(&bgr, sw, sh);
    *prev_bgr = bgr;
    Some(Some(bmp))
}

/// Screen rectangle `[x, y, width, height]` in physical pixels -> a blurred BMP, or `None` if the
/// screen could not be read.
pub fn blurred_snapshot(area: [i32; 4]) -> Option<Vec<u8>> {
    blurred_snapshot_with_state(area).map(|(bmp, _)| bmp)
}

fn capture_and_blur(area: [i32; 4]) -> Option<(Vec<u8>, usize, usize)> {
    let [x, y, w, h] = area;
    if w < 8 || h < 8 || w > 8192 || h > 8192 {
        return None;
    }
    capture_with(x, y, w, h, |bgra| shrink_and_blur(bgra, w as usize, h as usize))
}

#[cfg(windows)]
fn capture_with<R>(x: i32, y: i32, w: i32, h: i32, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    use std::ffi::c_void;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SRCCOPY, SelectObject,
    };

    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative: rows run top to bottom
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let result = match CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) if !bits.is_null() => {
                let old = SelectObject(mem, bitmap.into());
                // Plain SRCCOPY reads DWM's composited desktop without CAPTUREBLT cursor flicker
                // and honors WDA_EXCLUDEFROMCAPTURE on the Command Bar window.
                let copied = BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY).is_ok();
                let _ = GdiFlush();
                let out = copied.then(|| {
                    let bgra = std::slice::from_raw_parts(
                        bits as *const u8,
                        (w as usize) * (h as usize) * 4,
                    );
                    f(bgra)
                });
                SelectObject(mem, old);
                let _ = DeleteObject(bitmap.into());
                out
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

#[cfg(not(windows))]
fn capture_with<R>(
    _x: i32,
    _y: i32,
    _w: i32,
    _h: i32,
    _f: impl FnOnce(&[u8]) -> R,
) -> Option<R> {
    None
}

/// Top-down BGRA (`w * h * 4` bytes) -> top-down BGR, shrunk by `SHRINK` (2x2 tap average per cell
/// for low CPU overhead during live updates), then smoothed with two separable 3x3 box passes.
fn shrink_and_blur(bgra: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let sw = (w / SHRINK).max(1);
    let sh = (h / SHRINK).max(1);
    let mut cur = vec![0u8; sw * sh * 3];
    for sy in 0..sh {
        let y0 = sy * h / sh;
        let y1 = ((sy + 1) * h / sh).max(y0 + 1).min(h);
        let ym = y0 + (y1 - y0) / 2;
        for sx in 0..sw {
            let x0 = sx * w / sw;
            let x1 = ((sx + 1) * w / sw).max(x0 + 1).min(w);
            let xm = x0 + (x1 - x0) / 2;
            let mut sum = [0u32; 3];
            for y in [y0, ym] {
                for x in [x0, xm] {
                    let i = (y * w + x) * 4;
                    sum[0] += bgra[i] as u32;
                    sum[1] += bgra[i + 1] as u32;
                    sum[2] += bgra[i + 2] as u32;
                }
            }
            let o = (sy * sw + sx) * 3;
            cur[o] = (sum[0] / 4) as u8;
            cur[o + 1] = (sum[1] / 4) as u8;
            cur[o + 2] = (sum[2] / 4) as u8;
        }
    }
    let mut scratch = vec![0u8; cur.len()];
    for _ in 0..2 {
        // Horizontal 1D 3-tap box pass: cur -> scratch
        for y in 0..sh {
            let row = y * sw * 3;
            for x in 0..sw {
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(sw - 1);
                let count = (x1 - x0 + 1) as u32;
                let mut sum = [0u32; 3];
                for nx in x0..=x1 {
                    let i = row + nx * 3;
                    sum[0] += cur[i] as u32;
                    sum[1] += cur[i + 1] as u32;
                    sum[2] += cur[i + 2] as u32;
                }
                let o = row + x * 3;
                scratch[o] = (sum[0] / count) as u8;
                scratch[o + 1] = (sum[1] / count) as u8;
                scratch[o + 2] = (sum[2] / count) as u8;
            }
        }
        // Vertical 1D 3-tap box pass: scratch -> cur
        for y in 0..sh {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(sh - 1);
            let count = (y1 - y0 + 1) as u32;
            for x in 0..sw {
                let mut sum = [0u32; 3];
                for ny in y0..=y1 {
                    let i = (ny * sw + x) * 3;
                    sum[0] += scratch[i] as u32;
                    sum[1] += scratch[i + 1] as u32;
                    sum[2] += scratch[i + 2] as u32;
                }
                let o = (y * sw + x) * 3;
                cur[o] = (sum[0] / count) as u8;
                cur[o + 1] = (sum[1] / count) as u8;
                cur[o + 2] = (sum[2] / count) as u8;
            }
        }
    }
    (cur, sw, sh)
}

/// Top-down BGR pixels -> a 24-bit BMP file (rows bottom-up, padded to 4 bytes).
fn encode_bmp24(bgr: &[u8], w: usize, h: usize) -> Vec<u8> {
    let stride = (w * 3 + 3) & !3;
    let image_size = stride * h;
    let mut out = Vec::with_capacity(54 + image_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image_size) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // BI_RGB
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution and palette fields
    for y in (0..h).rev() {
        out.extend_from_slice(&bgr[y * w * 3..(y + 1) * w * 3]);
        out.resize(out.len() + stride - w * 3, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_colour_stays_flat_and_bmp_is_well_formed() {
        let (w, h) = (50, 30);
        let bgra: Vec<u8> = (0..w * h).flat_map(|_| [10u8, 20, 30, 255]).collect();
        let (bgr, sw, sh) = shrink_and_blur(&bgra, w, h);
        assert_eq!((sw, sh), (w / SHRINK, h / SHRINK));
        assert!(bgr.chunks(3).all(|p| p == [10, 20, 30]));
        let bmp = encode_bmp24(&bgr, sw, sh);
        let stride = (sw * 3 + 3) & !3;
        assert_eq!(bmp.len(), 54 + stride * sh);
        assert_eq!(&bmp[..2], b"BM");
    }
}
