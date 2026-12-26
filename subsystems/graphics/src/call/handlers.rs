//! Handlers for calls the generated table does not expand inline.
//!
//! Every handler runs under the graphics lock, on behalf of one process. It
//! resolves handles through the process's table, validates every value, copies
//! what LVGL keeps, and writes the result back through the transport.

use super::{
    Call, Function, Word,
    error::{Error, Result},
    marshal::{
        MAX_STRING_BYTES, MAX_WIDGET_OPTIONS_BYTES, read_c_string, read_text, read_utf8_c_string,
        read_widget_options,
    },
    state::{Kind, State},
    transport::{SizedOutput, Transport, disjoint},
};
use crate::{Window, color::Color, lvgl};
use alloc::vec::Vec;
use core::{ffi::CStr, ptr::NonNull};

const MAX_RANGE_VALUE: i32 = 1_000_000;

/// The largest magnitude of a percentage. LVGL stores a percentage in half of the range below
/// `LV_COORD_MAX` and clamps larger values, so two different arguments would give one result.
const MAX_PERCENTAGE: i32 = (lvgl::LV_COORD_MAX as i32 - 1) / 2;

// Checked narrowing: a no-op on 32-bit callers, a range check on 64-bit ones.
fn checked_u32(value: Word) -> Result<u32> {
    u32::try_from(value).map_err(|_| Error::InvalidValue)
}

/// A signed 32-bit argument in a caller's word of `word_bits`. A 32-bit caller
/// passes it zero-extended and a 64-bit caller sign-extended, and only that
/// form is valid for each: a 64-bit word of `0x0000_0000_FFFF_FFFF` is not
/// `-1`. On a 32-bit host both forms are the same word.
pub(super) fn signed_word(value: Word, word_bits: u32) -> Result<i32> {
    let narrowed = value as u32 as i32;
    let extended = if word_bits == 32 {
        narrowed as u32 as Word
    } else {
        narrowed as isize as Word
    };
    if extended == value {
        Ok(narrowed)
    } else {
        Err(Error::InvalidValue)
    }
}

pub(super) fn dispatch_grid_tracks(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [object, columns, rows, ..] = call.arguments;
    state.object(object, None)?;
    let tracks = super::marshal::GridTracks::decode(
        memory,
        columns,
        rows,
        lvgl::LV_GRID_TEMPLATE_LAST as i32,
        lvgl::LV_GRID_CONTENT as i32,
    )?;
    state.set_grid_tracks(object, tracks)
}

/// One track that sizes itself to its content: the descriptors of a grid
/// object that the guest has not given tracks to. The arrays are static, so
/// LVGL can keep the pointers for the life of the object.
static DEFAULT_GRID_TRACKS: [i32; 2] = [
    lvgl::LV_GRID_CONTENT as i32,
    lvgl::LV_GRID_TEMPLATE_LAST as i32,
];

/// A grid object always owns descriptors. Without them LVGL treats the object
/// as a subgrid and copies `span` words of its parent's descriptor from the
/// object's own cell position. That position is a guest value, so the copy
/// reads past the end of the parent's array, and an empty copy leaves the
/// layout with no track (xila-project/core#1188). The host does not support
/// subgrids.
pub(super) fn dispatch_object_set_layout(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [object, layout, ..] = call.arguments;
    let pointer = state.object(object, None)?;
    let layout = checked_u32(layout)?;
    if layout > lvgl::lv_layout_t_LV_LAYOUT_GRID {
        return Err(Error::InvalidValue);
    }
    // SAFETY: the object is live under the lock.
    if layout == lvgl::lv_layout_t_LV_LAYOUT_GRID
        && unsafe {
            lvgl::lv_obj_get_style_grid_column_dsc_array(pointer, 0).is_null()
                || lvgl::lv_obj_get_style_grid_row_dsc_array(pointer, 0).is_null()
        }
    {
        // SAFETY: the pointers are static and the object is live under the lock.
        unsafe {
            lvgl::lv_obj_set_grid_dsc_array(
                pointer,
                DEFAULT_GRID_TRACKS.as_ptr(),
                DEFAULT_GRID_TRACKS.as_ptr(),
            )
        };
    }
    // SAFETY: as above.
    unsafe { lvgl::lv_obj_set_layout(pointer, layout) };
    Ok(())
}

fn valid_calendar_date(year: u32, month: u32, day: u32) -> bool {
    if year == 0 || year > u16::MAX as u32 || !(1..=12).contains(&month) {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days_in_month = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=days_in_month).contains(&day)
}

pub(super) fn dispatch_calendar_set_today(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [calendar, year, month, day, ..] = call.arguments;
    let year = checked_u32(year)?;
    let month = checked_u32(month)?;
    let day = checked_u32(day)?;
    if !valid_calendar_date(year, month, day) {
        return Err(Error::InvalidValue);
    }
    let calendar = state.object(calendar, Some(Kind::Calendar))?;
    unsafe { lvgl::lv_calendar_set_today_date(calendar, year, month, day) };
    Ok(())
}

pub(super) fn dispatch_calendar_set_highlights(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, pointer, count, ..] = call.arguments;
    if count > 32 {
        return Err(Error::ResourceLimit);
    }
    let byte_count = count.checked_mul(4).ok_or(Error::InvalidMemory)?;
    // Packed records: year (u16), month (u8), day (u8).
    let records = memory.bytes(pointer, byte_count)?;
    let mut dates = Vec::with_capacity(count);
    for &[year_low, year_high, month, day] in records.as_chunks::<4>().0 {
        let year = u16::from_le_bytes([year_low, year_high]);
        if !valid_calendar_date(u32::from(year), u32::from(month), u32::from(day)) {
            return Err(Error::InvalidValue);
        }
        dates.push(lvgl::lv_calendar_date_t { year, month, day });
    }
    let calendar = state.object(handle, Some(Kind::Calendar))?;
    let (dates_pointer, old_dates) = state.replace_calendar_highlights(handle, dates)?;
    unsafe { lvgl::lv_calendar_set_highlighted_dates(calendar, dates_pointer, count) };
    drop(old_dates);
    Ok(())
}

pub(super) fn dispatch_calendar_get_shown_date(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, output, ..] = call.arguments;
    memory.check_output(output, 4)?;
    let calendar = state.object(handle, Some(Kind::Calendar))?;
    let date = unsafe { lvgl::lv_calendar_get_showed_date(calendar) };
    if date.is_null() {
        return Err(Error::NativeFailure);
    }
    let date = unsafe { *date };
    memory.put::<u16>(output, date.year);
    memory.put::<u8>(output + 2, date.month);
    memory.put::<u8>(output + 3, date.day);
    Ok(())
}

pub(super) fn dispatch_chart_add_series(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, rgb, ..] = call.arguments;
    if state.chart_series_count(handle)? >= 8 {
        return Err(Error::ResourceLimit);
    }
    let chart = state.object(handle, Some(Kind::Chart))?;
    let rgb = checked_u32(rgb)?;
    let color = unsafe { lvgl::lv_color_hex(rgb) };
    let series = unsafe {
        lvgl::lv_chart_add_series(chart, color, lvgl::lv_chart_axis_t_LV_CHART_AXIS_PRIMARY_Y)
    };
    let series = NonNull::new(series).ok_or(Error::NativeFailure)?;
    let slot = state.add_chart_series(handle, series)?;
    memory.put::<u32>(call.result, slot);
    Ok(())
}

pub(super) fn dispatch_chart_set_values(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, slot, pointer, count, ..] = call.arguments;
    if count == 0 || count > 128 {
        return Err(Error::ResourceLimit);
    }
    let chart = state.object(handle, Some(Kind::Chart))?;
    let point_count = unsafe { lvgl::lv_chart_get_point_count(chart) } as usize;
    if count > point_count {
        return Err(Error::InvalidValue);
    }
    let series = state.chart_series(handle, slot)?;
    let values = memory.values::<i32>(pointer, count)?;
    for (index, value) in values.enumerate() {
        let index = u32::try_from(index).map_err(|_| Error::InvalidValue)?;
        unsafe { lvgl::lv_chart_set_series_value_by_id(chart, series.as_ptr(), index, value) };
    }
    Ok(())
}

pub(super) fn dispatch_chart_get_value(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, slot, index, ..] = call.arguments;
    let chart = state.object(handle, Some(Kind::Chart))?;
    let point_count = unsafe { lvgl::lv_chart_get_point_count(chart) };
    let index = checked_u32(index)?;
    if index >= point_count {
        return Err(Error::InvalidValue);
    }
    let series = state.chart_series(handle, slot)?;
    let values = unsafe { lvgl::lv_chart_get_series_y_array(chart, series.as_ptr()) };
    if values.is_null() {
        return Err(Error::NativeFailure);
    }
    let value = unsafe { *values.add(index as usize) };
    memory.put::<i32>(call.result, value);
    Ok(())
}

pub(super) fn dispatch_line_set_points(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, pointer, count, ..] = call.arguments;
    if count > 128 {
        return Err(Error::ResourceLimit);
    }
    // The handle is checked before the points, as in the other calls.
    let line = state.object(handle, Some(Kind::Line))?;
    let byte_count = count.checked_mul(8).ok_or(Error::InvalidMemory)?;
    // Packed records: x (i32), y (i32).
    let records = memory.bytes(pointer, byte_count)?;
    let coordinates = records
        .as_chunks::<8>()
        .0
        .iter()
        .map(
            |&[x0, x1, x2, x3, y0, y1, y2, y3]| lvgl::lv_point_precise_t {
                x: i32::from_le_bytes([x0, x1, x2, x3]),
                y: i32::from_le_bytes([y0, y1, y2, y3]),
            },
        );
    let pixels = lvgl::LV_COORD_MIN..=lvgl::LV_COORD_MAX as i32;
    // The integer renderer multiplies encoded percentages by the object size.
    // Accept only signed pixel coordinates so this multiplication cannot overflow.
    // See xila-project/core#1049 for the separate software draw limits.
    if coordinates
        .clone()
        .any(|point| !pixels.contains(&point.x) || !pixels.contains(&point.y))
    {
        return Err(Error::InvalidValue);
    }
    let mut points = Vec::new();
    points
        .try_reserve_exact(count)
        .map_err(|_| Error::ResourceLimit)?;
    points.extend(coordinates);
    let (points_pointer, old_points) = state.replace_line_points(handle, points)?;
    unsafe { lvgl::lv_line_set_points(line, points_pointer, count as u32) };
    drop(old_points);
    Ok(())
}

/// Append a text label or a button to a list: one string copied by LVGL,
/// charged to the process's widget budget, registered under its own kind.
fn list_add(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    button: bool,
) -> Result<()> {
    let [list_handle, text_pointer, ..] = call.arguments;
    let list = state.object(list_handle, Some(Kind::List))?;
    if unsafe { lvgl::lv_obj_get_child_count(list) } >= 64 {
        return Err(Error::ResourceLimit);
    }
    let text = read_c_string(memory, text_pointer)?;
    let text_bytes = text.to_bytes_with_nul().len();
    disjoint(call.result, 4, text_pointer, text_bytes)?;
    state.validate_new_widget_options_size(text_bytes)?;
    state.ensure_capacity()?;
    let (pointer, kind) = unsafe {
        if button {
            (
                lvgl::lv_list_add_button(list, core::ptr::null(), text.as_ptr()),
                Kind::ListButton,
            )
        } else {
            (lvgl::lv_list_add_text(list, text.as_ptr()), Kind::ListText)
        }
    };
    let handle = state.insert(pointer, kind, Some(list_handle))?;
    state.commit_widget_options_size(handle, text_bytes)?;
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

pub(super) fn dispatch_list_add_text(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    list_add(state, memory, call, false)
}

pub(super) fn dispatch_list_add_text_button(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    list_add(state, memory, call, true)
}

pub(super) fn dispatch_list_set_button_text(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [list_handle, button_handle, text_pointer, ..] = call.arguments;
    let list = state.object(list_handle, Some(Kind::List))?;
    let button = state.object(button_handle, Some(Kind::ListButton))?;
    if unsafe { lvgl::lv_obj_get_parent(button) } != list {
        return Err(Error::InvalidHandle);
    }
    let text = read_c_string(memory, text_pointer)?;
    let text_bytes = text.to_bytes_with_nul().len();
    disjoint(call.result, 4, text_pointer, text_bytes)?;
    state.validate_widget_options_size(button_handle, text_bytes)?;
    unsafe { lvgl::lv_list_set_button_text(list, button, text.as_ptr()) };
    state.commit_widget_options_size(button_handle, text_bytes)
}

pub(super) fn dispatch_tileview_add_tile(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [view_handle, column, row, directions, ..] = call.arguments;
    let view = state.object(view_handle, Some(Kind::Tileview))?;
    let column = u8::try_from(column).map_err(|_| Error::InvalidValue)?;
    let row = u8::try_from(row).map_err(|_| Error::InvalidValue)?;
    let directions = checked_u32(directions)?;
    if directions & !lvgl::lv_dir_t_LV_DIR_ALL != 0 {
        return Err(Error::InvalidValue);
    }
    if unsafe { lvgl::lv_obj_get_child_count(view) } >= 32 {
        return Err(Error::ResourceLimit);
    }
    if state.tile_position_in_use(view_handle, column, row)? {
        return Err(Error::InvalidValue);
    }
    state.ensure_capacity()?;
    let pointer = unsafe { lvgl::lv_tileview_add_tile(view, column, row, directions) };
    let handle = state.insert(pointer, Kind::Tile, Some(view_handle))?;
    state.set_tile_position(handle, (column, row))?;
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

pub(super) fn dispatch_tileview_set_tile(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [view_handle, tile_handle, animated, ..] = call.arguments;
    if animated > 1 {
        return Err(Error::InvalidValue);
    }
    if !state.is_child_of(tile_handle, view_handle, Kind::Tile)? {
        return Err(Error::InvalidHandle);
    }
    let view = state.object(view_handle, Some(Kind::Tileview))?;
    let tile = state.object(tile_handle, Some(Kind::Tile))?;
    unsafe { lvgl::lv_tileview_set_tile(view, tile, animated != 0) };
    Ok(())
}

pub(super) fn dispatch_tileview_get_tile_active(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [view_handle, ..] = call.arguments;
    let view = state.object(view_handle, Some(Kind::Tileview))?;
    // SAFETY: `view` is a live tileview from the state, and the caller holds
    // the graphics lock. The call only returns the stored address.
    let active = unsafe { lvgl::lv_tileview_get_tile_active(view) };
    // LVGL keeps the address of the active tile after the tile is deleted.
    // Compare it with the live children before anything reads through it.
    // SAFETY: `view` is a live tileview and the caller holds the graphics
    // lock. Both calls read only the child array of `view` and never
    // dereference `active`.
    let live = (0..unsafe { lvgl::lv_obj_get_child_count(view) })
        .any(|index| unsafe { lvgl::lv_obj_get_child(view, index as i32) } == active);
    let active = if live { active } else { core::ptr::null_mut() };
    let handle = state.handle_for(active);
    if !active.is_null() && handle == 0 {
        return Err(Error::InvalidHandle);
    }
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

pub(super) fn dispatch_theme_variant(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, variant, ..] = call.arguments;
    let variant = checked_u32(variant)?;
    if variant > lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_DESTRUCTIVE {
        return Err(Error::InvalidValue);
    }
    let (object, kind) = state.object_with_kind(handle)?;
    if !matches!(kind, Kind::Button | Kind::Badge) {
        return Err(Error::InvalidHandle);
    }
    unsafe { lvgl::lv_theme_shadcn_set_variant(object, variant) };
    Ok(())
}

pub(super) fn dispatch_theme_error(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, error, ..] = call.arguments;
    if error > 1 {
        return Err(Error::InvalidValue);
    }
    let (object, kind) = state.object_with_kind(handle)?;
    if !matches!(
        kind,
        Kind::Textarea | Kind::Spinbox | Kind::Dropdown | Kind::Roller | Kind::Label
    ) {
        return Err(Error::InvalidHandle);
    }
    unsafe { lvgl::lv_theme_shadcn_set_error(object, error != 0) };
    Ok(())
}

pub(super) fn dispatch_text_role(
    state: &mut State,
    _memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [handle, role, ..] = call.arguments;
    let role = checked_u32(role)?;
    if role > lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_CODE {
        return Err(Error::InvalidValue);
    }
    let object = state.object(handle, None)?;
    unsafe { lvgl::lv_theme_shadcn_set_text_role(object, role) };
    Ok(())
}

pub(super) fn dispatch_badge_create(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [parent_handle, text_pointer, variant, ..] = call.arguments;
    let variant = checked_u32(variant)?;
    if variant > lvgl::lv_theme_shadcn_variant_t_LV_THEME_SHADCN_VARIANT_DESTRUCTIVE {
        return Err(Error::InvalidValue);
    }
    let parent = state.parent(parent_handle)?;
    let text = read_c_string(memory, text_pointer)?;
    let text_bytes = text.to_bytes_with_nul().len();
    disjoint(call.result, 4, text_pointer, text_bytes)?;
    state.validate_new_widget_options_size(text_bytes)?;
    state.ensure_capacity()?;
    let badge = unsafe { lvgl::lv_label_create(parent) };
    let handle = state.insert(badge, Kind::Badge, Some(parent_handle))?;
    unsafe {
        lvgl::lv_label_set_text(badge, text.as_ptr());
        lvgl::lv_theme_shadcn_set_variant(badge, variant);
    }
    state.commit_widget_options_size(handle, text_bytes)?;
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

pub(super) fn dispatch_card_create(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
) -> Result<()> {
    let [parent_handle, ..] = call.arguments;
    let parent = state.parent(parent_handle)?;
    state.ensure_capacity()?;
    let card = unsafe { lvgl::lv_obj_create(parent) };
    let handle = state.insert(card, Kind::Card, Some(parent_handle))?;
    unsafe { crate::theme::set_surface(card, crate::theme::Surface::Card) };
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

fn selected_option(options: &CStr, selected: u32) -> Result<&[u8]> {
    let options = options.to_bytes();
    if options.len() >= MAX_WIDGET_OPTIONS_BYTES {
        return Err(Error::ResourceLimit);
    }
    let option = options
        .split(|byte| *byte == b'\n')
        .nth(selected as usize)
        .ok_or(Error::InvalidValue)?;
    if option.len() >= MAX_STRING_BYTES {
        return Err(Error::ResourceLimit);
    }
    Ok(option)
}

type Object = *mut lvgl::lv_obj_t;

// Calls on one object with scalar words. The table generated from the ABI
// declaration passes the native function; each shape is one function here, so
// a dozen calls cost a dozen call sites rather than a dozen copies of the
// handle lookup and the range check. The object is resolved first, so a bad
// handle outranks a bad value.

pub(super) fn object_call(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object),
) -> Result<()> {
    native(state.object(call.arguments[0], kind)?);
    Ok(())
}

pub(super) fn object_set_bool(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object, bool),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    if call.arguments[1] > 1 {
        return Err(Error::InvalidValue);
    }
    native(object, call.arguments[1] != 0);
    Ok(())
}

pub(super) fn object_set_u8(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object, u8),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    native(
        object,
        u8::try_from(call.arguments[1]).map_err(|_| Error::InvalidValue)?,
    );
    Ok(())
}

pub(super) fn object_set_u32(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    range: core::ops::RangeInclusive<u32>,
    native: fn(Object, u32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    let value = checked_u32(call.arguments[1])?;
    if !range.contains(&value) {
        return Err(Error::InvalidValue);
    }
    native(object, value);
    Ok(())
}

/// A `u32` made of the bits in `mask` only.
pub(super) fn object_set_mask(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    mask: u32,
    native: fn(Object, u32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    let value = checked_u32(call.arguments[1])?;
    if value & !mask != 0 {
        return Err(Error::InvalidValue);
    }
    native(object, value);
    Ok(())
}

pub(super) fn object_set_i32(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object, i32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    native(object, signed_word(call.arguments[1], memory.word_bits())?);
    Ok(())
}

pub(super) fn object_set_i32_pair(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    native: fn(Object, i32, i32),
) -> Result<()> {
    let object = state.object(call.arguments[0], None)?;
    let bits = memory.word_bits();
    let first = signed_word(call.arguments[1], bits)?;
    native(object, first, signed_word(call.arguments[2], bits)?);
    Ok(())
}

/// A `u32` above `max` is a resource limit rather than an invalid value.
pub(super) fn object_set_u32_limit(
    state: &mut State,
    call: &Call,
    kind: Option<Kind>,
    max: u32,
    native: fn(Object, u32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    let value = checked_u32(call.arguments[1])?;
    if value > max {
        return Err(Error::ResourceLimit);
    }
    native(object, value);
    Ok(())
}

/// A UTF-8 string of at most `limit` bytes, NUL included. LVGL copies it, so
/// it never retains the caller's memory.
pub(super) fn object_set_text(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    limit: usize,
    native: fn(Object, *const core::ffi::c_char),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    native(
        object,
        read_text(memory, call.arguments[1], limit)?.as_ptr(),
    );
    Ok(())
}

/// A pair of signed words with `minimum < maximum`, both within the range
/// limit.
fn range_words(call: &Call, memory: &dyn Transport) -> Result<(i32, i32)> {
    let bits = memory.word_bits();
    let minimum = signed_word(call.arguments[1], bits)?;
    let maximum = signed_word(call.arguments[2], bits)?;
    if minimum >= maximum || minimum < -MAX_RANGE_VALUE || maximum > MAX_RANGE_VALUE {
        return Err(Error::InvalidValue);
    }
    Ok((minimum, maximum))
}

pub(super) fn object_set_range(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object, i32, i32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    let (minimum, maximum) = range_words(call, memory)?;
    native(object, minimum, maximum);
    Ok(())
}

// A value word of a style call, converted to the native property value. The
// word's width tells a zero-extended signed word from a sign-extended one.

pub(super) fn style_color(value: Word, _: u32) -> Result<lvgl::lv_color_t> {
    let rgb = checked_u32(value)?;
    if rgb > 0x00ff_ffff {
        return Err(Error::InvalidValue);
    }
    Ok(unsafe { lvgl::lv_color_hex(rgb) })
}

pub(super) fn style_font(value: Word, _: u32) -> Result<&'static lvgl::lv_font_t> {
    Ok(match value {
        0 => crate::fonts::get_font_small(),
        1 => crate::fonts::get_font_medium(),
        2 => crate::fonts::get_font_large(),
        3 => crate::fonts::get_font_extra_large(),
        4 => crate::fonts::get_font_monospace_small(),
        5 => crate::fonts::get_font_monospace_medium(),
        _ => return Err(Error::InvalidValue),
    })
}

pub(super) fn i32_between(value: Word, word_bits: u32, min: i32, max: i32) -> Result<i32> {
    let value = signed_word(value, word_bits)?;
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(Error::InvalidValue)
    }
}

pub(super) fn u32_at_most(value: Word, max: u32) -> Result<u32> {
    let value = checked_u32(value)?;
    if value > max {
        return Err(Error::InvalidValue);
    }
    Ok(value)
}

/// `(object, value, selector)`: the value converted for the property, and a
/// style selector made of known parts and states.
pub(super) fn object_set_style<V>(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    convert: fn(Word, u32) -> Result<V>,
    native: fn(Object, V, u32),
) -> Result<()> {
    let object = state.object(call.arguments[0], kind)?;
    let value = convert(call.arguments[1], memory.word_bits())?;
    let selector = checked_u32(call.arguments[2])?;
    super::marshal::validate_style_selector(selector)?;
    native(object, value, selector);
    Ok(())
}

// Helpers that run one of several native calls by the object's kind. The
// closure returns `None` for a kind the call does not accept.

pub(super) fn object_get_i32_by_kind(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    native: fn(Object, Kind) -> Option<i32>,
) -> Result<()> {
    let (object, kind) = state.object_with_kind(call.arguments[0])?;
    let value = native(object, kind).ok_or(Error::InvalidHandle)?;
    memory.put::<i32>(call.result, value);
    Ok(())
}

/// A word of at most `max`, then the native call of the object's kind.
pub(super) fn object_set_enum_by_kind(
    state: &mut State,
    call: &Call,
    max: u32,
    native: fn(Object, Kind, u32) -> Option<()>,
) -> Result<()> {
    let (object, kind) = state.object_with_kind(call.arguments[0])?;
    let value = call.arguments[1];
    if value > max as Word {
        return Err(Error::InvalidValue);
    }
    native(object, kind, value as u32).ok_or(Error::InvalidHandle)
}

pub(super) fn object_set_range_by_kind(
    state: &mut State,
    memory: &dyn Transport,
    call: &Call,
    native: fn(Object, Kind, i32, i32) -> Option<()>,
) -> Result<()> {
    let (object, kind) = state.object_with_kind(call.arguments[0])?;
    let (minimum, maximum) = range_words(call, memory)?;
    native(object, kind, minimum, maximum).ok_or(Error::InvalidHandle)
}

pub(super) fn object_get_u32(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object) -> u32,
) -> Result<()> {
    let value = native(state.object(call.arguments[0], kind)?);
    memory.put::<u32>(call.result, value);
    Ok(())
}

pub(super) fn object_get_i32(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    kind: Option<Kind>,
    native: fn(Object) -> i32,
) -> Result<()> {
    let value = native(state.object(call.arguments[0], kind)?);
    memory.put::<i32>(call.result, value);
    Ok(())
}

/// A `(parent) -> object` constructor, registered under `kind`.
pub(super) fn create(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    kind: Kind,
    constructor: unsafe extern "C" fn(*mut lvgl::lv_obj_t) -> *mut lvgl::lv_obj_t,
) -> Result<()> {
    state.ensure_capacity()?;
    let parent_handle = call.arguments[0];
    let parent = state.parent(parent_handle)?;
    let object = unsafe { constructor(parent) };
    let handle = state.insert(object, kind, Some(parent_handle))?;
    memory.put::<u32>(call.result, handle as u32);
    Ok(())
}

/// Calls without a generated arm. Each family shares its validation.
#[allow(clippy::useless_conversion)]
pub(super) fn manual(
    state: &mut State,
    memory: &mut dyn Transport,
    call: &Call,
    function: Function,
    lvgl: &mut lvgl_rust::Lvgl,
) -> Result<()> {
    let [a, b, c, ..] = call.arguments;
    let bits = memory.word_bits();
    match function {
        Function::WindowCreate => {
            state.ensure_capacity()?;
            let manager = state.manager.ok_or(Error::Unavailable)?;
            let window = manager.create_window(lvgl).map_err(|error| match error {
                // LVGL returned NULL, or a Rust allocation failed.
                crate::Error::FailedToCreateObject | crate::Error::OutOfMemory => {
                    Error::ResourceLimit
                }
                _ => Error::NativeFailure,
            })?;
            let window = window.into_raw();
            let handle = state.insert(window.as_ptr().cast(), Kind::Window, None)?;
            memory.put::<u32>(call.result, handle as u32);
        }
        #[cfg(feature = "file_browser")]
        Function::FilePickerCreate => {
            state.ensure_capacity()?;
            let parent = state.parent(a)?;
            let mode = match b {
                0 => crate::file_browser::FileBrowserMode::OpenFile,
                1 => crate::file_browser::FileBrowserMode::SaveFile,
                2 => crate::file_browser::FileBrowserMode::Directory,
                _ => return Err(Error::InvalidValue),
            };
            let initial = read_utf8_c_string(memory, c)?;
            disjoint(call.result, 4, c, initial.len() + 1)?;
            let (vfs, task) = state.file_system.ok_or(Error::Unavailable)?;
            let picker = unsafe {
                crate::file_browser::FileBrowser::new(lvgl, parent, vfs, task, mode, initial, None)
            }
            .map_err(|error| match error {
                crate::Error::InvalidParameter => Error::InvalidValue,
                _ => Error::NativeFailure,
            })?;
            let handle = state.insert(picker.as_ptr().cast(), Kind::FileBrowser, Some(a))?;
            memory.put::<u32>(call.result, handle as u32);
        }
        #[cfg(feature = "file_browser")]
        Function::FilePickerReset => {
            let picker = state
                .object(a, Some(Kind::FileBrowser))?
                .cast::<crate::file_browser::FileBrowser>();
            let mode = match b {
                0 => crate::file_browser::FileBrowserMode::OpenFile,
                1 => crate::file_browser::FileBrowserMode::SaveFile,
                2 => crate::file_browser::FileBrowserMode::Directory,
                _ => return Err(Error::InvalidValue),
            };
            let initial = read_utf8_c_string(memory, c)?;
            unsafe { (*picker).reset(lvgl, mode, initial) }.map_err(|error| match error {
                crate::Error::InvalidParameter => Error::InvalidValue,
                _ => Error::NativeFailure,
            })?;
        }
        #[cfg(feature = "file_browser")]
        Function::FilePickerGetStatus => {
            let picker = state
                .object(a, Some(Kind::FileBrowser))?
                .cast::<crate::file_browser::FileBrowser>();
            let status = match unsafe { (*picker).status() } {
                crate::file_browser::FileBrowserStatus::Pending => 0u32,
                crate::file_browser::FileBrowserStatus::Selected => 1,
                crate::file_browser::FileBrowserStatus::Cancelled => 2,
            };
            memory.put::<u32>(call.result, status);
        }
        #[cfg(feature = "file_browser")]
        Function::FilePickerGetPath => {
            let output = SizedOutput::new(memory, b, c, call.arguments[3])?;
            let picker = state
                .object(a, Some(Kind::FileBrowser))?
                .cast::<crate::file_browser::FileBrowser>();
            // SAFETY: the picker is live under the graphics lock. Writing the output does
            // not call LVGL or change the picker.
            let path = unsafe { (*picker).selected_path() }.ok_or(Error::End)?;
            output.string(memory, path.as_bytes())?;
        }
        Function::ObjectSetPadding => {
            let object = state.object(a, None)?;
            let padding = i32::try_from(b).map_err(|_| Error::InvalidValue)?;
            if !(0..=64).contains(&padding) {
                return Err(Error::InvalidValue);
            }
            unsafe {
                lvgl::lv_obj_set_style_pad_all(object, padding, 0);
                lvgl::lv_obj_set_style_pad_row(object, padding, 0);
                lvgl::lv_obj_set_style_pad_column(object, padding, 0);
            }
        }
        Function::ObjectAlign => {
            let object = state.object(a, None)?;
            if b > lvgl::lv_align_t_LV_ALIGN_OUT_RIGHT_BOTTOM as Word {
                return Err(Error::InvalidValue);
            }
            let x = signed_word(c, bits)?;
            let y = signed_word(call.arguments[3], bits)?;
            unsafe { lvgl::lv_obj_align(object, b as _, x, y) };
        }
        Function::ObjectSetBackground => {
            let object = state.object(a, None)?;
            let rgb = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let opacity = u8::try_from(c).map_err(|_| Error::InvalidValue)?;
            let selector = u32::try_from(call.arguments[3]).map_err(|_| Error::InvalidValue)?;
            super::marshal::validate_style_selector(selector)?;
            if rgb > 0x00ff_ffff {
                return Err(Error::InvalidValue);
            }
            let color = unsafe { lvgl::lv_color_hex(rgb) };
            unsafe {
                lvgl::lv_obj_set_style_bg_color(object, color, selector);
                lvgl::lv_obj_set_style_bg_opa(object, opacity, selector);
            }
        }
        Function::ObjectSetBorder => {
            let object = state.object(a, None)?;
            let rgb = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let width = signed_word(c, bits)?;
            let side = u32::try_from(call.arguments[3]).map_err(|_| Error::InvalidValue)?;
            let selector = u32::try_from(call.arguments[4]).map_err(|_| Error::InvalidValue)?;
            super::marshal::validate_style_selector(selector)?;
            if rgb > 0x00ff_ffff || !(0..=64).contains(&width) || side & !0x1f != 0 {
                return Err(Error::InvalidValue);
            }
            let color = unsafe { lvgl::lv_color_hex(rgb) };
            unsafe {
                lvgl::lv_obj_set_style_border_color(object, color, selector);
                lvgl::lv_obj_set_style_border_width(object, width, selector);
                lvgl::lv_obj_set_style_border_side(object, side, selector);
            }
        }
        Function::ObjectSetSurface => {
            let object = state.object(a, None)?;
            let surface = match b {
                0 => crate::theme::Surface::Background,
                1 => crate::theme::Surface::Card,
                2 => crate::theme::Surface::Popover,
                3 => crate::theme::Surface::Muted,
                _ => return Err(Error::InvalidValue),
            };
            unsafe { crate::theme::set_surface(object, surface) };
        }
        Function::ObjectSetMinMaxSize => {
            let object = state.object(a, None)?;
            let min_width = signed_word(b, bits)?;
            let max_width = signed_word(c, bits)?;
            let min_height = signed_word(call.arguments[3], bits)?;
            let max_height = signed_word(call.arguments[4], bits)?;
            let selector = u32::try_from(call.arguments[5]).map_err(|_| Error::InvalidValue)?;
            super::marshal::validate_style_selector(selector)?;
            if !(0..=16_384).contains(&min_width)
                || !(0..=16_384).contains(&max_width)
                || !(0..=16_384).contains(&min_height)
                || !(0..=16_384).contains(&max_height)
                || min_width > max_width
                || min_height > max_height
            {
                return Err(Error::InvalidValue);
            }
            unsafe {
                lvgl::lv_obj_set_style_min_width(object, min_width, selector);
                lvgl::lv_obj_set_style_max_width(object, max_width, selector);
                lvgl::lv_obj_set_style_min_height(object, min_height, selector);
                lvgl::lv_obj_set_style_max_height(object, max_height, selector);
            }
        }
        Function::CalendarSetMonthShown => {
            let calendar = state.object(a, Some(Kind::Calendar))?;
            let year = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let month = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            if year == 0 || year > u16::MAX as u32 || !(1..=12).contains(&month) {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_calendar_set_month_shown(calendar, year, month) };
        }
        Function::ChartSetAxisRange => {
            let chart = state.object(a, Some(Kind::Chart))?;
            let axis = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let minimum = signed_word(c, bits)?;
            let maximum = signed_word(call.arguments[3], bits)?;
            if !matches!(axis, 0 | 1 | 2 | 4)
                || minimum >= maximum
                || minimum < -MAX_RANGE_VALUE
                || maximum > MAX_RANGE_VALUE
            {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_chart_set_axis_range(chart, axis, minimum, maximum) };
        }
        Function::SpinboxSetValue => {
            let spinbox = state.object(a, Some(Kind::Spinbox))?;
            let value = signed_word(b, bits)?;
            let minimum = unsafe { lvgl::lv_spinbox_get_min_value(spinbox) };
            let maximum = unsafe { lvgl::lv_spinbox_get_max_value(spinbox) };
            if !(minimum..=maximum).contains(&value) {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_spinbox_set_value(spinbox, value) };
        }
        Function::SpinboxSetDigitFormat => {
            let spinbox = state.object(a, Some(Kind::Spinbox))?;
            let digits = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let separator = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            if !(1..=10).contains(&digits) || separator >= digits {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_spinbox_set_digit_format(spinbox, digits, separator) };
        }
        Function::RangeSetValue => {
            let (object, kind) = state.object_with_kind(a)?;
            let value = signed_word(b, bits)?;
            if !(-MAX_RANGE_VALUE..=MAX_RANGE_VALUE).contains(&value) || c > 1 {
                return Err(Error::InvalidValue);
            }
            match kind {
                Kind::Arc => {
                    if c != 0 {
                        return Err(Error::InvalidValue);
                    }
                    let minimum = unsafe { lvgl::lv_arc_get_min_value(object) };
                    let maximum = unsafe { lvgl::lv_arc_get_max_value(object) };
                    if !(minimum..=maximum).contains(&value) {
                        return Err(Error::InvalidValue);
                    }
                    unsafe { lvgl::lv_arc_set_value(object, value) };
                }
                Kind::Bar => {
                    let minimum = unsafe { lvgl::lv_bar_get_min_value(object) };
                    let maximum = unsafe { lvgl::lv_bar_get_max_value(object) };
                    if !(minimum..=maximum).contains(&value) {
                        return Err(Error::InvalidValue);
                    }
                    unsafe { lvgl::lv_bar_set_value(object, value, c != 0) };
                }
                Kind::Slider => {
                    let minimum = unsafe { lvgl::lv_slider_get_min_value(object) };
                    let maximum = unsafe { lvgl::lv_slider_get_max_value(object) };
                    if !(minimum..=maximum).contains(&value) {
                        return Err(Error::InvalidValue);
                    }
                    unsafe { lvgl::lv_slider_set_value(object, value, c != 0) };
                }
                _ => return Err(Error::InvalidHandle),
            }
        }
        Function::SpinnerSetAnimation => {
            let spinner = state.object(a, Some(Kind::Spinner))?;
            let duration = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let sweep = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            if duration > 600_000 || sweep > 360 {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_spinner_set_anim_params(spinner, duration, sweep) };
        }
        Function::DropdownSetOptions => {
            let dropdown = state.object(a, Some(Kind::Dropdown))?;
            let options = read_widget_options(memory, b)?;
            let retained_bytes = options.to_bytes_with_nul().len();
            state.validate_widget_options_size(a, retained_bytes)?;
            // LVGL's dynamic setter copies options into its own allocation.
            unsafe { lvgl::lv_dropdown_set_options(dropdown, options.as_ptr()) };
            state.commit_widget_options_size(a, retained_bytes)?;
        }
        Function::DropdownSetSelected => {
            let dropdown = state.object(a, Some(Kind::Dropdown))?;
            let selected = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let count = unsafe { lvgl::lv_dropdown_get_option_count(dropdown) };
            if selected >= count {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_dropdown_set_selected(dropdown, selected) };
        }
        Function::RollerSetOptions => {
            let roller = state.object(a, Some(Kind::Roller))?;
            let options = read_widget_options(memory, b)?;
            if c > 1 {
                return Err(Error::InvalidValue);
            }
            let bytes = options.to_bytes_with_nul().len();
            if c == lvgl::lv_roller_mode_t_LV_ROLLER_MODE_INFINITE as Word
                && bytes > super::marshal::MAX_ROLLER_INFINITE_OPTIONS_BYTES
            {
                return Err(Error::ResourceLimit);
            }
            let retained_bytes = bytes
                .checked_mul(
                    if c == lvgl::lv_roller_mode_t_LV_ROLLER_MODE_INFINITE as Word {
                        15
                    } else {
                        1
                    },
                )
                .ok_or(Error::ResourceLimit)?;
            state.validate_widget_options_size(a, retained_bytes)?;
            // LVGL copies the option string, including in infinite mode.
            unsafe { lvgl::lv_roller_set_options(roller, options.as_ptr(), c as _) };
            state.commit_widget_options_size(a, retained_bytes)?;
        }
        Function::RollerSetSelected => {
            let roller = state.object(a, Some(Kind::Roller))?;
            let selected = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let animated = call.arguments[2];
            if animated > 1 || selected >= unsafe { lvgl::lv_roller_get_option_count(roller) } {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_roller_set_selected(roller, selected, animated != 0) };
        }
        Function::DropdownGetSelectedString | Function::RollerGetSelectedString => {
            let (selected, options) = if function == Function::DropdownGetSelectedString {
                let dropdown = state.object(a, Some(Kind::Dropdown))?;
                unsafe {
                    (
                        lvgl::lv_dropdown_get_selected(dropdown),
                        lvgl::lv_dropdown_get_options(dropdown),
                    )
                }
            } else {
                let roller = state.object(a, Some(Kind::Roller))?;
                unsafe {
                    (
                        lvgl::lv_roller_get_selected(roller),
                        lvgl::lv_roller_get_options(roller),
                    )
                }
            };
            let output = SizedOutput::new(memory, b, c, call.arguments[3])?;
            if options.is_null() {
                return Err(Error::NativeFailure);
            }
            let options = unsafe { CStr::from_ptr(options) };
            output.string(memory, selected_option(options, selected)?)?;
        }
        Function::ObjectSetFlexAlign => {
            let object = state.object(a, None)?;
            let main = b;
            let cross = c;
            let track = call.arguments[3];
            if [main, cross, track]
                .iter()
                .any(|&align| align > lvgl::lv_flex_align_t_LV_FLEX_ALIGN_SPACE_BETWEEN as Word)
            {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_obj_set_flex_align(object, main as _, cross as _, track as _) };
        }
        Function::GridFr => {
            let weight = u8::try_from(a).map_err(|_| Error::InvalidValue)?;
            if !(0..=99).contains(&weight) {
                return Err(Error::InvalidValue);
            }
            let descriptor = unsafe { lvgl::lv_grid_fr(weight) };
            memory.put::<i32>(call.result, descriptor);
        }
        Function::ObjectSetGridAlign => {
            let object = state.object(a, None)?;
            let column = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let row = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            if column > lvgl::lv_grid_align_t_LV_GRID_ALIGN_SPACE_BETWEEN
                || row > lvgl::lv_grid_align_t_LV_GRID_ALIGN_SPACE_BETWEEN
            {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_obj_set_grid_align(object, column, row) };
        }
        Function::ObjectSetGridCell => {
            let object = state.object(a, None)?;
            let column_align = u32::try_from(b).map_err(|_| Error::InvalidValue)?;
            let column = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            let column_span = u32::try_from(call.arguments[3]).map_err(|_| Error::InvalidValue)?;
            let row_align = u32::try_from(call.arguments[4]).map_err(|_| Error::InvalidValue)?;
            let row = u32::try_from(call.arguments[5]).map_err(|_| Error::InvalidValue)?;
            let row_span = u32::try_from(call.arguments[6]).map_err(|_| Error::InvalidValue)?;
            if column_align > lvgl::lv_grid_align_t_LV_GRID_ALIGN_SPACE_BETWEEN
                || row_align > lvgl::lv_grid_align_t_LV_GRID_ALIGN_SPACE_BETWEEN
                || column >= (super::marshal::MAX_GRID_TRACKS_PER_AXIS - 1) as u32
                || row >= (super::marshal::MAX_GRID_TRACKS_PER_AXIS - 1) as u32
                || column_span == 0
                || column_span > (super::marshal::MAX_GRID_TRACKS_PER_AXIS - 1) as u32
                || row_span == 0
                || row_span > (super::marshal::MAX_GRID_TRACKS_PER_AXIS - 1) as u32
            {
                return Err(Error::InvalidValue);
            }
            unsafe {
                lvgl::lv_obj_set_grid_cell(
                    object,
                    column_align,
                    column as i32,
                    column_span as i32,
                    row_align,
                    row as i32,
                    row_span as i32,
                )
            };
        }
        Function::TabviewAddTab => {
            state.ensure_capacity()?;
            let parent = state.object(a, Some(Kind::TabView))?;
            let text = read_c_string(memory, b)?;
            disjoint(call.result, 4, b, text.to_bytes_with_nul().len())?;
            // LVGL copies the tab caption; it never retains guest memory.
            let tab = unsafe { lvgl::lv_tabview_add_tab(parent, text.as_ptr()) };
            let handle = state.insert(tab, Kind::Object, Some(a))?;
            memory.put::<u32>(call.result, handle as u32);
        }
        Function::ObjectDelete => {
            unsafe { lvgl::lv_obj_delete(state.object(a, None)?) };
        }
        Function::WindowSetCaption => {
            let pointer = state.object(a, Some(Kind::Window))?;
            let name = read_utf8_c_string(memory, b)?;
            let label = if c == 0 {
                core::ptr::null_mut()
            } else {
                state.object(c, Some(Kind::Label))?
            };
            // SAFETY: the session protects both objects. The handles belong
            // to this process and the window checks the label's parent tree.
            unsafe {
                let window = Window::from_raw(pointer).ok_or(Error::InvalidHandle)?;
                if !Window::set_caption(window, name, label) {
                    return Err(Error::InvalidValue);
                }
            }
        }
        Function::WindowSetIcon => {
            let pointer = state.object(a, Some(Kind::Window))?;
            let text = read_c_string(memory, b)?
                .to_str()
                .map_err(|_| Error::InvalidValue)?;
            let color = u32::try_from(c).map_err(|_| Error::InvalidValue)?;
            let color = lvgl::lv_color_t {
                red: (color >> 16) as u8,
                green: (color >> 8) as u8,
                blue: color as u8,
            };
            // SAFETY: the session holds the lock and the handle resolved a live window.
            unsafe {
                let window = Window::from_raw(pointer).ok_or(Error::InvalidHandle)?;
                Window::set_icon(window, text, Color::from_lvgl_color(color));
            }
        }
        Function::WindowPopEvent => {
            if b != 1 {
                return Err(Error::Unsupported);
            }
            let output = SizedOutput::new(memory, c, call.arguments[3], call.arguments[4])?;
            let pointer = state.object(a, Some(Kind::Window))?;
            let window = unsafe { Window::from_raw(pointer) }.ok_or(Error::InvalidHandle)?;
            const SIZE: u32 = 32;
            if output.is_short(SIZE) && unsafe { Window::peek_event(window) }.is_none() {
                return Err(Error::End);
            }
            let bytes = output.bytes(memory, SIZE)?;
            let event = unsafe { Window::pop_event(window) }.ok_or(Error::End)?;
            let target = state.event_handle_for(pointer, &event) as u32;
            super::events::encode(bytes, &event, target);
            output.complete(memory, SIZE);
        }
        Function::WindowWaitEvent => {
            // The executor only checks the queue. A transport that can suspend
            // its caller waits with `register_event_waker` instead.
            let pointer = state.object(a, Some(Kind::Window))?;
            let window = unsafe { Window::from_raw(pointer) }.ok_or(Error::InvalidHandle)?;
            if unsafe { Window::peek_event(window) }.is_none() {
                return Err(Error::End);
            }
        }
        Function::IndexedCanvasCreate => {
            state.ensure_capacity()?;
            let parent = state.parent(a)?;
            let width = u16::try_from(b).map_err(|_| Error::InvalidValue)?;
            let height = u16::try_from(c).map_err(|_| Error::InvalidValue)?;
            state.validate_canvas_pixels(width as usize, height as usize)?;
            let canvas = super::canvas::IndexedCanvas::new(width as usize, height as usize)?;
            let object = unsafe { lvgl::lv_obj_create(parent) };
            let handle = state.insert(object, Kind::IndexedCanvas, Some(a))?;
            if let Err(error) = state.install_canvas(handle, canvas) {
                unsafe {
                    lvgl::lv_obj_delete(object);
                }
                return Err(error);
            }
            memory.put::<u32>(call.result, handle as u32);
        }
        Function::IndexedCanvasSetPixels => {
            let object = state.object(a, Some(Kind::IndexedCanvas))?;
            let colors = call.arguments[4];
            if colors == 0 || colors > 256 {
                return Err(Error::InvalidValue);
            }
            let pixels = memory.bytes(b, c)?;
            let palette = memory.values::<u32>(call.arguments[3], colors)?;
            state.canvas_mut(a).upload(pixels, palette)?;
            unsafe {
                lvgl::lv_obj_invalidate(object);
            }
        }
        Function::TextareaGetText => {
            let output = SizedOutput::new(memory, b, c, call.arguments[3])?;
            let object = state.object(a, Some(Kind::Textarea))?;
            let text = unsafe { CStr::from_ptr(lvgl::lv_textarea_get_text(object)) };
            output.string(memory, text.to_bytes())?;
        }
        Function::KeyboardSetTextarea => {
            let keyboard = state.object(a, Some(Kind::Keyboard))?;
            let textarea = if b == 0 {
                core::ptr::null_mut()
            } else {
                state.object(b, Some(Kind::Textarea))?
            };
            // SAFETY: the session holds the lock and both handles resolved to
            // live objects of this process.
            unsafe {
                super::keyboard::set_textarea(keyboard, textarea);
            }
        }
        Function::Percentage => {
            let percentage = signed_word(a, memory.word_bits())?;
            if !(-MAX_PERCENTAGE..=MAX_PERCENTAGE).contains(&percentage) {
                return Err(Error::InvalidValue);
            }
            memory.put::<i32>(call.result, unsafe { lvgl::lv_pct(percentage) });
        }
        Function::ButtonmatrixSetMap => {
            state.set_map(a, memory, b)?;
        }
        Function::ObjectSetFlexFlow => {
            let pointer = state.object(a, None)?;
            if !matches!(b, 0 | 1 | 4 | 5 | 8 | 9 | 12 | 13) {
                return Err(Error::InvalidValue);
            }
            unsafe { lvgl::lv_obj_set_flex_flow(pointer, b as _) };
        }
        _ => return Err(Error::Unsupported),
    }
    Ok(())
}
