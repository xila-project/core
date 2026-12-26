//! Per-user appearance preferences: theme, screen brightness and screen idle
//! timeouts. Record layouts and preset IDs are stable on disk; version 1
//! records, which have no brightness, still load at full brightness, version 1
//! and 2 records, which have no idle timeouts, load with the screen never
//! idle, and a saved brightness outside the allowed range is clamped on load
//! instead of rejecting the record.
use crate as graphics;
use crate::{Error, color::Color, lvgl};
use device::screen::BRIGHTNESS_FULL;
use file_system::{AccessFlags, CreateFlags, Flags, Permissions};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;

use virtual_file_system::{File, VirtualFileSystem};

const RECORD_1_SIZE: usize = 11;
const RECORD_2_SIZE: usize = 12;
const RECORD_SIZE: usize = 16;
/// The dark mode bit and the two bits of the keyboard layout. A build without
/// the layouts accepts the two bits and ignores them.
const MODE_AND_LAYOUT_MASK: u8 = 0b111;
/// Bit 3 selects the high contrast palette when the `high_contrast` feature is
/// enabled. A build without the feature refuses records that set this bit.
#[cfg(feature = "high_contrast")]
const HIGH_CONTRAST_BIT: u8 = 0b1000;
#[cfg(feature = "high_contrast")]
const FLAGS_MASK: u8 = MODE_AND_LAYOUT_MASK | HIGH_CONTRAST_BIT;
#[cfg(not(feature = "high_contrast"))]
const FLAGS_MASK: u8 = MODE_AND_LAYOUT_MASK;
pub const PRESET_COUNT: u8 = 6;

/// Lowest brightness a saved appearance can hold, about 10 %, so that a
/// preference can never leave the screen dark at start-up or login.
pub const MINIMUM_BRIGHTNESS: u8 = 26;

/// When the screen backlight dims and turns off without input. The record
/// always holds these values, also in builds without the `screen_idle` Cargo
/// feature, so that a saved preference survives such a build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenIdle {
    /// Seconds without input before the backlight dims. Zero never dims.
    pub dim_seconds: u16,
    /// Seconds without input before the backlight turns off. Zero never turns
    /// it off. Values below `dim_seconds` turn the backlight off without
    /// dimming first.
    pub off_seconds: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub is_dark: bool,
    /// Zero selects the zinc palette's mode-dependent color.
    pub primary: u8,
    pub secondary: u8,
    /// Screen backlight level, from [`MINIMUM_BRIGHTNESS`] to
    /// [`BRIGHTNESS_FULL`]. Ignored on screens without brightness control.
    pub brightness: u8,
    /// Timeouts for dimming and turning off the backlight. Ignored in builds
    /// without the `screen_idle` Cargo feature and on screens without
    /// brightness control.
    pub screen_idle: ScreenIdle,
    /// Layout of the on-screen keyboard, or `None` for the layout of the
    /// language ([`KeyboardLayout::DEFAULT`](graphics::KeyboardLayout::DEFAULT)).
    /// A saved layout that the build does not have loads as `None`.
    #[cfg(feature = "keyboard_layouts")]
    pub keyboard_layout: Option<graphics::KeyboardLayout>,
    /// Use the high contrast palette instead of the zinc palette and the
    /// selected primary and secondary presets. The preset indices stay saved.
    #[cfg(feature = "high_contrast")]
    pub high_contrast: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            is_dark: true,
            primary: 0,
            secondary: 0,
            brightness: BRIGHTNESS_FULL,
            screen_idle: ScreenIdle::default(),
            #[cfg(feature = "keyboard_layouts")]
            keyboard_layout: None,
            #[cfg(feature = "high_contrast")]
            high_contrast: false,
        }
    }
}

impl Appearance {
    pub fn colors(self) -> (Color, Color) {
        #[cfg(feature = "high_contrast")]
        if self.high_contrast {
            let palette = graphics::theme::high_contrast::palette(self.is_dark);
            return (
                Color::from_lvgl_color(palette.primary),
                Color::from_lvgl_color(palette.secondary),
            );
        }
        // These palette accessors return immutable static data; no LVGL objects
        // are accessed, and they can be read before graphics initialization.
        let palette = unsafe {
            if self.is_dark {
                *lvgl::lv_theme_shadcn_palette_zinc_dark()
            } else {
                *lvgl::lv_theme_shadcn_palette_zinc_light()
            }
        };
        let preset = |index, automatic| match index {
            1 => Color::new(0x25, 0x63, 0xeb),
            2 => Color::new(0x16, 0xa3, 0x4a),
            3 => Color::new(0xea, 0x58, 0x0c),
            4 => Color::new(0xe1, 0x1d, 0x48),
            5 => Color::new(0x7c, 0x3a, 0xed),
            _ => Color::from_lvgl_color(automatic),
        };
        (
            preset(self.primary, palette.primary),
            preset(self.secondary, palette.secondary),
        )
    }

    /// Apply the theme, the screen brightness and the screen idle timeouts.
    /// Screens without brightness control keep their level.
    pub async fn apply(
        self,
        manager: &graphics::Manager,
        guard: &mut graphics::GraphicsGuard<'_>,
    ) -> graphics::Result<()> {
        #[cfg(feature = "high_contrast")]
        let standard_theme = if self.high_contrast {
            manager
                .update_high_contrast_theme_locked(guard, self.is_dark)
                .await?;
            false
        } else {
            true
        };
        #[cfg(not(feature = "high_contrast"))]
        let standard_theme = true;
        if standard_theme {
            let (primary, secondary) = self.colors();
            manager
                .update_theme_locked(guard, primary, secondary, self.is_dark)
                .await?;
        }
        #[cfg(feature = "screen_idle")]
        manager.set_screen_idle(guard, self.screen_idle);
        #[cfg(feature = "keyboard_layouts")]
        manager
            .set_keyboard_layout(
                guard,
                self.keyboard_layout
                    .unwrap_or(graphics::KeyboardLayout::DEFAULT),
            )
            .await;
        self.apply_brightness(manager).await
    }

    /// Apply only the screen brightness, raised to [`MINIMUM_BRIGHTNESS`].
    /// Screens without brightness control keep their level. The LVGL lock may
    /// be held or not.
    pub async fn apply_brightness(self, manager: &graphics::Manager) -> graphics::Result<()> {
        match manager
            .set_brightness(self.brightness.max(MINIMUM_BRIGHTNESS))
            .await
        {
            Err(Error::Unsupported | Error::NotAvailable) => Ok(()),
            result => result,
        }
    }

    fn encode(self) -> [u8; RECORD_SIZE] {
        let mut bytes = [0; RECORD_SIZE];
        bytes[..4].copy_from_slice(b"XAP3");
        bytes[4] = u8::from(self.is_dark);
        // Bits 1 and 2 hold the keyboard layout. Zero is the layout of the
        // language, so that a record without a layout stays valid.
        #[cfg(feature = "keyboard_layouts")]
        {
            bytes[4] |= self.keyboard_layout.map_or(0, |layout| layout.identifier()) << 1;
        }
        #[cfg(feature = "high_contrast")]
        if self.high_contrast {
            bytes[4] |= HIGH_CONTRAST_BIT;
        }
        bytes[5] = self.primary;
        bytes[6] = self.secondary;
        bytes[7] = self.brightness;
        bytes[8..10].copy_from_slice(&self.screen_idle.dim_seconds.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.screen_idle.off_seconds.to_le_bytes());
        let checksum = checksum(&bytes[..12]);
        bytes[12..].copy_from_slice(&checksum.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        // Version 1 records end before the brightness byte, and version 2
        // records end before the idle timeouts.
        let (brightness, screen_idle, body) = match (bytes.len(), bytes.get(..4)?) {
            (RECORD_1_SIZE, b"XAP1") => (BRIGHTNESS_FULL, ScreenIdle::default(), 7),
            (RECORD_2_SIZE, b"XAP2") => (bytes[7], ScreenIdle::default(), 8),
            (RECORD_SIZE, b"XAP3") => (
                bytes[7],
                ScreenIdle {
                    dim_seconds: u16::from_le_bytes([bytes[8], bytes[9]]),
                    off_seconds: u16::from_le_bytes([bytes[10], bytes[11]]),
                },
                12,
            ),
            _ => return None,
        };
        if bytes[4] > FLAGS_MASK
            || bytes[5] >= PRESET_COUNT
            || bytes[6] >= PRESET_COUNT
            || checksum(&bytes[..body]) != u32::from_le_bytes(bytes[body..].try_into().ok()?)
        {
            return None;
        }
        Some(Self {
            is_dark: bytes[4] & 1 != 0,
            primary: bytes[5],
            secondary: bytes[6],
            // Clamp instead of rejecting: the checksum already guards against
            // corruption, and a level saved below the current minimum (raised
            // after the record was written) must not discard the theme.
            brightness: brightness.clamp(MINIMUM_BRIGHTNESS, BRIGHTNESS_FULL),
            screen_idle,
            #[cfg(feature = "keyboard_layouts")]
            keyboard_layout: graphics::KeyboardLayout::from_identifier((bytes[4] >> 1) & 0b11),
            #[cfg(feature = "high_contrast")]
            high_contrast: bytes[4] & HIGH_CONTRAST_BIT != 0,
        })
    }

    /// Load the appearance of the user of `task`. A missing file gives the
    /// default appearance. A corrupt record gives the default theme at the
    /// current screen brightness; the file stays on disk until the next save.
    #[inline(never)]
    pub fn load(
        manager: &graphics::Manager,
        vfs: &VirtualFileSystem,
        task: TaskIdentifier,
    ) -> SingleCopy<impl Future<Output = io_error::Result<Self>>> {
        single_copy(Self::load_body(manager, vfs, task))
    }

    async fn load_body(
        manager: &graphics::Manager,
        vfs: &VirtualFileSystem,
        task: TaskIdentifier,
    ) -> io_error::Result<Self> {
        let user = vfs.task_manager().get_user(task)?;
        let path = vfs
            .get_user_home(user)
            .await?
            .append(".appearance")
            .ok_or(io_error::Kind::InvalidPath)?;
        let mut file = match File::open(vfs, task, &path, AccessFlags::Read.into()).await {
            Ok(file) => file,
            Err(io_error::Kind::NotFound) => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error),
        };
        // One extra byte rejects oversized files without allocating for their contents.
        let mut bytes = [0; RECORD_SIZE + 1];
        let mut length = 0;
        while length < bytes.len() {
            let read = file.read(&mut bytes[length..]).await?;
            if read == 0 {
                break;
            }
            length += read;
        }
        file.close(vfs).await?;
        Ok(Self::decode_or_current_brightness(
            &bytes[..length],
            manager.get_brightness().await.ok(),
        ))
    }

    fn decode_or_current_brightness(bytes: &[u8], current_brightness: Option<u8>) -> Self {
        Self::decode(bytes).unwrap_or_else(|| Self {
            brightness: current_brightness
                .unwrap_or(BRIGHTNESS_FULL)
                .clamp(MINIMUM_BRIGHTNESS, BRIGHTNESS_FULL),
            ..Self::default()
        })
    }

    /// Persist this user's choices. Callers must serialize saves for that user:
    /// all saves use the same `.appearance.tmp` file.
    pub async fn save(self, vfs: &VirtualFileSystem, task: TaskIdentifier) -> io_error::Result<()> {
        let user = vfs.task_manager().get_user(task)?;
        let home = vfs.ensure_user_home(task, user).await?;
        let path = home
            .clone()
            .append(".appearance")
            .ok_or(io_error::Kind::InvalidPath)?;
        let temporary = home
            .append(".appearance.tmp")
            .ok_or(io_error::Kind::InvalidPath)?;
        // Remove any temporary file left by an interrupted save.
        match vfs.remove(task, &temporary).await {
            Ok(()) | Err(io_error::Kind::NotFound) => {}
            Err(error) => return Err(error),
        }
        let mut file = File::open(
            vfs,
            task,
            &temporary,
            Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
        )
        .await?;
        let bytes = self.encode();
        if Self::decode(&bytes).is_none() {
            return Err(io_error::Kind::InvalidArgument);
        }
        file.set_permissions(Permissions::USER_READ_WRITE).await?;
        let mut written = 0;
        while written < bytes.len() {
            let count = file.write(&bytes[written..]).await?;
            if count == 0 {
                return Err(io_error::Kind::WriteZero);
            }
            written += count;
        }
        file.flush().await?;
        file.close(vfs).await?;
        vfs.rename(task, &temporary, &path).await
    }
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x01000193)
    })
}

/// Restore the current user's appearance at login, before opening application
/// windows. This acquires the LVGL lock; callers must not already hold it.
/// Unreadable preferences leave the existing theme intact. A corrupt record
/// applies the default theme at the current screen brightness.
#[inline(never)]
pub fn restore_appearance(
    manager: &graphics::Manager,
    vfs: &VirtualFileSystem,
    task: TaskIdentifier,
) -> SingleCopy<impl Future<Output = ()>> {
    single_copy(restore_appearance_body(manager, vfs, task))
}

async fn restore_appearance_body(
    manager: &graphics::Manager,
    vfs: &VirtualFileSystem,
    task: TaskIdentifier,
) {
    if let Ok(user) = vfs.task_manager().get_user(task)
        && let Err(error) = vfs.ensure_user_home(task, user).await
    {
        log::warning!("Could not prepare user home: {}", error);
    }
    match Appearance::load(manager, vfs, task).await {
        Ok(appearance) => {
            let mut guard = manager.lock().await;
            if let Err(error) = appearance.apply(manager, &mut guard).await {
                log::warning!("Could not restore appearance: {}", error);
            }
        }
        Err(error) => log::warning!("Could not read appearance preferences: {}", error),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn records_round_trip_and_reject_damaged_or_unknown_choices() {
        for is_dark in [false, true] {
            for primary in 0..PRESET_COUNT {
                for secondary in 0..PRESET_COUNT {
                    for brightness in [MINIMUM_BRIGHTNESS, 128, BRIGHTNESS_FULL] {
                        let appearance = Appearance {
                            is_dark,
                            primary,
                            secondary,
                            brightness,
                            ..Appearance::default()
                        };
                        assert_eq!(Appearance::decode(&appearance.encode()), Some(appearance));
                    }
                }
            }
        }
        let bytes = Appearance::default().encode();
        for index in 0..bytes.len() {
            let mut damaged = bytes;
            damaged[index] ^= 1;
            assert_eq!(Appearance::decode(&damaged), None);
        }
        for length in 0..bytes.len() {
            assert_eq!(Appearance::decode(&bytes[..length]), None);
        }
        assert_eq!(Appearance::decode(&[0; RECORD_SIZE + 1]), None);
        for invalid in [
            Appearance {
                primary: PRESET_COUNT,
                ..Appearance::default()
            },
            Appearance {
                secondary: PRESET_COUNT,
                ..Appearance::default()
            },
        ] {
            assert_eq!(Appearance::decode(&invalid.encode()), None);
        }
    }

    #[test]
    fn brightness_below_the_minimum_is_clamped_and_the_theme_kept() {
        // A record saved before the minimum was raised keeps its theme and
        // loads with the brightness clamped to the allowed range.
        for brightness in [0, 1, MINIMUM_BRIGHTNESS - 1] {
            let saved = Appearance {
                is_dark: false,
                primary: 3,
                secondary: 5,
                brightness,
                ..Appearance::default()
            };
            assert_eq!(
                Appearance::decode(&saved.encode()),
                Some(Appearance {
                    brightness: MINIMUM_BRIGHTNESS,
                    ..saved
                })
            );
        }
    }

    #[test]
    fn corrupt_record_uses_current_brightness_and_clamps_it() {
        let corrupt = [0; RECORD_SIZE];
        assert_eq!(
            Appearance::decode_or_current_brightness(&corrupt, Some(120)).brightness,
            120
        );
        assert_eq!(
            Appearance::decode_or_current_brightness(&corrupt, Some(1)).brightness,
            MINIMUM_BRIGHTNESS
        );
        assert_eq!(
            Appearance::decode_or_current_brightness(&corrupt, None).brightness,
            BRIGHTNESS_FULL
        );
    }

    #[test]
    fn version_1_records_load_at_full_brightness() {
        let mut bytes = [0; RECORD_1_SIZE];
        bytes[..4].copy_from_slice(b"XAP1");
        bytes[4..7].copy_from_slice(&[0, 3, 5]);
        let checksum = checksum(&bytes[..7]);
        bytes[7..].copy_from_slice(&checksum.to_le_bytes());
        assert_eq!(
            Appearance::decode(&bytes),
            Some(Appearance {
                is_dark: false,
                primary: 3,
                secondary: 5,
                brightness: BRIGHTNESS_FULL,
                ..Appearance::default()
            })
        );
        // The tag must match the record length.
        let mut current = Appearance::default().encode();
        for tag in [b"XAP1", b"XAP2"] {
            current[..4].copy_from_slice(tag);
            assert_eq!(Appearance::decode(&current), None);
        }
        bytes[..4].copy_from_slice(b"XAP2");
        assert_eq!(Appearance::decode(&bytes), None);
    }

    #[test]
    fn version_2_records_load_with_the_screen_never_idle() {
        let mut bytes = [0; RECORD_2_SIZE];
        bytes[..4].copy_from_slice(b"XAP2");
        bytes[4..8].copy_from_slice(&[1, 2, 4, 100]);
        let checksum = checksum(&bytes[..8]);
        bytes[8..].copy_from_slice(&checksum.to_le_bytes());
        assert_eq!(
            Appearance::decode(&bytes),
            Some(Appearance {
                is_dark: true,
                primary: 2,
                secondary: 4,
                brightness: 100,
                ..Appearance::default()
            })
        );
        // A version 3 tag on a version 2 length is damaged.
        bytes[..4].copy_from_slice(b"XAP3");
        assert_eq!(Appearance::decode(&bytes), None);
    }

    #[test]
    fn screen_idle_timeouts_round_trip() {
        for screen_idle in [
            ScreenIdle::default(),
            ScreenIdle {
                dim_seconds: 30,
                off_seconds: 120,
            },
            ScreenIdle {
                dim_seconds: u16::MAX,
                off_seconds: 0,
            },
        ] {
            let appearance = Appearance {
                screen_idle,
                ..Appearance::default()
            };
            assert_eq!(Appearance::decode(&appearance.encode()), Some(appearance));
        }
        let mut bytes = Appearance::default().encode();
        bytes[8] ^= 1;
        assert_eq!(Appearance::decode(&bytes), None);
    }

    #[cfg(feature = "keyboard_layouts")]
    #[test]
    fn keyboard_layouts_round_trip_and_older_records_follow_the_language() {
        let layouts = crate::KeyboardLayout::AVAILABLE;
        for keyboard_layout in layouts.iter().copied().map(Some).chain([None]) {
            for is_dark in [false, true] {
                let appearance = Appearance {
                    is_dark,
                    keyboard_layout,
                    ..Appearance::default()
                };
                assert_eq!(Appearance::decode(&appearance.encode()), Some(appearance));
            }
        }
        // A record without a layout has zero in the bits of the layout.
        let bytes = Appearance::default().encode();
        assert_eq!(bytes[4], 1);
        assert_eq!(crate::KeyboardLayout::from_identifier(0), None);
        assert_eq!(crate::KeyboardLayout::from_identifier(4), None);
    }

    #[cfg(not(feature = "high_contrast"))]
    #[test]
    fn high_contrast_bit_is_rejected_without_feature() {
        for flags in [0b1000u8, 0b1001u8] {
            let mut bytes = Appearance::default().encode();
            bytes[4] = flags;
            let value = checksum(&bytes[..12]);
            bytes[12..].copy_from_slice(&value.to_le_bytes());
            assert_eq!(Appearance::decode(&bytes), None);

            let mut v1 = [0u8; RECORD_1_SIZE];
            v1[..4].copy_from_slice(b"XAP1");
            v1[4] = flags;
            let v1_checksum = checksum(&v1[..7]);
            v1[7..].copy_from_slice(&v1_checksum.to_le_bytes());
            assert_eq!(Appearance::decode(&v1), None);

            let mut v2 = [0u8; RECORD_2_SIZE];
            v2[..4].copy_from_slice(b"XAP2");
            v2[4] = flags;
            let v2_checksum = checksum(&v2[..8]);
            v2[8..].copy_from_slice(&v2_checksum.to_le_bytes());
            assert_eq!(Appearance::decode(&v2), None);
        }
    }

    #[cfg(feature = "high_contrast")]
    #[test]
    fn high_contrast_round_trips_and_overrides_colors() {
        for is_dark in [false, true] {
            let palette = graphics::theme::high_contrast::palette(is_dark);
            for high_contrast in [false, true] {
                let appearance = Appearance {
                    is_dark,
                    primary: 1,
                    secondary: 2,
                    high_contrast,
                    // Its bits must not mix with the high contrast bit.
                    #[cfg(feature = "keyboard_layouts")]
                    keyboard_layout: Some(crate::KeyboardLayout::Qwerty),
                    ..Appearance::default()
                };
                let encoded = appearance.encode();
                assert_eq!(encoded[4] & HIGH_CONTRAST_BIT != 0, high_contrast);
                assert_eq!(Appearance::decode(&encoded), Some(appearance));
                if high_contrast {
                    assert_eq!(
                        appearance.colors(),
                        (
                            Color::from_lvgl_color(palette.primary),
                            Color::from_lvgl_color(palette.secondary),
                        )
                    );
                }
            }
        }
        // Unknown bits above bit 3 are still rejected.
        let mut bytes = Appearance::default().encode();
        bytes[4] = 0b1_0000;
        let value = checksum(&bytes[..12]);
        bytes[12..].copy_from_slice(&value.to_le_bytes());
        assert_eq!(Appearance::decode(&bytes), None);
    }

    #[test]
    fn automatic_colors_follow_zinc_mode_and_presets_survive_mode_changes() {
        let mut appearance = Appearance::default();
        assert!(appearance.is_dark);
        assert_eq!(
            appearance.colors(),
            (Color::new(228, 228, 231), Color::new(39, 39, 42))
        );
        appearance.is_dark = false;
        assert_eq!(
            appearance.colors(),
            (Color::new(24, 24, 27), Color::new(244, 244, 245))
        );
        appearance.primary = 1;
        appearance.secondary = 2;
        let colors = appearance.colors();
        assert_ne!(colors.0, colors.1);
        appearance.is_dark = true;
        assert_eq!(appearance.colors(), colors);
    }
}
