#![cfg(target_os = "linux")]

use core::{
    cell::Cell,
    ptr::NonNull,
    task::{Context, Poll},
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{
    Error, Manager, lvgl,
    screenshot::{DEFAULT_SCREEN_CAPTURE_BAND_ROWS, ScreenCaptureFormat, ScreenCaptureMetadata},
};
use memory::{CapabilityFlags, Layout, ManagerTrait};
use shared::AnyByLayout;

const WIDTH: usize = 320;
const HEIGHT: usize = 480;

struct Screen;
impl MountOperations for Screen {}
impl DirectCharacterDevice for Screen {}
impl DirectBaseOperations for Screen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn write(&self, _: &mut Context<'_>, bytes: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(bytes.len()))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(WIDTH as i16, HEIGHT as i16)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

static ALLOCATOR: MeasuredHeap = MeasuredHeap(testing_support::MemoryManager::new());
memory::instantiate_global_allocator!(&ALLOCATOR);

std::thread_local! {
    static PEAK: Cell<Option<usize>> = const { Cell::new(None) };
    /// Refuse each allocation of this size or larger.
    static REFUSED_SIZE: Cell<usize> = const { Cell::new(usize::MAX) };
    /// Report no free memory.
    static EXHAUSTED: Cell<bool> = const { Cell::new(false) };
}

struct MeasuredHeap(testing_support::MemoryManager);
impl ManagerTrait for MeasuredHeap {
    unsafe fn allocate(
        &self,
        capabilities: CapabilityFlags,
        layout: Layout,
    ) -> Option<NonNull<u8>> {
        if layout.size() >= REFUSED_SIZE.try_with(Cell::get).unwrap_or(usize::MAX) {
            return None;
        }
        let allocation = unsafe { self.0.allocate(capabilities, layout) };
        let _ = PEAK.try_with(|peak| {
            if let Some(previous) = peak.get() {
                peak.set(Some(previous.max(self.get_used())));
            }
        });
        allocation
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        unsafe { self.0.deallocate(pointer, layout) };
    }

    fn get_used(&self) -> usize {
        self.0.get_used()
    }
    fn get_free(&self) -> usize {
        if EXHAUSTED.try_with(Cell::get).unwrap_or(false) {
            0
        } else {
            self.0.get_free()
        }
    }
}

fn measure<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATOR.get_used();
    PEAK.set(Some(before));
    let result = operation();
    let peak = PEAK.replace(None).unwrap();
    (result, peak - before)
}

unsafe extern "C" {
    fn lv_snapshot_take(
        object: *mut lvgl::lv_obj_t,
        format: lvgl::lv_color_format_t,
    ) -> *mut lvgl::lv_draw_buf_t;
}

unsafe fn snapshot(object: *mut lvgl::lv_obj_t, format: ScreenCaptureFormat) -> Vec<u8> {
    let (color_format, pixel_bytes) = match format {
        ScreenCaptureFormat::Rgba8888 => (lvgl::lv_color_format_t_LV_COLOR_FORMAT_ARGB8888, 4),
        ScreenCaptureFormat::Rgb565 => (lvgl::lv_color_format_t_LV_COLOR_FORMAT_RGB565, 2),
    };
    unsafe {
        let buffer = lv_snapshot_take(object, color_format);
        assert!(!buffer.is_null());
        let header = &(*buffer).header;
        assert_eq!(header.w() as usize, WIDTH);
        assert_eq!(header.h() as usize, HEIGHT);
        let stride = header.stride() as usize;
        let source = core::slice::from_raw_parts((*buffer).data, stride * HEIGHT);
        let mut output = Vec::with_capacity(WIDTH * HEIGHT * pixel_bytes);
        for row in source.chunks_exact(stride) {
            output.extend_from_slice(&row[..WIDTH * pixel_bytes]);
        }
        lvgl::lv_draw_buf_destroy(buffer);
        if format == ScreenCaptureFormat::Rgba8888 {
            for pixel in output.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        output
    }
}

// Reference capture uses the original full-frame LVGL snapshot and overlay order.
fn full_rgba8888_frame(manager: &Manager) -> Vec<u8> {
    manager
        .with_lvgl_sync(|_| unsafe {
            let mut frame = snapshot(lvgl::lv_screen_active(), ScreenCaptureFormat::Rgba8888);
            for root in [lvgl::lv_layer_top(), lvgl::lv_layer_sys()] {
                let overlay = snapshot(root, ScreenCaptureFormat::Rgba8888);
                for (base, top) in frame
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(overlay.as_chunks::<4>().0)
                {
                    // The fixture uses an opaque base. Use exact straight-alpha rounding.
                    let alpha = u32::from(top[3]);
                    assert_eq!(base[3], 255);
                    for channel in 0..3 {
                        base[channel] = ((u32::from(top[channel]) * alpha
                            + u32::from(base[channel]) * (255 - alpha)
                            + 127)
                            / 255) as u8;
                    }
                }
            }
            Ok(frame)
        })
        .unwrap()
}

/// A layered object. It has one row in an 8-row band and in an 11-row band at
/// each of its two ends: row 87 and row 176.
unsafe fn add_layered_object(screen: *mut lvgl::lv_obj_t) {
    unsafe {
        let object = lvgl::lv_obj_create(screen);
        lvgl::lv_obj_remove_style_all(object);
        lvgl::lv_obj_set_pos(object, 60, 87);
        lvgl::lv_obj_set_size(object, 200, 90);
        lvgl::lv_obj_set_style_bg_color(object, lvgl::lv_color_hex(0xffff00), 0);
        lvgl::lv_obj_set_style_bg_opa(object, 255, 0);
        lvgl::lv_obj_set_style_opa_layered(object, 128, 0);
        lvgl::lv_obj_update_layout(screen);
    }
}

unsafe fn prepare_scene(
    screen: *mut lvgl::lv_obj_t,
    top_layer: *mut lvgl::lv_obj_t,
    system_layer: *mut lvgl::lv_obj_t,
) {
    unsafe {
        lvgl::lv_obj_set_style_pad_all(screen, 0, 0);
        lvgl::lv_obj_set_style_bg_color(screen, lvgl::lv_color_hex(0x001000), 0);
        lvgl::lv_obj_set_style_bg_grad_color(screen, lvgl::lv_color_hex(0x004000), 0);
        lvgl::lv_obj_set_style_bg_grad_dir(screen, lvgl::lv_grad_dir_t_LV_GRAD_DIR_VER, 0);

        let rectangle = |parent, x, y, color, opacity| {
            let object = lvgl::lv_obj_create(parent);
            lvgl::lv_obj_remove_style_all(object);
            lvgl::lv_obj_set_pos(object, x, y);
            lvgl::lv_obj_set_size(object, 24, 27);
            lvgl::lv_obj_set_style_bg_color(object, lvgl::lv_color_hex(color), 0);
            lvgl::lv_obj_set_style_bg_opa(object, opacity, 0);
            object
        };
        let top = rectangle(top_layer, 3, 5, 0xff0000, 128);
        lvgl::lv_obj_set_style_radius(top, 5, 0);
        rectangle(system_layer, 10, 11, 0x0000ff, 255);
        let hidden = rectangle(system_layer, 10, 11, 0xffffff, 255);
        lvgl::lv_obj_add_flag(hidden, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN);
        lvgl::lv_obj_update_layout(screen);
    }
}

fn capture(
    manager: &Manager,
    format: ScreenCaptureFormat,
    rows: u16,
    check: &mut dyn FnMut(&[u8]),
) {
    task::block_on(async {
        let mut capture = manager.begin_screen_capture(format, rows).await.unwrap();
        assert_eq!(
            capture.metadata(),
            ScreenCaptureMetadata {
                width: WIDTH as u16,
                height: HEIGHT as u16,
                format,
            }
        );
        while let Some(band) = capture.next_band().await.unwrap() {
            check(band);
        }
        assert!(capture.next_band().await.unwrap().is_none());
    })
}

/// Compare each capture path with a full-frame reference. Return the peak extra
/// heap of the full-frame path and of the two band paths.
fn compare_captures(manager: &Manager, layered: bool) -> (usize, usize, usize) {
    let (reference, full_peak) = measure(|| full_rgba8888_frame(manager));
    let desktop = task::block_on(manager.capture_screen()).unwrap();
    assert!(
        desktop.pixels_rgba == reference,
        "desktop capture differs from the full frame"
    );
    drop(desktop);

    let mut offset = 0;
    let (_, rgba_peak) = measure(|| {
        capture(manager, ScreenCaptureFormat::Rgba8888, 11, &mut |band| {
            assert_eq!(band.len(), (reference.len() - offset).min(WIDTH * 11 * 4));
            if let Some(index) = band
                .iter()
                .zip(&reference[offset..])
                .position(|(pixel, expected)| pixel != expected)
            {
                let byte = offset + index;
                panic!(
                    "RGBA8888 mismatch at pixel ({}, {}), channel {}",
                    byte / 4 % WIDTH,
                    byte / 4 / WIDTH,
                    byte % 4
                );
            }
            offset += band.len();
        })
    });
    assert_eq!(offset, reference.len());

    let reference = manager
        .with_lvgl_sync(|_| unsafe {
            // Draw the same objects into one full RGB565 surface in paint order.
            let screen = lvgl::lv_obj_create(core::ptr::null_mut());
            if layered {
                add_layered_object(screen);
            }
            prepare_scene(screen, screen, screen);
            let output = snapshot(screen, ScreenCaptureFormat::Rgb565);
            lvgl::lv_obj_delete(screen);
            Ok(output)
        })
        .unwrap();
    let mut offset = 0;
    let (_, rgb565_peak) = measure(|| {
        capture(
            manager,
            ScreenCaptureFormat::Rgb565,
            DEFAULT_SCREEN_CAPTURE_BAND_ROWS,
            &mut |band| {
                assert_eq!(
                    band.len(),
                    WIDTH * 2 * usize::from(DEFAULT_SCREEN_CAPTURE_BAND_ROWS)
                );
                assert!(
                    band == &reference[offset..offset + band.len()],
                    "RGB565 mismatch in band at row {}",
                    offset / (WIDTH * 2)
                );
                offset += band.len();
            },
        )
    });
    assert_eq!(offset, reference.len());
    (full_peak, rgba_peak, rgb565_peak)
}

/// The layer buffer of the layered object is the first large allocation after
/// the first band.
#[cfg(lvgl_system_heap)]
fn reports_a_failed_layer_allocation(manager: &Manager) {
    for (format, rows) in [
        (ScreenCaptureFormat::Rgb565, 8),
        (ScreenCaptureFormat::Rgba8888, 11),
    ] {
        let used = ALLOCATOR.get_used();
        let mut capture = task::block_on(manager.begin_screen_capture(format, rows)).unwrap();
        assert!(task::block_on(capture.next_band()).unwrap().is_some());
        REFUSED_SIZE.set(4_000);
        let error = loop {
            match task::block_on(capture.next_band()) {
                Ok(Some(_)) => {}
                result => break result.map(|band| band.is_some()),
            }
        };
        // Restore the allocator first: a failed assertion also allocates.
        REFUSED_SIZE.set(usize::MAX);
        assert_eq!(error, Err(Error::OutOfMemory));
        assert_eq!(task::block_on(capture.next_band()), Err(Error::OutOfMemory));
        drop(capture);
        assert_eq!(
            ALLOCATOR.get_used(),
            used,
            "the failed capture leaks memory"
        );
    }
}

#[cfg(lvgl_system_heap)]
fn reports_a_low_memory_reserve(manager: &Manager) {
    let mut capture =
        task::block_on(manager.begin_screen_capture(ScreenCaptureFormat::Rgb565, 8)).unwrap();
    EXHAUSTED.set(true);
    let begin = task::block_on(manager.begin_screen_capture(ScreenCaptureFormat::Rgb565, 8));
    let band = task::block_on(capture.next_band()).map(|band| band.is_some());
    EXHAUSTED.set(false);
    assert!(matches!(begin, Err(Error::OutOfMemory)));
    assert_eq!(band, Err(Error::OutOfMemory));
}

#[test]
fn capture_matches_the_full_frame_across_band_boundaries() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager = task::block_on(graphics::initialize_with_input_devices(
        time,
        &Screen,
        &[],
        1024,
        false,
    ));
    manager
        .with_lvgl_sync(|_| unsafe {
            prepare_scene(
                lvgl::lv_screen_active(),
                lvgl::lv_layer_top(),
                lvgl::lv_layer_sys(),
            );
            Ok(())
        })
        .unwrap();

    let (full_peak, rgba_peak, rgb565_peak) = compare_captures(&manager, false);
    assert!(
        rgb565_peak < 10 * 1024,
        "RGB565 capture used {rgb565_peak} bytes"
    );
    println!(
        "Peak extra heap in bytes: full RGBA8888 {full_peak}, 11-row RGBA8888 {rgba_peak}, 8-row RGB565 {rgb565_peak}"
    );

    manager
        .with_lvgl_sync(|_| unsafe {
            add_layered_object(lvgl::lv_screen_active());
            Ok(())
        })
        .unwrap();
    let (_, rgba_peak, rgb565_peak) = compare_captures(&manager, true);
    println!("With a layered object: 11-row RGBA8888 {rgba_peak}, 8-row RGB565 {rgb565_peak}");

    // The hooks of the test allocator only reach LVGL when it uses that heap.
    #[cfg(lvgl_system_heap)]
    {
        reports_a_failed_layer_allocation(&manager);
        reports_a_low_memory_reserve(&manager);
        // The failures leave the renderer usable.
        compare_captures(&manager, true);
    }

    for rows in [0, 17] {
        assert!(matches!(
            task::block_on(manager.begin_screen_capture(ScreenCaptureFormat::Rgb565, rows)),
            Err(Error::InvalidParameter)
        ));
    }
    let mut capture =
        task::block_on(manager.begin_screen_capture(ScreenCaptureFormat::Rgb565, 8)).unwrap();
    assert!(task::block_on(capture.next_band()).unwrap().is_some());
    manager
        .with_lvgl_sync(|_| unsafe {
            lvgl::lv_screen_load(lvgl::lv_obj_create(core::ptr::null_mut()));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        task::block_on(capture.next_band()),
        Err(Error::NotAvailable)
    );
    // The capture stays failed: it must not report the end of the image.
    assert_eq!(
        task::block_on(capture.next_band()),
        Err(Error::NotAvailable)
    );
}
