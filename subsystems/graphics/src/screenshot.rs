use alloc::vec::Vec;
use core::{ffi::c_void, slice};

use crate::{Error, Manager, Point, Result, lvgl};

/// Maximum number of pixels in a screen capture.
pub const SCREEN_SNAPSHOT_MAX_PIXELS: usize = crate::MAXIMUM_SCREEN_PIXELS;
/// Recommended number of rows for one capture band.
pub const DEFAULT_SCREEN_CAPTURE_BAND_ROWS: u16 = 8;

/// The byte layout of the pixels in a capture band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenCaptureFormat {
    /// Red, green, blue and straight alpha, with one byte per channel.
    Rgba8888,
    /// Native 16-bit color, in little-endian byte order.
    Rgb565,
}

impl ScreenCaptureFormat {
    fn draw_format(self) -> lvgl::lv_color_format_t {
        match self {
            Self::Rgba8888 => lvgl::lv_color_format_t_LV_COLOR_FORMAT_ARGB8888,
            Self::Rgb565 => lvgl::lv_color_format_t_LV_COLOR_FORMAT_RGB565,
        }
    }

    fn is_supported(self) -> bool {
        match self {
            Self::Rgba8888 => lvgl::LV_DRAW_SW_SUPPORT_ARGB8888 != 0,
            Self::Rgb565 => lvgl::LV_DRAW_SW_SUPPORT_RGB565 != 0,
        }
    }

    fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8888 => 4,
            Self::Rgb565 => 2,
        }
    }
}

/// Dimensions and pixel layout of the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenCaptureMetadata {
    pub width: u16,
    pub height: u16,
    pub format: ScreenCaptureFormat,
}

/// An owned RGBA8888 copy of the active screen and its overlays.
#[cfg(not(target_os = "none"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenSnapshot {
    pub width: u16,
    pub height: u16,
    pub pixels_rgba: Vec<u8>,
}

/// A capture that reuses its pixel storage for each band.
///
/// The graphics lock is released between bands so the consumer can wait for
/// output. Changes to widgets can appear in the following bands. A change to
/// the active screen or display dimensions stops the capture.
pub struct ScreenCapture<'a> {
    manager: &'a Manager,
    renderer: Renderer,
    failure: Option<Error>,
}

impl<'a> ScreenCapture<'a> {
    pub(crate) fn new(manager: &'a Manager, renderer: Renderer) -> Self {
        Self {
            manager,
            renderer,
            failure: None,
        }
    }

    pub fn metadata(&self) -> ScreenCaptureMetadata {
        self.renderer.metadata
    }

    /// Render the next band in top-to-bottom order. Rows have no padding.
    /// The final band can contain fewer rows. `None` marks the end of the image.
    /// After an error, each later call returns the same error.
    pub async fn next_band(&mut self) -> Result<Option<&[u8]>> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        if self.renderer.finished() {
            return Ok(None);
        }
        if let Err(error) = self
            .manager
            .render_screen_capture_band(&mut self.renderer)
            .await
        {
            self.failure = Some(error);
            return Err(error);
        }
        Ok(Some(self.renderer.pixels()))
    }
}

pub(crate) struct Scene {
    resolution: Point,
    screen: *mut lvgl::lv_obj_t,
    overlays: [*mut lvgl::lv_obj_t; 2],
}

impl Scene {
    /// The caller holds the graphics lock and owns the display.
    pub(crate) unsafe fn new(
        resolution: Point,
        screen: *mut lvgl::lv_obj_t,
        top: *mut lvgl::lv_obj_t,
        system: *mut lvgl::lv_obj_t,
    ) -> Result<Self> {
        if screen.is_null() || top.is_null() || system.is_null() {
            return Err(Error::NotAvailable);
        }
        Ok(Self {
            resolution,
            screen,
            overlays: [top, system],
        })
    }
}

unsafe extern "C" {
    fn xila_capture_band(
        roots: *const *mut lvgl::lv_obj_t,
        root_count: u32,
        first_row: i32,
        width: u32,
        rows: u32,
        format: lvgl::lv_color_format_t,
        data: *mut c_void,
        size: u32,
    ) -> lvgl::lv_result_t;
}

pub(crate) struct Renderer {
    metadata: ScreenCaptureMetadata,
    screen_address: usize,
    band_rows: u16,
    next_row: u16,
    byte_count: usize,
    stride: usize,
    // LVGL requires four-byte alignment even for RGB565.
    base: Vec<u32>,
    overlay: Vec<u32>,
}

impl Renderer {
    pub(crate) fn new(scene: &Scene, format: ScreenCaptureFormat, band_rows: u16) -> Result<Self> {
        let width = u16::try_from(scene.resolution.get_x()).map_err(|_| Error::InvalidParameter)?;
        let height =
            u16::try_from(scene.resolution.get_y()).map_err(|_| Error::InvalidParameter)?;
        let area = usize::from(width) * usize::from(height);
        if area == 0 || area > SCREEN_SNAPSHOT_MAX_PIXELS || !(1..=16).contains(&band_rows) {
            return Err(Error::InvalidParameter);
        }
        if !format.is_supported() {
            return Err(Error::Unsupported);
        }
        if !crate::call::memory_is_available() {
            return Err(Error::OutOfMemory);
        }
        let stride =
            unsafe { lvgl::lv_draw_buf_width_to_stride(u32::from(width), format.draw_format()) }
                as usize;
        if stride < usize::from(width) * format.bytes_per_pixel() || u16::try_from(stride).is_err()
        {
            return Err(Error::InvalidParameter);
        }
        let band_rows = band_rows.min(height);
        let base = allocate_band(stride * usize::from(buffer_rows(band_rows, height)))?;
        Ok(Self {
            metadata: ScreenCaptureMetadata {
                width,
                height,
                format,
            },
            screen_address: scene.screen.addr(),
            band_rows,
            next_row: 0,
            byte_count: 0,
            stride,
            base,
            overlay: Vec::new(),
        })
    }

    pub(crate) fn finished(&self) -> bool {
        self.next_row == self.metadata.height
    }

    pub(crate) fn pixels(&self) -> &[u8] {
        &self.base.as_flattened_bytes()[..self.byte_count]
    }

    /// The caller holds the graphics lock and the scene is live.
    pub(crate) unsafe fn render(&mut self, scene: &Scene) -> Result<()> {
        let ScreenCaptureMetadata {
            width,
            height,
            format,
        } = self.metadata;
        if scene.screen.addr() != self.screen_address
            || i32::from(scene.resolution.get_x()) != i32::from(width)
            || i32::from(scene.resolution.get_y()) != i32::from(height)
        {
            return Err(Error::NotAvailable);
        }
        // LVGL panics when an allocation of its own fails.
        if !crate::call::memory_is_available() {
            return Err(Error::OutOfMemory);
        }

        let mut roots = [scene.screen; 3];
        let mut count = 1;
        // SAFETY: the manager owns the display and the graphics lock is held.
        unsafe {
            lvgl::lv_obj_update_layout(scene.screen);
            for overlay in scene.overlays {
                if lvgl::lv_obj_get_child_count(overlay) > 0
                    && !lvgl::lv_obj_has_flag(overlay, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN)
                {
                    lvgl::lv_obj_update_layout(overlay);
                    roots[count] = overlay;
                    count += 1;
                }
            }
        }

        let first_row = self.next_row;
        let rows = self.band_rows.min(height - first_row);
        // LVGL does not draw a layered object that has only one row in the
        // rendered area (xila-project/core#1238). Render one more row on each
        // side and keep the rows between them.
        let top = first_row.saturating_sub(1);
        let render_rows = (first_row + rows).saturating_add(1).min(height) - top;
        let render = |roots: &[*mut lvgl::lv_obj_t], band: &mut [u32]| {
            // SAFETY: the graphics lock covers rendering. The band has space
            // for the selected format, stride and row count.
            let result = unsafe {
                xila_capture_band(
                    roots.as_ptr(),
                    roots.len() as u32,
                    i32::from(top),
                    u32::from(width),
                    u32::from(render_rows),
                    format.draw_format(),
                    band.as_mut_ptr().cast(),
                    size_of_val(band) as u32,
                )
            };
            if result == lvgl::lv_result_t_LV_RESULT_OK {
                Ok(())
            } else {
                Err(Error::OutOfMemory)
            }
        };

        let row_bytes = usize::from(width) * format.bytes_per_pixel();
        match format {
            ScreenCaptureFormat::Rgb565 => render(&roots[..count], &mut self.base)?,
            ScreenCaptureFormat::Rgba8888 => {
                if count > 1 && self.overlay.is_empty() {
                    self.overlay = allocate_band(
                        self.stride * usize::from(buffer_rows(self.band_rows, height)),
                    )?;
                }
                render(&roots[..1], &mut self.base)?;
                for overlay in roots[1..count].iter() {
                    render(slice::from_ref(overlay), &mut self.overlay)?;
                    composite(
                        &mut self.base,
                        &self.overlay,
                        self.stride,
                        row_bytes,
                        usize::from(render_rows),
                    );
                }
            }
        }

        self.byte_count = row_bytes * usize::from(rows);
        let bytes = self.base.as_flattened_bytes_mut();
        // Move the rows of the band to the start, without padding.
        let skipped = usize::from(first_row - top);
        for row in 0..usize::from(rows) {
            let offset = (skipped + row) * self.stride;
            bytes.copy_within(offset..offset + row_bytes, row * row_bytes);
        }
        if format == ScreenCaptureFormat::Rgba8888 {
            for pixel in bytes[..self.byte_count].as_chunks_mut::<4>().0 {
                // LVGL uses BGRA on the supported little-endian targets.
                pixel.swap(0, 2);
            }
        }
        #[cfg(target_endian = "big")]
        if format == ScreenCaptureFormat::Rgb565 {
            for pixel in bytes[..self.byte_count].as_chunks_mut::<2>().0 {
                pixel.swap(0, 1);
            }
        }
        self.next_row += rows;
        Ok(())
    }

    #[cfg(not(target_os = "none"))]
    pub(crate) unsafe fn collect_rgba(mut self, scene: &Scene) -> Result<ScreenSnapshot> {
        let ScreenCaptureMetadata { width, height, .. } = self.metadata;
        let mut pixels_rgba = Vec::new();
        pixels_rgba
            .try_reserve_exact(usize::from(width) * usize::from(height) * 4)
            .map_err(|_| Error::OutOfMemory)?;
        while !self.finished() {
            // SAFETY: the caller holds the lock for the entire snapshot.
            unsafe { self.render(scene)? };
            pixels_rgba.extend_from_slice(self.pixels());
        }
        Ok(ScreenSnapshot {
            width,
            height,
            pixels_rgba,
        })
    }
}

/// The rows of one pixel buffer: the band and one row on each side.
fn buffer_rows(band_rows: u16, height: u16) -> u16 {
    band_rows.saturating_add(2).min(height)
}

fn allocate_band(bytes: usize) -> Result<Vec<u32>> {
    let words = bytes.div_ceil(size_of::<u32>());
    let mut band = Vec::new();
    band.try_reserve_exact(words)
        .map_err(|_| Error::OutOfMemory)?;
    band.resize(words, 0);
    Ok(band)
}

trait BandBytes {
    fn as_flattened_bytes(&self) -> &[u8];
    fn as_flattened_bytes_mut(&mut self) -> &mut [u8];
}

impl BandBytes for [u32] {
    fn as_flattened_bytes(&self) -> &[u8] {
        // SAFETY: all bytes in each word are initialized, and u8 needs no alignment.
        unsafe { slice::from_raw_parts(self.as_ptr().cast(), size_of_val(self)) }
    }

    fn as_flattened_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: the mutable borrow covers the bytes, and any byte values form valid words.
        unsafe { slice::from_raw_parts_mut(self.as_mut_ptr().cast(), size_of_val(self)) }
    }
}

fn composite(base: &mut [u32], overlay: &[u32], stride: usize, row_bytes: usize, rows: usize) {
    let base = base.as_flattened_bytes_mut();
    let overlay = overlay.as_flattened_bytes();
    for row in 0..rows {
        let offset = row * stride;
        let destination = base[offset..offset + row_bytes].as_chunks_mut::<4>().0;
        let source = overlay[offset..offset + row_bytes].as_chunks::<4>().0;
        for (destination, source) in destination.iter_mut().zip(source) {
            let source_alpha = u32::from(source[3]);
            let destination_weight = u32::from(destination[3]) * (255 - source_alpha);
            let source_weight = source_alpha * 255;
            let alpha = source_weight + destination_weight;
            if alpha == 0 {
                destination.fill(0);
                continue;
            }
            for channel in 0..3 {
                destination[channel] = ((u32::from(source[channel]) * source_weight
                    + u32::from(destination[channel]) * destination_weight
                    + alpha / 2)
                    / alpha) as u8;
            }
            destination[3] = ((alpha + 127) / 255) as u8;
        }
    }
}
