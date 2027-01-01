// What the sleep cover looks like: the dimmed wallpaper, and the clock on it. Used by sleep.rs.
// The script draws with System.Drawing, which is .NET's name for GDI+. This makes the same GDI+ calls with the same
// numbers, in the same order, so the picture is the same one pixel for pixel. What looks odd here (an Art that is drawn
// through a second picture, fonts that are made again for every frame) is the script's way of doing it.

use std::io;
use std::path::Path;
use std::ptr;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Graphics::GdiPlus::{
    self, FontStyleRegular, GdipCreateBitmapFromScan0, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreateLineBrushFromRectWithAngleI,
    GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily, GdipDeleteGraphics,
    GdipDisposeImage, GdipDrawImageRectI, GdipDrawString, GdipFillRectangleI,
    GdipGetGenericFontFamilySansSerif, GdipGetImageGraphicsContext, GdipGetImageHeight,
    GdipGetImageWidth, GdipGraphicsClear, GdipLoadImageFromStream, GdipMeasureString,
    GdipSetInterpolationMode, GdipSetTextRenderingHint, GdipStringFormatGetGenericTypographic,
    GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBrush, GpFont, GpFontFamily,
    GpGraphics, GpImage, GpStringFormat, InterpolationModeHighQualityBicubic, RectF, Status,
    TextRenderingHintAntiAliasGridFit, UnitPixel, WrapModeTile,
};
use windows::Win32::System::Com::{STGM_READ, STGM_SHARE_DENY_NONE};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;

/// PixelFormat32bppARGB, which the crate leaves out: what .NET's `new Bitmap(w, h)` is.
const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
const BLACK: u32 = 0xFF00_0000;
/// The two ends of the picture that stands in for the wallpaper, and how it is turned.
const GRADIENT: (u32, u32, f32) = (0xFF12_1628, 0xFF04_0408, 20.0);
/// The time's font, its size in pixels, and its colour: white, mostly see-through.
const TIME: (PCWSTR, f32, u32) = (w!("Segoe UI Light"), 96.0, 0x3CFF_FFFF);
const DATE: (PCWSTR, f32, u32) = (w!("Segoe UI"), 28.0, 0x28FF_FFFF);
/// From the bottom of the time to the top of the date.
const GAP: f32 = 14.0;

// ---------- the numbers ----------

/// How dark the shade over the wallpaper is, 0 to 255. `dim` can be any number.
fn shade(dim: f64) -> u8 {
    // A tie goes to the even neighbour, as .NET rounds. NaN ends up as 0.
    (dim.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8
}

/// Where a picture goes so that it fills w x h and is centred, with what sticks out cut off: x, y, width, height.
/// None for a picture that has no size.
fn cover_crop(w: i32, h: i32, picture: (u32, u32)) -> Option<(i32, i32, i32, i32)> {
    let (pw, ph) = (f64::from(picture.0), f64::from(picture.1));
    if pw < 1.0 || ph < 1.0 {
        return None;
    }
    let scale = (f64::from(w) / pw).max(f64::from(h) / ph);
    let (dw, dh) = ((pw * scale) as i32, (ph * scale) as i32);
    Some((w.saturating_sub(dw) / 2, h.saturating_sub(dh) / 2, dw, dh))
}

/// Where the time and the date go: the top left corner of each. `time` and `date` are their sizes.
fn clock_places(
    (w, h): (i32, i32),
    time: (f32, f32),
    date: (f32, f32),
    offset: (i32, i32),
) -> [(f32, f32); 2] {
    let total = time.1 + GAP + date.1;
    let centre = w as f32 / 2.0 + offset.0 as f32;
    let top = (h as f32 - total) / 2.0 + offset.1 as f32;
    [
        (centre - time.0 / 2.0, top),
        (centre - date.0 / 2.0, top + time.1 + GAP),
    ]
}

// ---------- GDI+ ----------

/// What .NET says about a GDI+ call that failed.
fn words(status: Status) -> &'static str {
    match status {
        GdiPlus::InvalidParameter => "Parameter is not valid.",
        GdiPlus::OutOfMemory => "Out of memory.",
        GdiPlus::ObjectBusy => "Object is currently in use elsewhere.",
        GdiPlus::InsufficientBuffer => "Buffer is too small (internal GDI+ error).",
        GdiPlus::NotImplemented => "Not implemented.",
        GdiPlus::WrongState => "Bitmap region is already locked.",
        GdiPlus::Aborted => "Function was ended.",
        GdiPlus::FileNotFound => "File not found.",
        GdiPlus::ValueOverflow => "Overflow error.",
        GdiPlus::AccessDenied => "File access is denied.",
        GdiPlus::UnknownImageFormat => "Image format is unknown.",
        _ => "A generic error occurred in GDI+.",
    }
}

fn done(status: Status) -> Result<(), Status> {
    if status == GdiPlus::Ok {
        Ok(())
    } else {
        Err(status)
    }
}

/// Something GDI+ made, which is given back when this is dropped.
struct Made<T> {
    it: *mut T,
    give_back: unsafe fn(*mut T) -> Status,
}

impl<T> Made<T> {
    /// `make` is a GDI+ call that puts what it makes in the pointer it is given.
    fn by(
        give_back: unsafe fn(*mut T) -> Status,
        make: impl FnOnce(*mut *mut T) -> Status,
    ) -> Result<Self, Status> {
        let mut it = ptr::null_mut();
        done(make(&mut it))?;
        if it.is_null() {
            return Err(GdiPlus::GenericError);
        }
        Ok(Self { it, give_back })
    }
}

impl<T> Drop for Made<T> {
    fn drop(&mut self) {
        // SAFETY: GDI+ made it, and nothing uses it after this. It is still started: Art drops it last.
        unsafe { (self.give_back)(self.it) };
    }
}

/// GDI+, started. It has a thread and memory of its own, which go when this is dropped.
struct Started(usize);

impl Started {
    fn new() -> Result<Self, Status> {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token = 0;
        // SAFETY: a plain call. There is no output, because GDI+ keeps its thread to itself.
        done(unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) })?;
        Ok(Self(token))
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: once for every start, when nothing that GDI+ made is left.
        unsafe { GdiplusShutdown(self.0) };
    }
}

fn graphics_of(image: &Made<GpImage>) -> Result<Made<GpGraphics>, Status> {
    // SAFETY: the picture is there for as long as the caller holds it, which is longer than the graphics.
    Made::by(GdipDeleteGraphics, |it| unsafe {
        GdipGetImageGraphicsContext(image.it, it)
    })
}

fn solid(colour: u32) -> Result<Made<GpBrush>, Status> {
    // SAFETY: a plain call. Every kind of brush is a GpBrush (they are one class in GDI+, and its subclasses).
    Made::by(GdipDeleteBrush, |it| unsafe {
        GdipCreateSolidFill(colour, it.cast())
    })
}

/// Opens a picture and draws it over all of `onto`, as the script does. The error is in the script's words.
fn draw_wallpaper(onto: &Made<GpGraphics>, w: i32, h: i32, file: &Path) -> Result<(), String> {
    // SAFETY: a plain call. What comes back counts its own users.
    let stream = unsafe {
        SHCreateStreamOnFileEx(
            &HSTRING::from(file),
            (STGM_READ | STGM_SHARE_DENY_NONE).0,
            0,
            false,
            None,
        )
    }
    .map_err(|error| file_words(file, &io::Error::from_raw_os_error(win32_code(&error))))?;
    let draw = || {
        // SAFETY: GDI+ is started and everything handed in is there until the call returns. GDI+ keeps hold of the
        // stream for as long as it needs it.
        unsafe {
            let image = Made::by(GdipDisposeImage, |it| GdipLoadImageFromStream(&stream, it))?;
            let mut size = (0, 0);
            done(GdipGetImageWidth(image.it, &mut size.0))?;
            done(GdipGetImageHeight(image.it, &mut size.1))?;
            let (x, y, dw, dh) = cover_crop(w, h, size).ok_or(GdiPlus::InvalidParameter)?;
            done(GdipSetInterpolationMode(
                onto.it,
                InterpolationModeHighQualityBicubic,
            ))?;
            done(GdipDrawImageRectI(onto.it, image.it, x, y, dw, dh))
        }
    };
    draw().map_err(|status| words(status).to_string())
}

/// The code of a Windows error inside an HRESULT, or the HRESULT when it is none.
fn win32_code(error: &windows::core::Error) -> i32 {
    let code = error.code().0;
    if code as u32 & 0xFFFF_0000 == 0x8007_0000 {
        code & 0xFFFF
    } else {
        code
    }
}

/// What .NET says about a file that can't be read.
pub fn file_words(file: &Path, error: &io::Error) -> String {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let file = file.display();
    match error.raw_os_error() {
        Some(ERROR_ACCESS_DENIED) => format!("Access to the path '{file}' is denied."),
        Some(ERROR_SHARING_VIOLATION) => format!(
            "The process cannot access the file '{file}' because it is being used by another process."
        ),
        _ => error.to_string(),
    }
}

/// What the clock says, and how far it is from the middle, in pixels.
#[derive(Debug, PartialEq, Clone)]
pub struct Clock {
    pub time: String,
    pub date: String,
    pub offset: (i32, i32),
}

/// The dimmed wallpaper, as large as the screen it is for. It is all the memory the cover needs, and holds GDI+.
pub struct Art {
    // In this order: what GDI+ made goes before GDI+ itself.
    image: Made<GpImage>,
    _gdiplus: Started,
}

impl Art {
    /// Without a wallpaper, or with one that can't be used, it is a dark gradient. `error` is called with the reason
    /// for the second. None when not even that can be made.
    pub fn new(
        w: i32,
        h: i32,
        wallpaper: Option<&Path>,
        dim: f64,
        error: impl FnOnce(String),
    ) -> Option<Self> {
        let gdiplus = Started::new().ok()?;
        let make = || {
            // SAFETY: plain calls, and GDI+ is started. Without a place for the pixels it makes one.
            let image = Made::by(GdipDisposeImage, |it| unsafe {
                GdipCreateBitmapFromScan0(w, h, 0, PIXEL_FORMAT_32BPP_ARGB, None, it.cast())
            })?;
            let on = graphics_of(&image)?;
            // SAFETY: as above.
            done(unsafe { GdipGraphicsClear(on.it, BLACK) })?;
            let drawn = wallpaper
                .is_some_and(|file| draw_wallpaper(&on, w, h, file).map_err(error).is_ok());
            if !drawn {
                let all = GdiPlus::Rect {
                    X: 0,
                    Y: 0,
                    Width: w,
                    Height: h,
                };
                let (from, to, angle) = GRADIENT;
                // SAFETY: as above.
                let brush = Made::<GpBrush>::by(GdipDeleteBrush, |it| unsafe {
                    GdipCreateLineBrushFromRectWithAngleI(
                        &all,
                        from,
                        to,
                        angle,
                        false,
                        WrapModeTile,
                        it.cast(),
                    )
                })?;
                // SAFETY: as above.
                done(unsafe { GdipFillRectangleI(on.it, brush.it, 0, 0, w, h) })?;
            }
            let brush = solid(u32::from(shade(dim)) << 24)?;
            // SAFETY: as above.
            done(unsafe { GdipFillRectangleI(on.it, brush.it, 0, 0, w, h) })?;
            Ok::<_, Status>(image)
        };
        make().ok().map(|image| Self {
            image,
            _gdiplus: gdiplus,
        })
    }

    /// Draws the cover as it is to be seen.
    fn draw(&self, onto: HDC, w: i32, h: i32, clock: Option<&Clock>) -> Result<(), Status> {
        // SAFETY: the HDC is the caller's, who keeps it until this returns. The rest as in `new`.
        unsafe {
            let on = Made::by(GdipDeleteGraphics, |it| GdipCreateFromHDC(onto, it))?;
            done(GdipDrawImageRectI(on.it, self.image.it, 0, 0, w, h))?;
            let Some(clock) = clock else { return Ok(()) };
            done(GdipSetTextRenderingHint(
                on.it,
                TextRenderingHintAntiAliasGridFit,
            ))?;
            // GDI+ keeps this one: it is not given back.
            let mut format = ptr::null_mut();
            done(GdipStringFormatGetGenericTypographic(&mut format))?;
            let time = Text::new(&on, format, &clock.time, TIME)?;
            let date = Text::new(&on, format, &clock.date, DATE)?;
            let [time_at, date_at] = clock_places((w, h), time.size, date.size, clock.offset);
            time.draw(&on, format, time_at)?;
            date.draw(&on, format, date_at)
        }
    }
}

/// A font that Windows has, or its plain one without the name, as .NET does it.
fn font(name: PCWSTR, size: f32) -> Result<Made<GpFont>, Status> {
    // SAFETY: plain calls, and GDI+ is started. The font doesn't need the family once it is made.
    unsafe {
        let family: Made<GpFontFamily> = Made::by(GdipDeleteFontFamily, |it| {
            GdipCreateFontFamilyFromName(name, ptr::null_mut(), it)
        })
        .or_else(|_| {
            Made::by(GdipDeleteFontFamily, |it| {
                GdipGetGenericFontFamilySansSerif(it)
            })
        })?;
        Made::by(GdipDeleteFont, |it| {
            GdipCreateFont(family.it, size, FontStyleRegular.0, UnitPixel, it)
        })
    }
}

/// A line of the clock.
struct Text {
    units: Vec<u16>,
    font: Made<GpFont>,
    brush: Made<GpBrush>,
    size: (f32, f32),
}

impl Text {
    fn new(
        on: &Made<GpGraphics>,
        format: *const GpStringFormat,
        text: &str,
        (name, size, colour): (PCWSTR, f32, u32),
    ) -> Result<Self, Status> {
        let mut text = Self {
            units: text.encode_utf16().collect(),
            font: font(name, size)?,
            brush: solid(colour)?,
            size: (0.0, 0.0),
        };
        if !text.units.is_empty() {
            let (mut bounds, mut fitted, mut lines) = (RectF::default(), 0, 0);
            // SAFETY: GDI+ is started, and everything handed in is there until the call returns. The text comes with
            // its length.
            done(unsafe {
                GdipMeasureString(
                    on.it,
                    PCWSTR(text.units.as_ptr()),
                    text.units.len() as i32,
                    text.font.it,
                    &RectF::default(),
                    format,
                    &mut bounds,
                    &mut fitted,
                    &mut lines,
                )
            })?;
            text.size = (bounds.Width, bounds.Height);
        }
        Ok(text)
    }

    fn draw(
        &self,
        on: &Made<GpGraphics>,
        format: *const GpStringFormat,
        (x, y): (f32, f32),
    ) -> Result<(), Status> {
        if self.units.is_empty() {
            return Ok(());
        }
        let at = RectF {
            X: x,
            Y: y,
            ..Default::default()
        };
        // SAFETY: as in `new`.
        done(unsafe {
            GdipDrawString(
                on.it,
                PCWSTR(self.units.as_ptr()),
                self.units.len() as i32,
                self.font.it,
                &at,
                format,
                self.brush.it,
            )
        })
    }
}

// ---------- a frame ----------

/// The cover as it is to be seen, drawn out of sight, so that the screen goes from one to the next in one go.
pub struct Frame {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    w: i32,
    h: i32,
    /// The pixels: w * h of them, blue first. The bitmap's.
    #[cfg_attr(not(test), allow(dead_code))]
    bits: *const u8,
}

impl Frame {
    /// Black without an Art, or where drawing it failed. None when there is no memory for it.
    pub fn new(art: Option<&Art>, w: i32, h: i32, clock: Option<&Clock>) -> Option<Self> {
        if w < 1 || h < 1 {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // Less than 0: the top row comes first.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: plain calls. What is made is given back here or when the Frame is dropped. New pixels are all 0,
        // which is black.
        let frame = unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut bits = ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            Self {
                dc,
                bitmap,
                before: SelectObject(dc, bitmap.into()),
                w,
                h,
                bits: bits.cast(),
            }
        };
        if let Some(art) = art {
            // What is missing stays as it was: a clock that can't be drawn is no reason to show no cover.
            let _ = art.draw(frame.dc, w, h, clock);
        }
        Some(frame)
    }

    pub fn copy_to(&self, screen: HDC) {
        // SAFETY: both are there until the call returns. One that fails leaves the screen as it is.
        let _ = unsafe { BitBlt(screen, 0, 0, self.w, self.h, Some(self.dc), 0, 0, SRCCOPY) };
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: they are this Frame's own, and nobody else has them. A bitmap can only go once it is out of its DC.
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

// ---------- tests ----------
// These draw, but only into memory. testdata/sleep-golden.txt has what the script itself made of the same wallpapers:
// see sleep.rs.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleep::tests::{english, golden, live};
    use std::fs;
    use std::path::PathBuf;

    fn hex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
            .collect()
    }

    /// Blue, green, red and a byte that means nothing of every pixel.
    fn pixels(frame: &Frame) -> &[u8] {
        // SAFETY: the bitmap is w * h pixels of 4 bytes, and is there as long as the frame is.
        unsafe { std::slice::from_raw_parts(frame.bits, (frame.w * frame.h * 4) as usize) }
    }

    /// The golden file's wallpapers as files, in a folder that goes when this is dropped.
    struct Wallpapers(PathBuf);

    impl Wallpapers {
        fn new(test: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("sleep-{test}-{}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            for part in golden("wallpaper") {
                fs::write(folder.join(&part[0]), hex(&part[1])).unwrap();
            }
            Self(folder)
        }

        fn art(&self, name: &str, w: i32, h: i32, dim: f64) -> (Art, String) {
            let file = self.0.join(name);
            let mut said = "-".to_string();
            let art = Art::new(w, h, (name != "none").then_some(&file), dim, |why| {
                said = format!("error wallpaper: {why}");
            });
            (art.unwrap(), said)
        }
    }

    impl Drop for Wallpapers {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_golden_picture_is_the_scripts() {
        let wallpapers = Wallpapers::new("pictures");
        let (mut same, mut bad) = (0, 0);
        for part in golden("picture") {
            let [name, w, h, dim, said, theirs] = &part[..] else {
                panic!("{part:?}");
            };
            let (w, h) = (w.parse().unwrap(), h.parse().unwrap());
            let (art, error) = wallpapers.art(name, w, h, dim.parse().unwrap());
            assert_eq!(&error, said, "{name}");
            let frame = Frame::new(Some(&art), w, h, None).unwrap();
            let theirs = hex(theirs);
            assert_eq!(theirs.len(), (w * h * 3) as usize);
            for (at, (ours, theirs)) in pixels(&frame).chunks(4).zip(theirs.chunks(3)).enumerate() {
                // One off is let through: another version of GDI+ may round differently. On the PC the vectors were made
                // on there is no difference, which the live test checks on much larger pictures.
                let near = ours.iter().zip(theirs).all(|(a, b)| a.abs_diff(*b) <= 1);
                assert!(
                    near,
                    "{name} {w}x{h} dim {dim}, pixel {at}: {ours:?} {theirs:?}"
                );
            }
            same += 1;
            bad += usize::from(said != "-");
        }
        assert!(same >= 15 && bad == 2, "{same} {bad}");
    }

    #[test]
    fn every_golden_dim_lets_as_much_through_as_the_scripts() {
        let wallpapers = Wallpapers::new("dims");
        let mut dims = 0;
        for part in golden("dim") {
            let (dim, left): (f64, u8) = (part[0].parse().unwrap(), part[1].parse().unwrap());
            assert_eq!(255 - shade(dim), left, "{dim}");
            let (art, _) = wallpapers.art("white.png", 4, 4, dim);
            let frame = Frame::new(Some(&art), 4, 4, None).unwrap();
            assert_eq!(pixels(&frame)[20..23], [left; 3], "{dim}");
            dims += 1;
        }
        assert!(dims >= 19);
        assert_eq!(shade(f64::NAN), 0);
        assert_eq!((shade(f64::INFINITY), shade(f64::NEG_INFINITY)), (255, 0));
    }

    #[test]
    fn every_golden_clock_is_where_the_scripts_is() {
        let mut clocks = 0;
        for part in golden("clock") {
            let number = |at: usize| part[at].parse::<f32>().unwrap();
            let whole = |at: usize| part[at].parse::<i32>().unwrap();
            let places = clock_places(
                (whole(0), whole(1)),
                (number(2), number(3)),
                (number(4), number(5)),
                (whole(6), whole(7)),
            );
            let theirs = [(number(8), number(9)), (number(10), number(11))];
            assert_eq!(places, theirs, "{part:?}");
            clocks += 1;
        }
        assert!(clocks >= 8);
    }

    #[test]
    fn the_fonts_are_the_scripts() {
        let ours = [TIME, DATE].map(|(name, size, colour)| {
            // SAFETY: both are texts in the program itself.
            let name = unsafe { name.to_string() }.unwrap();
            vec![name, size.to_string(), format!("{colour:08x}")]
        });
        assert_eq!(golden("font").collect::<Vec<_>>(), ours);
    }

    #[test]
    fn the_gradient_is_the_scripts() {
        let (from, to, angle) = GRADIENT;
        let ours = [
            format!("{from:08x}"),
            format!("{to:08x}"),
            angle.to_string(),
        ];
        assert_eq!(golden("gradient").collect::<Vec<_>>(), [ours]);
    }

    #[test]
    fn the_crop_fills_the_screen_and_is_centred() {
        assert_eq!(
            cover_crop(2560, 720, (3840, 2160)),
            Some((0, -360, 2560, 1440))
        );
        assert_eq!(
            cover_crop(2560, 720, (1000, 2000)),
            Some((0, -2200, 2560, 5120))
        );
        assert_eq!(
            cover_crop(2560, 720, (5000, 720)),
            Some((-1220, 0, 5000, 720))
        );
        assert_eq!(cover_crop(2560, 720, (2560, 720)), Some((0, 0, 2560, 720)));
        // No size, and far too much of it.
        for nothing in [(0, 0), (0, 5), (5, 0)] {
            assert_eq!(cover_crop(2560, 720, nothing), None);
        }
        assert!(cover_crop(i32::MAX, i32::MAX, (1, u32::MAX)).is_some());
        assert!(cover_crop(-1, i32::MIN, (u32::MAX, 1)).is_some());
    }

    /// The clock is there, in the middle, and moves with its offset.
    #[test]
    fn the_clock_is_drawn_over_the_picture_where_it_belongs() {
        let wallpapers = Wallpapers::new("clock");
        let (art, _) = wallpapers.art("none", 800, 300, 1.0);
        let middle = |offset: Option<(i32, i32)>| {
            let clock = offset.map(|offset| Clock {
                time: "10:08".into(),
                date: "Saturday, Mar 14".into(),
                offset,
            });
            let frame = Frame::new(Some(&art), 800, 300, clock.as_ref()).unwrap();
            let lit: Vec<(i32, i32)> = pixels(&frame)
                .chunks(4)
                .zip(0..)
                .filter(|(pixel, _)| pixel[0] > 20)
                .map(|(_, at)| (at % 800, at / 800))
                .collect();
            let edges = |side: fn(&(i32, i32)) -> i32| {
                let (min, max) = (lit.iter().map(side).min()?, lit.iter().map(side).max()?);
                Some((min + max) / 2)
            };
            Some((edges(|at| at.0)?, edges(|at| at.1)?))
        };
        assert_eq!(middle(None), None);
        let (x, y) = middle(Some((0, 0))).unwrap();
        assert!(
            (380..=420).contains(&x) && (120..=180).contains(&y),
            "{x} {y}"
        );
        assert_eq!(middle(Some((-30, 16))), Some((x - 30, y + 16)));
    }

    #[test]
    fn what_cant_be_made_is_none_and_no_end() {
        for (w, h) in [
            (0, 0),
            (-5, 7),
            (7, -5),
            (i32::MIN, i32::MIN),
            (i32::MAX, i32::MAX),
        ] {
            assert!(Art::new(w, h, None, 0.5, |_| {}).is_none(), "{w} {h}");
            assert!(Frame::new(None, w, h, None).is_none(), "{w} {h}");
        }
        // Without a picture the cover is black.
        let frame = Frame::new(None, 9, 9, None).unwrap();
        assert!(pixels(&frame).iter().all(|byte| *byte == 0));
        // A file that goes between the look at it and its opening.
        let mut said = String::new();
        let gone = std::env::temp_dir().join("sleep-no-such-file.png");
        let art = Art::new(9, 9, Some(&gone), 0.5, |why| said = why);
        assert!(art.is_some() && !said.is_empty(), "{said}");
    }

    #[test]
    fn a_file_that_cant_be_read_is_told_in_the_scripts_words() {
        let words = |code| file_words(Path::new(r"C:\a.jpg"), &io::Error::from_raw_os_error(code));
        assert_eq!(words(5), r"Access to the path 'C:\a.jpg' is denied.");
        assert_eq!(
            words(32),
            r"The process cannot access the file 'C:\a.jpg' because it is being used by another process."
        );
        assert!(!words(1117).is_empty());
    }

    #[test]
    #[ignore = "compares with the script on this PC: takes a while, and depends on the PC's fonts"]
    fn sleep_live_every_frame_is_the_scripts_pixel_for_pixel() {
        let folder = live("-Frames");
        let mut frames = 0;
        for line in fs::read_to_string(folder.join("frames.txt"))
            .unwrap()
            .lines()
        {
            let part: Vec<&str> = line.split('\t').collect();
            let [raw, file, w, h, dim, when, dx, dy, clock, said] = part[..] else {
                panic!("{line}");
            };
            let number = |text: &str| text.parse::<i32>().unwrap();
            let (w, h) = (number(w), number(h));
            let mut error = "-".to_string();
            let file = Some(Path::new(file)).filter(|file| file.is_file());
            let art = Art::new(w, h, file, dim.parse().unwrap(), |why| {
                error = format!("out error wallpaper: {why}");
            });
            let (time, date) = english(when);
            let offset = (number(dx), number(dy));
            let clock = (clock == "True").then_some(Clock { time, date, offset });
            let frame = Frame::new(art.as_ref(), w, h, clock.as_ref()).unwrap();
            let theirs = fs::read(folder.join(raw)).unwrap();
            let ours = pixels(&frame);
            assert_eq!(ours.len(), theirs.len());
            let different = ours
                .chunks(4)
                .zip(theirs.chunks(4))
                .filter(|(a, b)| a[..3] != b[..3])
                .count();
            println!("{different} pixels differ: {line}");
            assert_eq!((different, error.as_str()), (0, said), "{line}");
            frames += 1;
        }
        fs::remove_dir_all(&folder).unwrap();
        assert!(frames >= 36, "{frames}");
    }
}
