//! The tray icon, drawn with what is left: a hat inside a ring on a black rounded square, the ring filled clockwise from 12
//! o'clock with the mean of what is left of each provider's ring limit (model::icon_level), the rest a dark groove. The same
//! shapes as icons/ (scripts/make-icons.mjs draws those, with the ring a little used, the look before anything is read).

use windows::core::Result;
use windows::Win32::Foundation::{RECT, TRUE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};
use windows_numerics::{Matrix3x2, Vector2};

/** What the ring shows before anything is read (as icons/ do): a little used */
pub const USUAL: f64 = 0.72;

/** A shape: its first point, then cubic Bézier pieces (two control points and an end), closed */
type Shape = ((f32, f32), &'static [[f32; 6]]);

// In a 64 × 64 box, as in scripts/make-icons.mjs
const CROWN: Shape = (
    (19.0, 39.0),
    &[
        [19.0, 30.0, 20.0, 23.0, 24.0, 19.5],
        [27.0, 17.0, 29.5, 20.0, 32.0, 20.0],
        [34.5, 20.0, 37.0, 17.0, 40.0, 19.5],
        [44.0, 23.0, 45.0, 30.0, 45.0, 39.0],
    ],
);
const BRIM: Shape = (
    (5.0, 40.5),
    &[
        [5.0, 36.5, 15.0, 37.5, 32.0, 37.5],
        [49.0, 37.5, 59.0, 36.5, 59.0, 40.5],
        [59.0, 45.0, 46.0, 46.5, 32.0, 46.5],
        [18.0, 46.5, 5.0, 45.0, 5.0, 40.5],
    ],
);
const BAND: [f32; 4] = [19.4, 31.5, 44.6, 36.5];
const CORNER: f32 = 14.0;

const BG: &str = "#111114";
const GROOVE: &str = "#2a2a2d";
const RING: &str = "#9aa0ff";
const HAT: &str = "#ffffff";
const BAND_COLOR: &str = "#34343a";

/** Large sizes: a thin ring and a hat band; small ones: a thicker ring, a slightly larger hat, no band */
struct Look {
    r: f32,
    stroke: f32,
    hat: f32,
    band: bool,
}

fn look(size: i32) -> Look {
    if size >= 48 {
        Look {
            r: 24.0,
            stroke: 5.0,
            hat: 0.62,
            band: true,
        }
    } else {
        Look {
            r: 24.5,
            stroke: 6.75,
            hat: 0.67,
            band: false,
        }
    }
}

/** What is left, in whole percents: the icon is made again only when this changes */
pub fn percent(left: Option<f64>) -> u32 {
    let l = left.filter(|l| l.is_finite()).unwrap_or(USUAL);
    (l.clamp(0.0, 1.0) * 100.0).round() as u32
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn color(hex: &str) -> D2D1_COLOR_F {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    D2D1_COLOR_F {
        r: ((v >> 16) & 255) as f32 / 255.0,
        g: ((v >> 8) & 255) as f32 / 255.0,
        b: (v & 255) as f32 / 255.0,
        a: 1.0,
    }
}

fn scale(s: f32, cx: f32, cy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: s,
        M12: 0.0,
        M21: 0.0,
        M22: s,
        M31: cx * (1.0 - s),
        M32: cy * (1.0 - s),
    }
}

unsafe fn shape(d2d: &ID2D1Factory, s: Shape) -> Result<ID2D1PathGeometry> {
    let g = d2d.CreatePathGeometry()?;
    let sink = g.Open()?;
    sink.BeginFigure(pt(s.0 .0, s.0 .1), D2D1_FIGURE_BEGIN_FILLED);
    for c in s.1 {
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: pt(c[0], c[1]),
            point2: pt(c[2], c[3]),
            point3: pt(c[4], c[5]),
        });
    }
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;
    Ok(g)
}

/** Draws the icon into the render target (bound to a size × size bitmap) */
unsafe fn draw(d2d: &ID2D1Factory, rt: &ID2D1DCRenderTarget, size: i32, pct: u32) -> Result<()> {
    let l = look(size);
    let k = size as f32 / 64.0;
    let brush = |hex: &str| rt.CreateSolidColorBrush(&color(hex), None);
    rt.SetTransform(&scale(k, 0.0, 0.0));
    rt.Clear(Some(&D2D1_COLOR_F::default()));
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: 64.0,
                bottom: 64.0,
            },
            radiusX: CORNER,
            radiusY: CORNER,
        },
        &brush(BG)?,
    );
    // The groove, then what is left over it (clockwise from 12 o'clock, flat ends)
    let ring = D2D1_ELLIPSE {
        point: pt(32.0, 32.0),
        radiusX: l.r,
        radiusY: l.r,
    };
    let left = pct.min(100) as f32 / 100.0;
    if left < 1.0 {
        rt.DrawEllipse(&ring, &brush(GROOVE)?, l.stroke, None);
    }
    if left >= 1.0 {
        rt.DrawEllipse(&ring, &brush(RING)?, l.stroke, None);
    } else if left > 0.0 {
        let at = |f: f32| {
            let t = f * std::f32::consts::TAU;
            pt(32.0 + l.r * t.sin(), 32.0 - l.r * t.cos())
        };
        let g = d2d.CreatePathGeometry()?;
        let sink = g.Open()?;
        sink.BeginFigure(at(0.0), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: at(left),
            size: D2D_SIZE_F {
                width: l.r,
                height: l.r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if left > 0.5 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        rt.DrawGeometry(&g, &brush(RING)?, l.stroke, None);
    }
    // The hat, scaled about (32, 33)
    rt.SetTransform(&(scale(l.hat, 32.0, 33.0) * scale(k, 0.0, 0.0)));
    let hat = brush(HAT)?;
    rt.FillGeometry(&shape(d2d, BRIM)?, &hat, None);
    rt.FillGeometry(&shape(d2d, CROWN)?, &hat, None);
    if l.band {
        rt.FillRectangle(
            &D2D_RECT_F {
                left: BAND[0],
                top: BAND[1],
                right: BAND[2],
                bottom: BAND[3],
            },
            &brush(BAND_COLOR)?,
        );
    }
    Ok(())
}

/** The icon at `size` pixels with `pct` percent left */
pub fn make(size: i32, pct: u32) -> Result<HICON> {
    let size = size.clamp(8, 256);
    unsafe {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let rt = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        })?;
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color_bmp = match CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e);
            }
        };
        let old = SelectObject(dc, color_bmp.into());
        let drawn = (|| -> Result<()> {
            rt.BindDC(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: size,
                    bottom: size,
                },
            )?;
            rt.BeginDraw();
            let d = draw(&d2d, &rt, size, pct);
            rt.EndDraw(None, None)?;
            d
        })();
        let _ = GdiFlush();
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        if let Err(e) = drawn {
            let _ = DeleteObject(color_bmp.into());
            return Err(e);
        }
        // Icons take colours not multiplied by their alpha
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        // The AND mask, for drawing that doesn't use the alpha: set where the icon is clear (rows of whole 16-bit words)
        let stride = ((size + 15) / 16 * 2) as usize;
        let mut mask_bits = vec![0u8; stride * size as usize];
        for (i, p) in px.chunks_exact(4).enumerate() {
            if p[3] == 0 {
                let (x, y) = (i % size as usize, i / size as usize);
                mask_bits[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color_bmp,
        });
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color_bmp.into());
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_is_kept_in_whole_percents_and_reads_its_usual_look_without_data() {
        assert_eq!(percent(None), 72);
        assert_eq!(percent(Some(f64::NAN)), 72);
        assert_eq!(percent(Some(0.0)), 0);
        assert_eq!(percent(Some(0.004)), 0);
        assert_eq!(percent(Some(0.456)), 46);
        assert_eq!(percent(Some(1.2)), 100);
        assert_eq!(percent(Some(-0.1)), 0);
    }

    /** The icon's AND mask, a bit per pixel (rows of whole 16-bit words, top row first) */
    fn mask(icon: HICON, size: i32) -> Vec<u8> {
        use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo};
        unsafe {
            let mut info = ICONINFO::default();
            GetIconInfo(icon, &mut info).unwrap();
            let mut bits = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
            let n = GetBitmapBits(info.hbmMask, bits.len() as i32, bits.as_mut_ptr() as *mut _);
            assert_eq!(n as usize, bits.len());
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            let _ = DestroyIcon(icon);
            bits
        }
    }

    #[test]
    fn the_mask_is_set_where_the_icon_is_clear() {
        let size = 64;
        let m = mask(make(size, 50).unwrap(), size);
        let set = |x: usize, y: usize| m[y * 8 + x / 8] & (0x80 >> (x % 8)) != 0;
        assert!(set(0, 0), "the corner");
        assert!(!set(32, 32), "the middle");
        assert!(!set(32, 4), "the square");
    }

    /** The icon's pixels (BGRA, top row first) */
    fn pixels(icon: HICON, size: i32) -> Vec<u8> {
        use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo};
        unsafe {
            let mut info = ICONINFO::default();
            GetIconInfo(icon, &mut info).unwrap();
            let dc = CreateCompatibleDC(None);
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size,
                    biHeight: -size,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut px = vec![0u8; (size * size * 4) as usize];
            let rows = GetDIBits(
                dc,
                info.hbmColor,
                0,
                size as u32,
                Some(px.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            assert_eq!(rows, size);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            let _ = DestroyIcon(icon);
            px
        }
    }

    #[test]
    fn the_icon_draws_the_hat_and_what_is_left_of_the_ring() {
        let size = 64;
        let px = pixels(make(size, 50).unwrap(), size);
        // (x, y) in the 64 box → [b, g, r, a]
        let at = |x: i32, y: i32| {
            let i = ((y * size + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(0, 0)[3], 0, "the corner is clear");
        assert_eq!(at(32, 4), [0x14, 0x11, 0x11, 255], "the square");
        assert_eq!(at(32, 27), [255, 255, 255, 255], "the hat's crown");
        // Half left: the ring at 3 o'clock is filled, at 9 o'clock it is the groove
        assert_eq!(at(56, 32), [0xff, 0xa0, 0x9a, 255], "what is left");
        assert_eq!(at(8, 32), [0x2d, 0x2a, 0x2a, 255], "the groove");
        // Small sizes are made too
        for s in [16, 20, 24, 32] {
            assert_eq!(pixels(make(s, 72).unwrap(), s).len(), (s * s * 4) as usize);
        }
    }
}
