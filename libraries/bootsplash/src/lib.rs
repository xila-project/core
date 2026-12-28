#![no_std]

extern crate alloc;

use core::{ffi::c_void, mem::ManuallyDrop, ptr, time::Duration};

use graphics::{
    color::Color,
    logo::{Logo, LogoArmPose, LogoPose},
    lvgl::{
        _lv_obj_t, LV_PART_MAIN, lv_align_t_LV_ALIGN_CENTER, lv_anim_completed_cb_t,
        lv_anim_delete, lv_anim_exec_xcb_t, lv_anim_get, lv_anim_init, lv_anim_set_completed_cb,
        lv_anim_set_duration, lv_anim_set_exec_cb, lv_anim_set_repeat_count, lv_anim_set_values,
        lv_anim_set_var, lv_anim_start, lv_anim_t, lv_obj_get_size, lv_obj_get_style_text_color,
        lv_obj_get_width, lv_obj_set_align, lv_refr_now,
    },
};

mod error;

pub use error::{Error, Result};

/// The symbol assembles itself, then a ripple runs clockwise around it.
///
/// Intro: the center square fades in, then each arm slides inward along its
/// diagonal into place, one after the other in clockwise order. The intro ends
/// on the exact brand symbol.
///
/// Loop: one arm at a time glides outward along its diagonal, briefly widening
/// its separation, and returns; the next arm (clockwise) starts halfway through.
/// The symbol is never rotated, recolored or closed up. Each ripple starts and
/// ends on the exact brand symbol.
mod timeline {
    /// Fixed-point unit for progress values.
    pub const ONE: i32 = 1024;

    pub const SQUARE_FADE: i32 = 240;
    pub const ARM_DELAY: i32 = 150;
    pub const ARM_STAGGER: i32 = 100;
    pub const ARM_DURATION: i32 = 450;
    pub const INTRO: i32 = ARM_DELAY + 3 * ARM_STAGGER + ARM_DURATION;

    pub const PULSE: i32 = 800;
    pub const PULSE_STAGGER: i32 = PULSE / 2;
    pub const RIPPLE: i32 = 3 * PULSE_STAGGER + PULSE;
    /// Opacity of an arm at the top of its pulse.
    pub const PULSE_OPACITY: i32 = 180;

    /// Clockwise rank of each arm in `LogoPose` order (TL, BL, BR, TR).
    pub const CLOCKWISE_RANK: [i32; 4] = [0, 3, 2, 1];

    /// Outward offset in pixels and opacity of an arm.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ArmState {
        pub offset: i32,
        pub opacity: u8,
    }

    fn progress(time: i32, start: i32, duration: i32) -> i32 {
        ((time - start) * ONE / duration).clamp(0, ONE)
    }

    fn ease_out_cubic(progress: i32) -> i32 {
        let remaining = ONE - progress;
        ONE - remaining * remaining / ONE * remaining / ONE
    }

    /// Smooth 0 → 1 → 0 bump with zero slope at both ends.
    fn bump(progress: i32) -> i32 {
        let parabola = 4 * progress * (ONE - progress) / ONE;
        parabola * parabola / ONE
    }

    /// Distance an arm travels during the intro.
    pub fn intro_distance(size: i32) -> i32 {
        size / 5
    }

    /// Distance an arm travels at the top of its pulse.
    pub fn pulse_distance(size: i32) -> i32 {
        (size / 20).max(1)
    }

    pub fn square_opacity(time: i32) -> u8 {
        (progress(time, 0, SQUARE_FADE) * 255 / ONE) as u8
    }

    pub fn intro_arm(index: usize, time: i32, size: i32) -> ArmState {
        let start = ARM_DELAY + CLOCKWISE_RANK[index] * ARM_STAGGER;
        let eased = ease_out_cubic(progress(time, start, ARM_DURATION));

        ArmState {
            offset: (ONE - eased) * intro_distance(size) / ONE,
            opacity: (eased * 255 / ONE) as u8,
        }
    }

    /// State of an arm `time` milliseconds into a ripple.
    pub fn ripple_arm(index: usize, time: i32, size: i32) -> ArmState {
        let start = CLOCKWISE_RANK[index] * PULSE_STAGGER;
        let amount = bump(progress(time, start, PULSE));

        ArmState {
            offset: amount * pulse_distance(size) / ONE,
            opacity: (255 - amount * (255 - PULSE_OPACITY) / ONE) as u8,
        }
    }
}

use timeline::ArmState;

fn arm_pose(state: ArmState) -> LogoArmPose {
    LogoArmPose {
        offset: state.offset as u16,
        opacity: state.opacity,
    }
}

/// Show the intro `time` milliseconds after it started.
///
/// # Safety
/// `logo` must be a live [`Logo`] object and the caller must hold the LVGL lock.
unsafe fn show_intro(logo: *mut _lv_obj_t, time: i32) {
    unsafe {
        let size = lv_obj_get_width(logo);
        let arms = core::array::from_fn(|index| arm_pose(timeline::intro_arm(index, time, size)));
        Logo::set_pose(
            logo,
            LogoPose {
                arms,
                center_opacity: timeline::square_opacity(time),
            },
        );
    }
}

/// Show the ripple `time` milliseconds after it started.
///
/// # Safety
/// `logo` must be a live [`Logo`] object and the caller must hold the LVGL lock.
unsafe fn show_ripple(logo: *mut _lv_obj_t, time: i32) {
    unsafe {
        let size = lv_obj_get_width(logo);
        let arms = core::array::from_fn(|index| arm_pose(timeline::ripple_arm(index, time, size)));
        Logo::set_pose(
            logo,
            LogoPose {
                arms,
                center_opacity: 255,
            },
        );
    }
}

unsafe extern "C" fn intro_callback(object: *mut c_void, value: i32) {
    unsafe { show_intro(object as *mut _lv_obj_t, value) }
}

unsafe extern "C" fn ripple_callback(object: *mut c_void, value: i32) {
    unsafe { show_ripple(object as *mut _lv_obj_t, value) }
}

unsafe extern "C" fn intro_completed(animation: *mut lv_anim_t) {
    unsafe {
        start(
            (*animation).var,
            timeline::RIPPLE,
            Some(ripple_callback),
            u32::MAX,
            None,
        );
    }
}

/// Let the running animation of `logo` end, and start no other one.
///
/// # Safety
/// `logo` must be a live [`Logo`] object and the caller must hold the LVGL lock.
unsafe fn end_after_current_part(logo: *mut c_void) {
    unsafe {
        let intro = lv_anim_get(logo, Some(intro_callback));
        if !intro.is_null() {
            lv_anim_set_completed_cb(intro, None);
        }
        let ripple = lv_anim_get(logo, Some(ripple_callback));
        if !ripple.is_null() {
            lv_anim_set_repeat_count(ripple, 0);
        }
    }
}

/// Start an animation driving `callback` with the elapsed time in milliseconds.
///
/// LVGL copies the descriptor, so it can live on the stack.
unsafe fn start(
    logo: *mut c_void,
    duration: i32,
    callback: lv_anim_exec_xcb_t,
    repeat_count: u32,
    completed: lv_anim_completed_cb_t,
) {
    unsafe {
        let mut animation = lv_anim_t::default();
        lv_anim_init(&mut animation);
        lv_anim_set_var(&mut animation, logo);
        lv_anim_set_values(&mut animation, 0, duration);
        lv_anim_set_duration(&mut animation, duration as u32);
        lv_anim_set_repeat_count(&mut animation, repeat_count);
        lv_anim_set_exec_cb(&mut animation, callback);
        lv_anim_set_completed_cb(&mut animation, completed);
        lv_anim_start(&animation);
    }
}

/// Time between two checks of the end of the animation.
const STOP_POLL: Duration = Duration::from_millis(20);
/// Limit of the wait for the end of the animation: twice the longest part. The
/// boot continues if the graphics loop does not run.
const STOP_POLL_LIMIT: u32 = 2 * timeline::RIPPLE as u32 / STOP_POLL.as_millis() as u32;

/// The boot animation. Remove it with [`Bootsplash::stop`].
///
/// A dropped value leaves the logo on its screen, and LVGL deletes it with the
/// screen. Only `stop` can take the graphics lock that a deletion needs.
pub struct Bootsplash {
    logo: ManuallyDrop<Logo>,
}

impl Bootsplash {
    pub async fn new(graphics_manager: &'static graphics::Manager) -> Result<Self> {
        let mut guard = graphics_manager.lock().await;
        let current_screen =
            guard.with_lvgl(|access| graphics_manager.get_current_screen(access))??;

        // SAFETY: the guard keeps the active screen live for the raw setup.
        unsafe {
            let screen_size = lv_obj_get_size(current_screen);
            let factor = Logo::get_factor(screen_size.scale(0.3)).max(1);

            let foreground =
                Color::from_lvgl_color(lv_obj_get_style_text_color(current_screen, LV_PART_MAIN));
            let logo = Logo::new(current_screen, factor, foreground)?;

            let object = logo.get_inner_object();
            lv_obj_set_align(object, lv_align_t_LV_ALIGN_CENTER);
            show_intro(object, 0);

            start(
                object as *mut c_void,
                timeline::INTRO,
                Some(intro_callback),
                0,
                Some(intro_completed),
            );

            Ok(Self {
                logo: ManuallyDrop::new(logo),
            })
        }
    }

    /// Let the current part of the animation end, then remove the logo.
    ///
    /// The intro and each ripple end on the exact symbol, so the animation never
    /// stops in the middle of a movement. The wait is at most one ripple when
    /// the graphics loop runs.
    pub async fn stop(self, graphics_manager: &'static graphics::Manager) -> Result<()> {
        let object = self.logo.get_inner_object() as *mut c_void;

        {
            let _lock = graphics_manager.lock().await;
            // SAFETY: the guard serializes the access to LVGL, and the logo is live.
            unsafe { end_after_current_part(object) };
        }
        for _ in 0..STOP_POLL_LIMIT {
            {
                let _lock = graphics_manager.lock().await;
                // SAFETY: the guard serializes the access to LVGL.
                if unsafe { lv_anim_get(object, None) }.is_null() {
                    break;
                }
            }
            task::Manager::sleep(STOP_POLL).await;
        }

        let _lock = graphics_manager.lock().await;

        unsafe {
            // LVGL can end an animation after the refresh of the same pass:
            // draw the final pose before the logo goes.
            lv_refr_now(ptr::null_mut());
            lv_anim_delete(object, Some(intro_callback));
            lv_anim_delete(object, Some(ripple_callback));
        }

        // Delete the logo before `_lock` is released.
        drop(ManuallyDrop::into_inner(self.logo));

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::timeline::*;

    const SIZE: i32 = 160;
    const REST: ArmState = ArmState {
        offset: 0,
        opacity: 255,
    };

    #[test]
    fn intro_starts_hidden_and_ends_on_the_exact_symbol() {
        assert_eq!(square_opacity(0), 0);
        assert_eq!(square_opacity(INTRO), 255);
        for index in 0..4 {
            let start = intro_arm(index, 0, SIZE);
            assert_eq!(start.opacity, 0);
            assert_eq!(start.offset, intro_distance(SIZE));
            assert_eq!(intro_arm(index, INTRO, SIZE), REST);
        }
    }

    #[test]
    fn intro_assembles_arms_clockwise() {
        // Top-left, then top-right, bottom-right and bottom-left.
        let time = ARM_DELAY + ARM_STAGGER + ARM_STAGGER / 2;
        let progress = |index| intro_arm(index, time, SIZE).opacity;
        assert!(progress(0) > progress(3));
        assert!(progress(3) > progress(2));
        assert_eq!(progress(2), 0);
        assert_eq!(progress(1), 0);
    }

    #[test]
    fn a_ripple_moves_outward_only() {
        for index in 0..4 {
            for time in (0..=RIPPLE).step_by(10) {
                let state = ripple_arm(index, time, SIZE);
                assert!((0..=pulse_distance(SIZE)).contains(&state.offset));
                assert!(state.opacity as i32 >= PULSE_OPACITY);
            }
        }
    }

    #[test]
    fn a_ripple_pulses_each_arm_and_starts_and_ends_on_the_exact_symbol() {
        for (index, rank) in CLOCKWISE_RANK.into_iter().enumerate() {
            assert_eq!(ripple_arm(index, 0, SIZE), REST);
            assert_eq!(ripple_arm(index, RIPPLE, SIZE), REST);

            let start = rank * PULSE_STAGGER;
            assert_eq!(ripple_arm(index, start, SIZE), REST);
            assert_eq!(
                ripple_arm(index, start + PULSE / 2, SIZE).offset,
                pulse_distance(SIZE)
            );
            assert_eq!(ripple_arm(index, start + PULSE, SIZE), REST);
        }
    }
}
