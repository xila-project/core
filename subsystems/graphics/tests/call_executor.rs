//! The graphics call executor, driven without any VM: calls go in by catalog
//! ID, memory comes through a transport, and the process's handles, events and
//! cleanup behave the same whichever transport is in front.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::{
    ffi::CStr,
    task::{Context, Poll},
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{
    Manager,
    call::{
        Call, EVENT_CLOSE_REQUESTED, Error, EventCode, Function, LinearMemory, State, Transport,
        Word, execute, execute_locked, prepare,
    },
    lvgl,
};
use shared::AnyByLayout;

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
                .map(|resolution| *resolution = Point::new(320, 240)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// Native-style memory: addresses are host pointers, trusted as they are.
struct HostMemory;
impl Transport for HostMemory {
    fn word_bits(&self) -> u32 {
        usize::BITS
    }
    fn bytes(&self, address: Word, length: usize) -> Result<&[u8], Error> {
        // SAFETY: the test passes addresses of live buffers of this length.
        Ok(unsafe { core::slice::from_raw_parts(address as *const u8, length) })
    }
    fn bytes_mut(&mut self, address: Word, length: usize) -> Result<&mut [u8], Error> {
        // SAFETY: as above, and the buffer is not otherwise borrowed.
        Ok(unsafe { core::slice::from_raw_parts_mut(address as *mut u8, length) })
    }
    fn c_string(&self, address: Word, limit: usize) -> Result<&CStr, Error> {
        if address == 0 {
            return Err(Error::InvalidMemory);
        }
        // A bounded scan, as `strnlen` does: never read past the limit.
        let start = address as *const u8;
        for length in 0..limit {
            // SAFETY: the test passes NUL-terminated strings, and the scan
            // stops at the first NUL.
            if unsafe { *start.add(length) } == 0 {
                // SAFETY: the bytes up to and including this NUL hold no other NUL.
                return Ok(unsafe {
                    CStr::from_bytes_with_nul_unchecked(core::slice::from_raw_parts(
                        start,
                        length + 1,
                    ))
                });
            }
        }
        Err(Error::ResourceLimit)
    }
}

const RESULT: Word = 8;

fn call(
    state: &mut State,
    transport: &mut dyn Transport,
    function: Function,
    arguments: &[Word],
    result: Word,
) -> Result<(), Error> {
    let mut words = [0; 7];
    words[..arguments.len()].copy_from_slice(arguments);
    execute(
        state,
        transport,
        &Call {
            function: function.id(),
            arguments: words,
            count: arguments.len() as u32,
            result,
        },
    )
}

/// Run a call on a 32-bit linear memory and return its word result.
fn word(
    state: &mut State,
    memory: &mut LinearMemory<'_>,
    function: Function,
    args: &[Word],
) -> Word {
    call(state, memory, function, args, RESULT).unwrap();
    let bytes = memory.bytes(RESULT, 4).unwrap();
    u32::from_le_bytes(bytes.try_into().unwrap()) as Word
}

fn i32_result(memory: &LinearMemory<'_>) -> i32 {
    i32::from_le_bytes(memory.bytes(RESULT, 4).unwrap().try_into().unwrap())
}

fn u32_at(memory: &LinearMemory<'_>, address: Word) -> u32 {
    u32::from_le_bytes(memory.bytes(address, 4).unwrap().try_into().unwrap())
}

fn child_count(manager: &Manager, object: *mut lvgl::lv_obj_t) -> u32 {
    manager
        .lock_function_sync(|| Ok(unsafe { lvgl::lv_obj_get_child_count(object) }))
        .unwrap()
}

#[test]
fn executor_runs_calls_for_independent_processes() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
    )));
    graphics::set_ffi_manager(manager);

    foreign_free_observer_fails_initialization(manager);
    call_table_keeps_catalog_ids();
    dispatch_rejects_malformed_calls(manager);
    handles_belong_to_one_process(manager);
    window_title_uses_a_live_descendant_label(manager);
    generated_adapters_and_kinds(manager);
    theme_error_and_text_role_validate_handles_and_roles(manager);
    every_declared_call_reaches_a_handler(manager);
    pointer_arguments_follow_the_transport(manager);
    events_come_from_the_process_window(manager);
    window_wait_event_wakes_on_new_events(manager);
    window_destructor_wakes_registered_waiter(manager);
    a_process_that_exits_leaves_nothing(manager);
    only_containers_take_children(manager);
    deleted_active_tile_is_not_read(manager);
    keyboard_detaches_from_deleted_textarea(manager);
    keyboard_updates_textarea_delete_callbacks(manager);
    system_keyboard_enable_is_idempotent(manager);
    file_picker_rejects_the_browse_mode(manager);
    formatted_text_is_a_terminated_string(manager);
    guest_text_must_be_utf8(manager);
    button_maps_charge_replacement_and_refund_on_delete(manager);
    button_maps_have_an_exact_limit_for_each_process(manager);
    line_points_validate_both_coordinates_before_replacement(manager);
    percentages_use_one_encoding_in_every_word_width(manager);
    a_caller_with_the_lock_runs_a_prepared_call(manager);
    grid_layouts_always_have_tracks(manager);
    indexed_canvas_is_drawn(manager);
}

fn foreign_free_observer_fails_initialization(manager: &'static Manager) {
    fn foreign_observer(_: lvgl_rust::Freed) {}

    // Another component owns the free observer and this crate never installed
    // it: initialization must fail instead of leaving the side tables to an
    // observer that never runs the crate's `freed`.
    manager
        .with_lvgl_sync(|access| Ok(access.set_free_observer(foreign_observer)))
        .unwrap()
        .unwrap();
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    assert_eq!(
        call(&mut state, &mut memory, Function::WindowCreate, &[], RESULT),
        Err(Error::NativeFailure)
    );
    assert_eq!(State::registered_state_count(manager), 0);
    // Leave the observer slot empty for the other checks.
    assert!(
        manager
            .with_lvgl_sync(|access| Ok(access.take_free_observer()))
            .unwrap()
            .is_some()
    );
}

fn button_maps_charge_replacement_and_refund_on_delete(manager: &'static Manager) {
    const TABLE: Word = 16;
    const TEXT: Word = 128;
    const EMPTY_MAP: Word = 64;
    let mut bytes = [0; 1152];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory.bytes_mut(TEXT, 1022).unwrap().fill(b'a');
    for offset in 0..8 {
        memory
            .bytes_mut(TABLE + offset * 4, 4)
            .unwrap()
            .copy_from_slice(&(TEXT as u32).to_le_bytes());
    }

    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let first = word(
        &mut state,
        &mut memory,
        Function::ButtonmatrixCreate,
        &[window],
    );
    let second = word(
        &mut state,
        &mut memory,
        Function::ButtonmatrixCreate,
        &[window],
    );
    let set = |state: &mut State, memory: &mut LinearMemory<'_>, matrix, table| {
        call(
            state,
            memory,
            Function::ButtonmatrixSetMap,
            &[matrix, table],
            RESULT,
        )
    };

    set(&mut state, &mut memory, first, TABLE).unwrap();
    // Two maps fit by text length alone. Their native pointer arrays exceed the limit.
    assert_eq!(
        set(&mut state, &mut memory, second, TABLE),
        Err(Error::ResourceLimit)
    );
    assert_eq!(
        set(&mut state, &mut memory, first, TABLE),
        Err(Error::ResourceLimit)
    );
    set(&mut state, &mut memory, first, EMPTY_MAP).unwrap();
    set(&mut state, &mut memory, second, TABLE).unwrap();
    assert_eq!(
        set(&mut state, &mut memory, first, TABLE),
        Err(Error::ResourceLimit)
    );
    word(&mut state, &mut memory, Function::ObjectDelete, &[second]);
    set(&mut state, &mut memory, first, TABLE).unwrap();
}

fn button_maps_have_an_exact_limit_for_each_process(manager: &'static Manager) {
    const FULL: Word = 16;
    const ONE_BYTE_MORE: Word = 64;
    const EMPTY_MAP: Word = 112;
    const TEXT: Word = 128;
    // A map of `STRINGS` strings holds `STRINGS + 1` native pointers, the strings and a
    // final NUL. These strings give a map of exactly half of the 16 KiB limit.
    const STRINGS: usize = 8;
    const HALF: usize = 8 * 1024;
    const LIMIT: usize = 2 * HALF;
    let text_bytes = HALF - (STRINGS + 1) * size_of::<usize>() - 1;

    let mut bytes = [0; 1152];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory.bytes_mut(TEXT, 1022).unwrap().fill(b'a');
    for index in 0..STRINGS {
        // Each string is a tail of the same text. Its length includes the NUL.
        let length = text_bytes / STRINGS + usize::from(index < text_bytes % STRINGS);
        for (table, length) in [
            (FULL, length),
            (ONE_BYTE_MORE, length + usize::from(index == 0)),
        ] {
            let address = (TEXT + 1022 - (length - 1)) as u32;
            memory
                .bytes_mut(table + (index * 4) as Word, 4)
                .unwrap()
                .copy_from_slice(&address.to_le_bytes());
        }
    }

    let matrices = |state: &mut State, memory: &mut LinearMemory<'_>| {
        let window = word(state, memory, Function::WindowCreate, &[]);
        let parent = word(state, memory, Function::ObjectCreate, &[window]);
        let matrices = [window, parent, parent]
            .map(|parent| word(state, memory, Function::ButtonmatrixCreate, &[parent]));
        (parent, matrices)
    };
    let set = |state: &mut State, memory: &mut LinearMemory<'_>, matrix, table| {
        call(
            state,
            memory,
            Function::ButtonmatrixSetMap,
            &[matrix, table],
            RESULT,
        )
    };

    let mut state = State::new(Some(manager));
    let (parent, [first, second, third]) = matrices(&mut state, &mut memory);
    set(&mut state, &mut memory, first, FULL).unwrap();
    assert_eq!(state.button_map_bytes(), HALF);
    assert_eq!(
        set(&mut state, &mut memory, second, ONE_BYTE_MORE),
        Err(Error::ResourceLimit)
    );
    set(&mut state, &mut memory, second, FULL).unwrap();
    assert_eq!(state.button_map_bytes(), LIMIT);
    assert_eq!(
        set(&mut state, &mut memory, third, EMPTY_MAP),
        Err(Error::ResourceLimit)
    );

    // Another process has its own limit.
    let mut other = State::new(Some(manager));
    let (_, [other_first, other_second, _]) = matrices(&mut other, &mut memory);
    set(&mut other, &mut memory, other_first, FULL).unwrap();
    set(&mut other, &mut memory, other_second, FULL).unwrap();
    assert_eq!(other.button_map_bytes(), LIMIT);
    assert_eq!(state.button_map_bytes(), LIMIT);

    // The deletion of a parent refunds the maps of its children.
    word(&mut state, &mut memory, Function::ObjectDelete, &[parent]);
    assert_eq!(state.button_map_bytes(), HALF);
}

fn line_points_validate_both_coordinates_before_replacement(manager: &'static Manager) {
    const POINTS: Word = 16;
    let max = lvgl::LV_COORD_MAX as i32;
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let line = word(&mut state, &mut memory, Function::LineCreate, &[window]);
    let set = |state: &mut State, memory: &mut LinearMemory<'_>, coordinates: [i32; 4]| {
        for (index, coordinate) in coordinates.into_iter().enumerate() {
            memory
                .bytes_mut(POINTS + index * 4, 4)
                .unwrap()
                .copy_from_slice(&coordinate.to_le_bytes());
        }
        call(
            state,
            memory,
            Function::LineSetPoints,
            &[line, POINTS, 2],
            RESULT,
        )
    };

    set(&mut state, &mut memory, [-max, 12, max, 12]).unwrap();
    // A handle that is not a line is reported before a point that is out of range.
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::LineSetPoints,
            &[window, POINTS, 2],
            RESULT,
        ),
        Err(Error::InvalidHandle)
    );
    memory
        .bytes_mut(POINTS, 4)
        .unwrap()
        .copy_from_slice(&i32::MAX.to_le_bytes());
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::LineSetPoints,
            &[window, POINTS, 2],
            RESULT,
        ),
        Err(Error::InvalidHandle)
    );

    for invalid in [max + 1, -max - 1, i32::MIN, i32::MAX, unsafe {
        lvgl::lv_pct(50)
    }] {
        assert_eq!(
            set(&mut state, &mut memory, [0, 0, invalid, 12]),
            Err(Error::InvalidValue)
        );
        assert_eq!(
            set(&mut state, &mut memory, [0, 0, 12, invalid]),
            Err(Error::InvalidValue)
        );
    }

    let window = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;
    manager
        .lock_function_sync(|| {
            // SAFETY: this test owns the window and holds the graphics lock.
            unsafe {
                let line = lvgl::lv_obj_get_child(window, 0);
                let points = lvgl::lv_line_get_points(line);
                assert_eq!((*points).x, -max);
                assert_eq!((*points.add(1)).x, max);
                // Give the line a small explicit size and apply an offset and vertical inversion.
                lvgl::lv_obj_set_size(line, 32, 32);
                lvgl::lv_obj_set_pos(line, 4, 6);
                lvgl::lv_line_set_y_invert(line, true);
                lvgl::lv_obj_set_style_line_width(line, 1, 0);
                let format = lvgl::lv_color_format_t_LV_COLOR_FORMAT_XRGB8888;
                let buffer = lvgl::lv_snapshot_create_draw_buf(window, format);
                assert!(!buffer.is_null());
                assert_eq!(
                    lvgl::lv_snapshot_take_to_draw_buf(window, format, buffer),
                    lvgl::lv_result_t_LV_RESULT_OK,
                );
                lvgl::lv_draw_buf_destroy(buffer);
            }
            Ok(())
        })
        .unwrap();
}

/// A caller on a cooperative executor checks the call, takes the lock itself,
/// then runs the call.
fn a_caller_with_the_lock_runs_a_prepared_call(manager: &'static Manager) {
    let mut bytes = [0; 16];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut arguments = [0; 7];
    arguments[0] = 50;
    let call = Call {
        function: Function::Percentage.id(),
        arguments,
        count: 1,
        result: RESULT,
    };
    let prepared = prepare(&mut memory, &call).unwrap().unwrap();
    assert_eq!(prepared.function(), Function::Percentage);

    let mut guard = manager.synchronous_lock();
    assert_eq!(
        execute_locked(&mut guard, &mut State::new(None), &mut memory, prepared),
        Err(Error::Unavailable)
    );
    assert_eq!(i32_result(&memory), 0);
    let mut state = State::new(Some(manager));
    execute_locked(&mut guard, &mut state, &mut memory, prepared).unwrap();
    drop(guard);
    assert_eq!(i32_result(&memory), unsafe { lvgl::lv_pct(50) });
}

/// The percentage call gives the same result for the same signed value in every word width.
fn percentages_use_one_encoding_in_every_word_width(manager: &'static Manager) {
    let maximum = 268_435_455;
    let valid = [0, 1, 50, 100, 1000, maximum, -1, -100, -1000, -maximum];
    let invalid = [maximum + 1, -maximum - 1, i32::MAX, i32::MIN];
    let mut state = State::new(Some(manager));
    let mut bytes = [0; 16];
    for bits in [32, usize::BITS] {
        let mut memory = LinearMemory::new(&mut bytes, bits);
        // A 32-bit caller passes the word zero-extended, a 64-bit caller sign-extended.
        let encode = |value: i32| -> Word {
            if bits == 32 {
                value as u32 as Word
            } else {
                value as isize as Word
            }
        };
        for value in valid {
            memory.bytes_mut(RESULT, 4).unwrap().fill(0);
            call(
                &mut state,
                &mut memory,
                Function::Percentage,
                &[encode(value)],
                RESULT,
            )
            .unwrap();
            assert_eq!(i32_result(&memory), unsafe { lvgl::lv_pct(value) });
        }
        for value in invalid {
            memory.bytes_mut(RESULT, 4).unwrap().fill(0xa5);
            assert_eq!(
                call(
                    &mut state,
                    &mut memory,
                    Function::Percentage,
                    &[encode(value)],
                    RESULT,
                ),
                Err(Error::InvalidValue)
            );
            assert_eq!(memory.bytes(RESULT, 4).unwrap(), &[0xa5; 4]);
        }
    }
    // A 64-bit caller cannot pass another encoding of a valid value.
    #[cfg(target_pointer_width = "64")]
    {
        let mut memory = LinearMemory::new(&mut bytes, 64);
        for value in valid {
            let unextended = value as u32 as Word;
            let high = (1 << 32) | (value as u32 as Word);
            for argument in [unextended, high] {
                if argument == value as isize as Word {
                    continue;
                }
                memory.bytes_mut(RESULT, 4).unwrap().fill(0xa5);
                assert_eq!(
                    call(
                        &mut state,
                        &mut memory,
                        Function::Percentage,
                        &[argument],
                        RESULT,
                    ),
                    Err(Error::InvalidValue),
                    "{argument:#x}"
                );
                assert_eq!(memory.bytes(RESULT, 4).unwrap(), &[0xa5; 4]);
            }
        }
    }
}

/// Mode 3 is the browse mode of the native file manager: guests can only open the picker modes.
fn file_picker_rejects_the_browse_mode(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory.bytes_mut(16, 2).unwrap().copy_from_slice(b"/\0");
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::FilePickerCreate,
            &[window, 3, 16],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
}

/// LVGL formats spinbox digits into an uninitialized stack array and reads it
/// back as a string. `lv_snprintf` must write a terminated string, or LVGL
/// reads stack bytes into the label text and past its heap buffer.
fn formatted_text_is_a_terminated_string(manager: &'static Manager) {
    let screen = manager
        .with_lvgl_sync(|access| manager.get_current_screen(access))
        .unwrap();
    let text = manager
        .lock_function_sync(|| unsafe {
            let spinbox = lvgl::lv_spinbox_create(screen);
            let text = CStr::from_ptr(lvgl::lv_textarea_get_text(spinbox)).to_owned();
            lvgl::lv_obj_delete(spinbox);
            Ok(text)
        })
        .unwrap();
    // Checked first: this is the text that the original overread built.
    assert_eq!(text.as_c_str(), c"+00000");

    let mut buffer = [0x55 as core::ffi::c_char; 16];
    let written =
        unsafe { lvgl::lv_snprintf(buffer.as_mut_ptr(), buffer.len(), c"%d".as_ptr(), 5) };
    assert_eq!(written, 1);
    assert_eq!(unsafe { CStr::from_ptr(buffer.as_ptr()) }, c"5");
}

/// Widgets that keep internal parts find them by child index or treat every
/// child as one of their parts. A guest child under such a widget makes LVGL
/// read a wrong object, so only plain containers and the arc take children.
fn only_containers_take_children(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory.bytes_mut(16, 2).unwrap().copy_from_slice(b"A\0");
    // The sequence of xila-project/core#993: a roller under a roller and an
    // arc under a roller. Dropping the state deleted the window, and LVGL
    // read the arc as the label of the roller.
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let roller = word(&mut state, &mut memory, Function::RollerCreate, &[window]);
    word(&mut state, &mut memory, Function::RollerCreate, &[window]);
    let arc = call(
        &mut state,
        &mut memory,
        Function::ArcCreate,
        &[roller],
        RESULT,
    );
    let other = word(&mut state, &mut memory, Function::RollerCreate, &[window]);
    word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    let nested = call(
        &mut state,
        &mut memory,
        Function::RollerCreate,
        &[other],
        RESULT,
    );
    drop(state);
    assert_eq!(arc, Err(Error::InvalidHandle));
    assert_eq!(nested, Err(Error::InvalidHandle));

    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let create = |state: &mut State, memory: &mut LinearMemory<'_>, function, parent| {
        let arguments: &[Word] = match function {
            Function::BadgeCreate => &[parent, 16, 0],
            Function::IndexedCanvasCreate => &[parent, 4, 4],
            Function::FilePickerCreate => &[parent, 0, 16],
            _ => &[parent],
        };
        call(state, memory, function, arguments, RESULT).map(|()| u32_at(memory, RESULT) as Word)
    };
    let constructors = [
        Function::ObjectCreate,
        Function::CardCreate,
        Function::ButtonCreate,
        Function::LabelCreate,
        Function::BadgeCreate,
        Function::CheckboxCreate,
        Function::ButtonmatrixCreate,
        Function::KeyboardCreate,
        Function::ArcCreate,
        Function::BarCreate,
        Function::SliderCreate,
        Function::SwitchCreate,
        Function::SpinnerCreate,
        Function::LedCreate,
        Function::LineCreate,
        Function::DropdownCreate,
        Function::RollerCreate,
        Function::TextareaCreate,
        Function::SpinboxCreate,
        Function::ChartCreate,
        Function::CalendarCreate,
        Function::TabviewCreate,
        Function::TileviewCreate,
        Function::ListCreate,
        Function::IndexedCanvasCreate,
    ];
    let mut parents = Vec::new();
    for function in constructors {
        let parent = create(&mut state, &mut memory, function, window).unwrap();
        parents.push((function, parent));
    }
    let find = |wanted| parents.iter().find(|(f, _)| *f == wanted).unwrap().1;
    let tabview = find(Function::TabviewCreate);
    let tileview = find(Function::TileviewCreate);
    let list = find(Function::ListCreate);
    let tab = word(
        &mut state,
        &mut memory,
        Function::TabviewAddTab,
        &[tabview, 16],
    );
    let tile = word(
        &mut state,
        &mut memory,
        Function::TileviewAddTile,
        &[tileview, 0, 0, 0],
    );
    let list_text = word(&mut state, &mut memory, Function::ListAddText, &[list, 16]);
    let list_button = word(
        &mut state,
        &mut memory,
        Function::ListAddTextButton,
        &[list, 16],
    );
    let containers = [
        window,
        find(Function::ObjectCreate),
        find(Function::CardCreate),
        find(Function::ButtonCreate),
        find(Function::ArcCreate),
        list,
        tab,
        tile,
    ];
    let mut others: Vec<Word> = parents
        .iter()
        .map(|(_, parent)| *parent)
        .filter(|parent| !containers.contains(parent))
        .collect();
    others.extend([list_text, list_button]);
    let children = [
        Function::ObjectCreate,
        Function::LabelCreate,
        Function::ArcCreate,
        Function::RollerCreate,
        Function::CardCreate,
        Function::BadgeCreate,
        Function::IndexedCanvasCreate,
        Function::FilePickerCreate,
    ];
    for parent in others {
        let count = state.handle_count();
        for function in children {
            assert_eq!(
                create(&mut state, &mut memory, function, parent),
                Err(Error::InvalidHandle),
                "{function:?} under handle {parent}"
            );
        }
        assert_eq!(state.handle_count(), count);
    }
    // The file picker needs a virtual file system, which this test has not.
    for parent in containers {
        for function in children
            .into_iter()
            .filter(|function| *function != Function::FilePickerCreate)
        {
            create(&mut state, &mut memory, function, parent)
                .unwrap_or_else(|error| panic!("{function:?} under handle {parent}: {error:?}"));
        }
    }
    drop(state);
}

/// The tileview keeps the address of its active tile after the tile is
/// deleted. Reading the active tile must not read the freed object.
fn deleted_active_tile_is_not_read(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let view = word(&mut state, &mut memory, Function::TileviewCreate, &[window]);
    let tile = word(
        &mut state,
        &mut memory,
        Function::TileviewAddTile,
        &[view, 0, 0, 0],
    );
    call(
        &mut state,
        &mut memory,
        Function::TileviewSetTile,
        &[view, tile, 0],
        RESULT,
    )
    .unwrap();
    assert_eq!(
        word(
            &mut state,
            &mut memory,
            Function::TileviewGetTileActive,
            &[view]
        ),
        tile
    );
    call(
        &mut state,
        &mut memory,
        Function::ObjectDelete,
        &[tile],
        RESULT,
    )
    .unwrap();
    assert_eq!(
        word(
            &mut state,
            &mut memory,
            Function::TileviewGetTileActive,
            &[view]
        ),
        0
    );
}

fn keyboard_detaches_from_deleted_textarea(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let mut run = |function, arguments: &[Word]| word(&mut state, &mut memory, function, arguments);
    let window = run(Function::WindowCreate, &[]);
    let keyboard = run(Function::KeyboardCreate, &[window]);
    let first = run(Function::TextareaCreate, &[window]);
    let second = run(Function::TextareaCreate, &[window]);
    run(Function::KeyboardSetTextarea, &[keyboard, first]);
    run(Function::ObjectDelete, &[first]);
    run(Function::KeyboardSetTextarea, &[keyboard, second]);

    let parent = run(Function::ObjectCreate, &[window]);
    let nested = run(Function::TextareaCreate, &[parent]);
    run(Function::KeyboardSetTextarea, &[keyboard, nested]);
    let window_pointer = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;
    let press_key = |expected| {
        manager
            .lock_function_sync(|| {
                unsafe {
                    let keyboard = lvgl::lv_obj_get_child(window_pointer, 0);
                    // Select the letter q and send the event that activates it.
                    lvgl::lv_buttonmatrix_set_selected_button(keyboard, 1);
                    assert_eq!(
                        CStr::from_ptr(lvgl::lv_keyboard_get_button_text(keyboard, 1)),
                        c"q"
                    );
                    lvgl::lv_obj_send_event(
                        keyboard,
                        lvgl::lv_event_code_t_LV_EVENT_VALUE_CHANGED,
                        core::ptr::null_mut(),
                    );
                    assert_eq!(lvgl::lv_keyboard_get_textarea(keyboard), expected);
                }
                Ok(())
            })
            .unwrap();
    };

    let nested_pointer = manager
        .lock_function_sync(|| {
            Ok(unsafe { lvgl::lv_obj_get_child(lvgl::lv_obj_get_child(window_pointer, 2), 0) })
        })
        .unwrap();
    press_key(nested_pointer);
    assert_eq!(run(Function::TextareaGetText, &[nested, 32, 2, RESULT]), 2);
    run(Function::ObjectDelete, &[parent]);
    press_key(core::ptr::null_mut());
}

fn keyboard_updates_textarea_delete_callbacks(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let mut run = |function, arguments: &[Word]| word(&mut state, &mut memory, function, arguments);
    let window = run(Function::WindowCreate, &[]);
    let textarea = run(Function::TextareaCreate, &[window]);
    let first = run(Function::KeyboardCreate, &[window]);
    let second = run(Function::KeyboardCreate, &[window]);
    let third = run(Function::KeyboardCreate, &[window]);
    let window_pointer = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;
    let callback_count = || {
        manager
            .lock_function_sync(|| {
                Ok(unsafe {
                    lvgl::lv_obj_get_event_count(lvgl::lv_obj_get_child(window_pointer, 0))
                })
            })
            .unwrap()
    };

    let initial_count = callback_count();
    run(Function::KeyboardSetTextarea, &[first, textarea]);
    run(Function::KeyboardSetTextarea, &[first, textarea]);
    assert_eq!(callback_count(), initial_count + 1);
    run(Function::KeyboardSetTextarea, &[first, 0]);
    run(Function::KeyboardSetTextarea, &[second, textarea]);
    assert_eq!(callback_count(), initial_count + 1);

    run(Function::KeyboardSetTextarea, &[third, textarea]);
    run(Function::KeyboardSetTextarea, &[first, textarea]);
    run(Function::ObjectDelete, &[first]);
    assert_eq!(callback_count(), initial_count + 2);
    run(Function::ObjectDelete, &[textarea]);
    manager
        .lock_function_sync(|| {
            for index in 0..2 {
                unsafe {
                    let keyboard = lvgl::lv_obj_get_child(window_pointer, index);
                    assert!(lvgl::lv_keyboard_get_textarea(keyboard).is_null());
                }
            }
            Ok(())
        })
        .unwrap();
}

/// LVGL walks text as UTF-8 and steps over the NUL that follows a truncated
/// sequence, so every call that passes guest text to LVGL rejects the bytes
/// `e2 00` instead of letting LVGL read past the copied buffer.
fn guest_text_must_be_utf8(manager: &'static Manager) {
    const TEXT: Word = 32;
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory
        .bytes_mut(TEXT, 2)
        .unwrap()
        .copy_from_slice(&[0xe2, 0x00]);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let textarea = word(&mut state, &mut memory, Function::TextareaCreate, &[window]);
    let tabview = word(&mut state, &mut memory, Function::TabviewCreate, &[window]);
    let dropdown = word(&mut state, &mut memory, Function::DropdownCreate, &[window]);
    for (function, object) in [
        (Function::TextareaSetText, textarea),
        (Function::TabviewAddTab, tabview),
        (Function::DropdownSetOptions, dropdown),
    ] {
        assert_eq!(
            call(&mut state, &mut memory, function, &[object, TEXT], RESULT),
            Err(Error::InvalidValue),
            "{function:?} accepted text that is not valid UTF-8"
        );
    }
}

fn window_title_uses_a_live_descendant_label(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    memory
        .bytes_mut(16, 7)
        .unwrap()
        .copy_from_slice(b"Notes\0\0");
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let identifier = manager
        .with_lvgl_sync(|lvgl| {
            let index = manager.get_window_count(lvgl)? - 1;
            manager.get_window_identifier(lvgl, index)
        })
        .unwrap();
    let other = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let other_label = word(&mut state, &mut memory, Function::LabelCreate, &[other]);
    let label = word(&mut state, &mut memory, Function::LabelCreate, &[window]);
    let title = || {
        manager
            .with_lvgl_sync(|lvgl| manager.get_window_caption(lvgl, identifier))
            .unwrap()
            .1
    };
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::WindowSetCaption,
            &[window, 16, other_label],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    call(
        &mut state,
        &mut memory,
        Function::LabelSetText,
        &[label, 16],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::WindowSetCaption,
        &[window, 16, label],
        RESULT,
    )
    .unwrap();
    assert_eq!(title(), "Notes");
    call(
        &mut state,
        &mut memory,
        Function::ObjectDelete,
        &[label],
        RESULT,
    )
    .unwrap();
    let replacement = word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    assert_ne!(replacement, label);
    assert!(title().is_empty());
}

fn system_keyboard_enable_is_idempotent(manager: &Manager) {
    let screen = manager
        .with_lvgl_sync(|access| manager.get_current_screen(access))
        .unwrap();
    let observer_count = || {
        manager
            .lock_function_sync(|| {
                Ok(unsafe { lvgl::lv_display_get_event_count(lvgl::lv_obj_get_display(screen)) })
            })
            .unwrap()
    };
    let before = observer_count();
    task::block_on(manager.enable_on_screen_keyboard());
    assert_eq!(observer_count(), before + 1);
    task::block_on(manager.enable_on_screen_keyboard());
    assert_eq!(observer_count(), before + 1);
}

fn call_table_keeps_catalog_ids() {
    // Published identifiers remain stable across minor versions.
    assert_eq!(Function::ButtonCreate.id(), 28);
    assert_eq!(Function::LabelCreate.id(), 160);
    assert_eq!(Function::ObjectCreate.id(), 248);
    assert_eq!(Function::FilePickerCreate.id(), 0xf02d);
    assert_eq!(Function::WindowPopEvent.id(), 0xf033);
    assert_eq!(Function::BarCreate.id(), 0xf00f);
    for function in [
        Function::WindowCreate,
        Function::ObjectSetPos,
        Function::DropdownGetSelectedString,
        Function::ChartSetValues,
    ] {
        assert_eq!(Function::from_id(function.id()), Some(function));
    }
    assert_eq!(Function::from_id(u32::MAX), None);
    assert_eq!(Function::from_id(0xf0ff), None);
    assert_eq!(graphics::call::MAX_ARGUMENTS, 7);
    // The contract's close request lives beside LVGL's own events.
    assert_eq!(EVENT_CLOSE_REQUESTED, EventCode::Last as u32 + 3);
}

/// A call declared without an arm in the handwritten match would answer
/// `Unsupported` at runtime. Every declared ID runs here with zeroed words:
/// a bad handle or value is fine, `Unsupported` is not.
fn every_declared_call_reaches_a_handler(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let mut declared = 0;
    for id in 0..=u16::MAX {
        let Some(function) = Function::from_id(u32::from(id)) else {
            continue;
        };
        declared += 1;
        // The argument count is the first one the call table accepts.
        let mut arguments = [0; 7];
        if function == Function::WindowPopEvent {
            arguments[1] = 1;
        }
        let result = (0..=graphics::call::MAX_ARGUMENTS)
            .map(|count| {
                call(
                    &mut state,
                    &mut memory,
                    function,
                    &arguments[..count],
                    RESULT,
                )
            })
            .find(|result| *result != Err(Error::InvalidArgumentsCount))
            .expect("every call has an argument count");
        assert_ne!(
            result,
            Err(Error::Unsupported),
            "{function:?} has no handler"
        );
    }
    assert!(declared > 100, "only {declared} calls are declared");
}

fn dispatch_rejects_malformed_calls(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let unknown = Call {
        function: 0x7fff,
        arguments: [0; 7],
        count: 0,
        result: RESULT,
    };
    assert_eq!(
        execute(&mut state, &mut memory, &unknown),
        Err(Error::Unsupported)
    );
    assert_eq!(
        call(&mut state, &mut memory, Function::LabelCreate, &[], RESULT),
        Err(Error::InvalidArgumentsCount)
    );
    // A result that cannot be written stops the call before it has an effect.
    assert_eq!(
        call(&mut state, &mut memory, Function::WindowCreate, &[], 62),
        Err(Error::InvalidMemory)
    );
    assert_eq!(state.handle_count(), 0);
    assert_eq!(
        call(&mut state, &mut memory, Function::WindowCreate, &[], 0),
        Err(Error::InvalidMemory)
    );
    // Without a manager there is nothing to run on.
    let mut detached = State::new(None);
    assert_eq!(
        call(
            &mut detached,
            &mut memory,
            Function::WindowCreate,
            &[],
            RESULT
        ),
        Err(Error::Unavailable)
    );
}

fn handles_belong_to_one_process(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut first = State::new(Some(manager));
    let mut second = State::new(Some(manager));
    let window = word(&mut first, &mut memory, Function::WindowCreate, &[]);
    let label = word(&mut first, &mut memory, Function::LabelCreate, &[window]);
    assert_eq!(first.handle_count(), 2);
    assert_eq!(second.handle_count(), 0);
    // Another process cannot name them, and a stale or invented handle fails
    // the same way.
    for handle in [window, label, 0, 0xdead_beef] {
        assert_eq!(
            call(
                &mut second,
                &mut memory,
                Function::ObjectGetX,
                &[handle],
                RESULT
            ),
            Err(Error::InvalidHandle)
        );
    }
    // A handle names one kind of object: a label is not a window.
    assert_eq!(
        call(
            &mut first,
            &mut memory,
            Function::WindowSetIcon,
            &[label, 0, 0],
            RESULT
        ),
        Err(Error::InvalidHandle)
    );
    assert_eq!(
        call(
            &mut first,
            &mut memory,
            Function::ChartSetType,
            &[label, 0],
            RESULT
        ),
        Err(Error::InvalidHandle)
    );
    call(
        &mut first,
        &mut memory,
        Function::ObjectDelete,
        &[label],
        RESULT,
    )
    .unwrap();
    assert_eq!(first.handle_count(), 1);
    assert_eq!(
        call(
            &mut first,
            &mut memory,
            Function::ObjectGetX,
            &[label],
            RESULT
        ),
        Err(Error::InvalidHandle)
    );
    drop(first);
    drop(second);
    assert_eq!(
        manager
            .with_lvgl_sync(|access| manager.get_window_count(access))
            .unwrap(),
        0
    );
}

fn generated_adapters_and_kinds(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let object = word(&mut state, &mut memory, Function::ObjectCreate, &[window]);
    // Scalar adapters narrow signed words and read back through the result.
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetPos,
        &[object, (-17i32) as u32 as Word, 23],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::ObjectUpdateLayout,
        &[object],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::ObjectGetX,
        &[object],
        RESULT,
    )
    .unwrap();
    assert_eq!(i32_result(&memory), -17);
    // A 64-bit caller sign-extends an i32 in its word.
    let mut wide = [0; 64];
    let mut wide_memory = LinearMemory::new(&mut wide, 64);
    assert_eq!(
        call(
            &mut state,
            &mut wide_memory,
            Function::ObjectSetPos,
            &[object, 1 << 40, 0],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    // Beyond 32 bits nothing is an i32, however it is extended.
    assert_eq!(
        call(
            &mut state,
            &mut wide_memory,
            Function::ObjectSetPos,
            &[object, 0x1_ffff_ffff, 0],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    call(
        &mut state,
        &mut wide_memory,
        Function::ObjectSetPos,
        &[object, (-5isize) as Word, 0],
        RESULT,
    )
    .unwrap();
    // Handles are written as full words for a 64-bit caller.
    call(
        &mut state,
        &mut wide_memory,
        Function::ObjectCreate,
        &[window],
        RESULT,
    )
    .unwrap();
    let handle = u64::from_le_bytes(wide_memory.bytes(RESULT, 8).unwrap().try_into().unwrap());
    assert_ne!(handle, 0);
    assert!(handle <= u64::from(u32::MAX));

    // Generated constructors register the kind that later calls check.
    let button = word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    let label = word(&mut state, &mut memory, Function::LabelCreate, &[window]);
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetThemeVariant,
        &[button, 1],
        RESULT,
    )
    .unwrap();
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::ObjectSetThemeVariant,
            &[label, 1],
            RESULT
        ),
        Err(Error::InvalidHandle)
    );
    // Extension widgets share one range interface.
    let bar = word(&mut state, &mut memory, Function::BarCreate, &[window]);
    call(
        &mut state,
        &mut memory,
        Function::RangeSetRange,
        &[bar, 0, 200],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::RangeSetValue,
        &[bar, 150, 0],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::RangeGetValue,
        &[bar],
        RESULT,
    )
    .unwrap();
    assert_eq!(i32_result(&memory), 150);
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::RangeSetValue,
            &[bar, 201, 0],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::RangeSetRange,
            &[label, 0, 9],
            RESULT
        ),
        Err(Error::InvalidHandle)
    );
    // Each word width accepts only its own form of a negative i32: a 64-bit
    // caller's zero-extended 0xffff_ffff is not -1.
    assert_eq!(
        call(
            &mut state,
            &mut wide_memory,
            Function::ObjectSetPos,
            &[object, 0xffff_ffff, 0],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::ObjectSetPos,
            &[object, (-1isize) as Word, 0],
            RESULT
        ),
        Err(Error::InvalidValue)
    );
    // Generated validation: the object first, then the value, then the kind.
    let mut check = |function: Function, arguments: &[Word]| {
        call(&mut state, &mut memory, function, arguments, RESULT)
    };
    assert_eq!(check(Function::RangeSetMode, &[bar, 2]), Ok(()));
    assert_eq!(
        check(Function::RangeSetMode, &[bar, 3]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::RangeSetMode, &[label, 3]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::RangeSetMode, &[label, 1]),
        Err(Error::InvalidHandle)
    );
    assert_eq!(
        check(Function::ObjectSetRadius, &[object, 1025, 0]),
        Err(Error::InvalidValue)
    );
    assert_eq!(check(Function::ObjectSetRadius, &[object, 8, 0]), Ok(()));
    assert_eq!(
        check(Function::ObjectSetRadius, &[object, 8, 0x7_0000]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::ObjectSetTextColor, &[object, 0x100_0000, 0]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::ObjectSetFont, &[object, 6, 0]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::ObjectSetTextAlign, &[object, 4, 0]),
        Err(Error::InvalidValue)
    );
    assert_eq!(
        check(Function::ChartSetType, &[label, 0]),
        Err(Error::InvalidHandle)
    );
    assert_eq!(
        check(Function::TextareaSetMaxLength, &[label, 1]),
        Err(Error::InvalidHandle)
    );
    call(&mut state, &mut memory, Function::GridFr, &[3], RESULT).unwrap();
    assert_eq!(i32_result(&memory), unsafe { lvgl::lv_grid_fr(3) });
    assert_eq!(
        call(&mut state, &mut memory, Function::GridFr, &[100], RESULT),
        Err(Error::InvalidValue)
    );
}

fn pointer_arguments_follow_the_transport(manager: &'static Manager) {
    // The same textarea calls, once through offsets into a buffer and once
    // through host pointers.
    let mut state = State::new(Some(manager));
    let mut bytes = [0; 128];
    bytes[120..].fill(b'a');
    bytes[32..38].copy_from_slice(b"hello\0");
    bytes[48..50].copy_from_slice(b"*\0");
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let area = word(&mut state, &mut memory, Function::TextareaCreate, &[window]);
    call(
        &mut state,
        &mut memory,
        Function::TextareaSetPasswordMode,
        &[area, 1],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::TextareaGetPasswordMode,
        &[area],
        RESULT,
    )
    .unwrap();
    assert_eq!(i32_result(&memory), 1);
    call(
        &mut state,
        &mut memory,
        Function::TextareaSetPasswordShowTime,
        &[area, 750],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::TextareaSetPasswordBullet,
        &[area, 48],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::TextareaSetText,
        &[area, 32],
        RESULT,
    )
    .unwrap();
    for capacity in 0..=8 {
        memory.bytes_mut(64, 8).unwrap().fill(0xa5);
        let status = call(
            &mut state,
            &mut memory,
            Function::TextareaGetText,
            &[area, 64, capacity, RESULT],
            0,
        );
        assert_eq!(u32_at(&memory, RESULT), 6);
        if capacity < 6 {
            assert_eq!(status, Err(Error::BufferTooSmall));
            assert_eq!(memory.bytes(64, 8).unwrap(), &[0xa5; 8]);
        } else {
            assert_eq!(status, Ok(()));
            assert_eq!(memory.bytes(64, 8).unwrap(), b"hello\0\xa5\xa5");
        }
    }
    for (buffer, capacity, required) in [(122, 7, RESULT), (64, 16, 75), (64, 3, 127)] {
        let before = memory.bytes(1, 127).unwrap().to_vec();
        assert_eq!(
            call(
                &mut state,
                &mut memory,
                Function::TextareaGetText,
                &[area, buffer, capacity, required],
                0
            ),
            Err(Error::InvalidMemory)
        );
        assert_eq!(memory.bytes(1, 127).unwrap(), before);
    }
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::TextareaSetText,
            &[area, 120],
            RESULT
        ),
        Err(Error::InvalidMemory),
        "a string must end inside memory"
    );

    let mut host = HostMemory;
    let text = c"hosted";
    let mut output = [0u8; 16];
    let mut result = 0u32;
    // Results go to host memory too: the executor never assumes where they live.
    call(
        &mut state,
        &mut host,
        Function::TextareaSetText,
        &[area, text.as_ptr() as usize as Word],
        (&raw mut result) as usize as Word,
    )
    .unwrap();
    call(
        &mut state,
        &mut host,
        Function::TextareaGetText,
        &[
            area,
            output.as_mut_ptr() as Word,
            16,
            (&raw mut result) as Word,
        ],
        0,
    )
    .unwrap();
    assert_eq!(result, 7);
    assert_eq!(&output[..7], b"hosted\0");
}

fn events_come_from_the_process_window(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let button = word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    let window_pointer = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;
    let button_pointer = manager
        .lock_function_sync(|| Ok(unsafe { lvgl::lv_obj_get_child(window_pointer, 0) }))
        .unwrap();
    // Drain construction events, then click the button.
    while call(
        &mut state,
        &mut memory,
        Function::WindowPopEvent,
        &[window, 1, 16, 40, RESULT],
        0,
    ) == Ok(())
    {}
    manager
        .lock_function_sync(|| {
            unsafe {
                lvgl::lv_obj_send_event(
                    button_pointer,
                    lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                    core::ptr::null_mut(),
                );
            }
            Ok(())
        })
        .unwrap();
    memory.bytes_mut(16, 40).unwrap().fill(0xa5);
    for (version, capacity, required, expected) in [
        (2, 32, RESULT, Error::Unsupported),
        (1, 32, 46, Error::InvalidMemory),
        (1, 50, RESULT, Error::InvalidMemory),
        (1, 32, 63, Error::InvalidMemory),
        (1, 31, RESULT, Error::BufferTooSmall),
        (1, 0, RESULT, Error::BufferTooSmall),
    ] {
        let previous_count = u32_at(&memory, RESULT);
        assert_eq!(
            call(
                &mut state,
                &mut memory,
                Function::WindowPopEvent,
                &[window, version, 16, capacity, required],
                0
            ),
            Err(expected),
        );
        assert_eq!(memory.bytes(16, 40).unwrap(), &[0xa5; 40]);
        assert_eq!(
            u32_at(&memory, RESULT),
            if expected == Error::BufferTooSmall {
                32
            } else {
                previous_count
            }
        );
    }
    call(
        &mut state,
        &mut memory,
        Function::WindowPopEvent,
        &[window, 1, 16, 40, RESULT],
        0,
    )
    .unwrap();
    assert_eq!(memory.bytes(16, 4).unwrap(), &[32, 0, 1, 1]);
    assert_eq!(u32_at(&memory, 20), EventCode::Clicked as u32);
    assert_eq!(u32_at(&memory, 24) as Word, button);
    assert_eq!(memory.bytes(28, 20).unwrap(), &[0; 20]);
    assert_eq!(memory.bytes(48, 8).unwrap(), &[0xa5; 8]);

    let before = memory.bytes(1, 63).unwrap().to_vec();
    for capacity in [0, 32, 40] {
        assert_eq!(
            call(
                &mut state,
                &mut memory,
                Function::WindowPopEvent,
                &[window, 1, 16, capacity, RESULT],
                0
            ),
            Err(Error::End)
        );
        assert_eq!(memory.bytes(1, 63).unwrap(), before);
    }
}

#[allow(
    clippy::disallowed_types,
    reason = "host-only test uses std::task::Wake with Arc"
)]
fn window_wait_event_wakes_on_new_events(manager: &'static Manager) {
    use portable_atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::task::Wake;

    struct FlagWaker(AtomicBool);
    impl Wake for FlagWaker {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }

    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let button = word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    let window_pointer = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;
    let button_pointer = manager
        .lock_function_sync(|| Ok(unsafe { lvgl::lv_obj_get_child(window_pointer, 0) }))
        .unwrap();

    while call(
        &mut state,
        &mut memory,
        Function::WindowPopEvent,
        &[window, 1, 16, 40, RESULT],
        0,
    ) == Ok(())
    {}

    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::WindowWaitEvent,
            &[window, 0],
            0
        ),
        Err(Error::End)
    );
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::WindowWaitEvent,
            &[button, 0],
            0
        ),
        Err(Error::InvalidHandle)
    );

    let flag = Arc::new(FlagWaker(AtomicBool::new(false)));
    let waker = core::task::Waker::from(flag.clone());
    let wait_call = Call {
        function: Function::WindowWaitEvent.id(),
        arguments: [
            window,
            graphics::call::WAIT_WITHOUT_TIME_LIMIT as Word,
            0,
            0,
            0,
            0,
            0,
        ],
        count: 2,
        result: 0,
    };

    {
        let mut guard = manager.synchronous_lock();
        assert_eq!(
            graphics::call::register_event_waker(&mut guard, &state, &wait_call, &waker),
            Ok(false)
        );
    }
    assert!(!flag.0.load(Ordering::Acquire));

    manager
        .lock_function_sync(|| {
            unsafe {
                lvgl::lv_obj_send_event(
                    button_pointer,
                    lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                    core::ptr::null_mut(),
                );
            }
            Ok(())
        })
        .unwrap();
    assert!(flag.0.load(Ordering::Acquire));

    {
        let mut guard = manager.synchronous_lock();
        assert_eq!(
            graphics::call::register_event_waker(&mut guard, &state, &wait_call, &waker),
            Ok(true)
        );
    }
    assert_eq!(
        call(
            &mut state,
            &mut memory,
            Function::WindowWaitEvent,
            &[window, 0],
            0
        ),
        Ok(())
    );
}

#[allow(
    clippy::disallowed_types,
    reason = "host-only test uses std::task::Wake with Arc"
)]
fn window_destructor_wakes_registered_waiter(manager: &'static Manager) {
    use portable_atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::task::Wake;

    struct FlagWaker(AtomicBool);
    impl Wake for FlagWaker {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }

    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);

    while call(
        &mut state,
        &mut memory,
        Function::WindowPopEvent,
        &[window, 1, 16, 40, RESULT],
        0,
    ) == Ok(())
    {}

    let window_pointer = manager
        .with_lvgl_sync(|access| manager.get_window_identifier(access, 0))
        .unwrap() as *mut lvgl::lv_obj_t;

    unsafe extern "C" fn stop_delete_event(event: *mut lvgl::lv_event_t) {
        // SAFETY: LVGL supplies the active event.
        unsafe { lvgl::lv_event_stop_processing(event) };
    }

    // Stop the delete event before the window can queue it and wake the waiter.
    // LVGL still destroys the object.
    manager
        .lock_function_sync(|| {
            // SAFETY: the manager holds the lock and the window is live.
            let handler = unsafe {
                lvgl::lv_obj_add_event_cb(
                    window_pointer,
                    Some(stop_delete_event),
                    lvgl::lv_event_code_t_LV_EVENT_DELETE
                        | lvgl::lv_event_code_t_LV_EVENT_PREPROCESS,
                    core::ptr::null_mut(),
                )
            };
            assert!(!handler.is_null());
            Ok(())
        })
        .unwrap();

    let flag = Arc::new(FlagWaker(AtomicBool::new(false)));
    let waker = core::task::Waker::from(flag.clone());
    let wait_call = Call {
        function: Function::WindowWaitEvent.id(),
        arguments: [
            window,
            graphics::call::WAIT_WITHOUT_TIME_LIMIT as Word,
            0,
            0,
            0,
            0,
            0,
        ],
        count: 2,
        result: 0,
    };

    {
        let mut guard = manager.synchronous_lock();
        assert_eq!(
            graphics::call::register_event_waker(&mut guard, &state, &wait_call, &waker),
            Ok(false)
        );
    }
    assert!(!flag.0.load(Ordering::Acquire));

    call(
        &mut state,
        &mut memory,
        Function::ObjectDelete,
        &[window],
        RESULT,
    )
    .unwrap();
    assert!(flag.0.load(Ordering::Acquire));
}

fn a_process_that_exits_leaves_nothing(manager: &'static Manager) {
    let screen = manager
        .with_lvgl_sync(|access| manager.get_current_screen(access))
        .unwrap();
    let before = child_count(manager, screen);
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    for _ in 0..3 {
        let mut state = State::new(Some(manager));
        let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
        for _ in 0..4 {
            let row = word(&mut state, &mut memory, Function::ObjectCreate, &[window]);
            word(&mut state, &mut memory, Function::LabelCreate, &[row]);
        }
        assert_eq!(state.handle_count(), 9);
        assert_eq!(State::registered_state_count(manager), 1);
        assert_eq!(child_count(manager, screen), before + 1);
        // The process ends without deleting anything itself.
        drop(state);
        assert_eq!(State::registered_state_count(manager), 0);
        assert_eq!(child_count(manager, screen), before);
    }
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    word(&mut state, &mut memory, Function::LabelCreate, &[window]);
    let mut guard = manager.synchronous_lock();
    guard.with_lvgl(|_| drop(state)).unwrap();
    guard
        .with_lvgl(|access| {
            assert_eq!(manager.get_window_count(access).unwrap(), before as usize);
        })
        .unwrap();
    drop(guard);
    assert_eq!(State::registered_state_count(manager), 0);

    assert_eq!(
        manager
            .with_lvgl_sync(|access| manager.get_window_count(access))
            .unwrap(),
        0
    );
}

/// LVGL sizes the arrays of a grid layout by the track count and indexes them
/// with `track_count - 1`, so an axis without a track must never reach it, and
/// a grid object without tracks must not copy them from its parent
/// (xila-project/core#1188).
fn grid_layouts_always_have_tracks(manager: &'static Manager) {
    const LAST: i32 = lvgl::LV_GRID_TEMPLATE_LAST as i32;
    const TRACKS: Word = 32;
    const EMPTY: Word = 64;
    let mut state = State::new(Some(manager));
    let mut bytes = [0; 128];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    for (address, value) in [(TRACKS, 48), (TRACKS + 4, LAST), (EMPTY, LAST)] {
        memory
            .bytes_mut(address, 4)
            .unwrap()
            .copy_from_slice(&i32::to_le_bytes(value));
    }
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let grid = word(&mut state, &mut memory, Function::ObjectCreate, &[window]);
    let child = word(&mut state, &mut memory, Function::ObjectCreate, &[grid]);
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetLayout,
        &[grid, 2],
        RESULT,
    )
    .unwrap();
    for (columns, rows) in [(EMPTY, TRACKS), (TRACKS, EMPTY), (EMPTY, EMPTY)] {
        assert_eq!(
            call(
                &mut state,
                &mut memory,
                Function::ObjectSetGridDscArray,
                &[grid, columns, rows],
                RESULT,
            ),
            Err(Error::InvalidValue)
        );
    }
    // The rejected arrays leave the default tracks of `ObjectSetLayout`:
    // LVGL lays the grid out as one column and one row.
    call(
        &mut state,
        &mut memory,
        Function::ObjectUpdateLayout,
        &[window],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetGridDscArray,
        &[grid, TRACKS, TRACKS],
        RESULT,
    )
    .unwrap();
    call(
        &mut state,
        &mut memory,
        Function::ObjectUpdateLayout,
        &[window],
        RESULT,
    )
    .unwrap();
    // A grid object without tracks of its own is not a subgrid: its cell lies
    // beyond the one track of its parent, and LVGL must not copy from there.
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetLayout,
        &[child, 2],
        RESULT,
    )
    .unwrap();
    // Without the default tracks, only AddressSanitizer would see the read
    // past the parent's tracks, so check that the child has its own.
    let window_pointer = manager
        .with_lvgl_sync(|access| {
            let last = manager.get_window_count(access)? - 1;
            manager.get_window_identifier(access, last)
        })
        .unwrap() as *mut lvgl::lv_obj_t;
    let (columns, rows) = manager
        .lock_function_sync(|| {
            let child =
                unsafe { lvgl::lv_obj_get_child(lvgl::lv_obj_get_child(window_pointer, 0), 0) };
            Ok(unsafe {
                (
                    lvgl::lv_obj_get_style_grid_column_dsc_array(child, 0),
                    lvgl::lv_obj_get_style_grid_row_dsc_array(child, 0),
                )
            })
        })
        .unwrap();
    assert!(!columns.is_null());
    assert!(!rows.is_null());
    call(
        &mut state,
        &mut memory,
        Function::ObjectSetGridCell,
        &[child, 0, 5, 5, 0, 5, 5],
        RESULT,
    )
    .unwrap();
    word(&mut state, &mut memory, Function::ObjectCreate, &[child]);
    call(
        &mut state,
        &mut memory,
        Function::ObjectUpdateLayout,
        &[window],
        RESULT,
    )
    .unwrap();
}

/// A refresh runs the draw callback, which reads the pixels that follow the
/// canvas header.
fn indexed_canvas_is_drawn(manager: &'static Manager) {
    const PIXELS: Word = 16;
    const PALETTE: Word = 32;
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let canvas = word(
        &mut state,
        &mut memory,
        Function::IndexedCanvasCreate,
        &[window, 4, 4],
    );
    memory
        .bytes_mut(PIXELS, 16)
        .unwrap()
        .copy_from_slice(&[0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 1, 0, 0]);
    for (index, color) in [0xff0000_u32, 0x0000ff].into_iter().enumerate() {
        memory
            .bytes_mut(PALETTE + index as Word * 4, 4)
            .unwrap()
            .copy_from_slice(&color.to_le_bytes());
    }
    call(
        &mut state,
        &mut memory,
        Function::IndexedCanvasSetPixels,
        &[canvas, PIXELS, 16, PALETTE, 2],
        RESULT,
    )
    .unwrap();
    manager
        .lock_function_sync(|| {
            // SAFETY: the lock is held, and null selects every display.
            unsafe { lvgl::lv_refr_now(core::ptr::null_mut()) };
            Ok(())
        })
        .unwrap();
}

fn theme_error_and_text_role_validate_handles_and_roles(manager: &'static Manager) {
    let mut bytes = [0; 64];
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(manager));
    let window = word(&mut state, &mut memory, Function::WindowCreate, &[]);
    let label = word(&mut state, &mut memory, Function::LabelCreate, &[window]);
    let container = word(&mut state, &mut memory, Function::ObjectCreate, &[window]);
    let _inherited = word(&mut state, &mut memory, Function::LabelCreate, &[container]);
    let button = word(&mut state, &mut memory, Function::ButtonCreate, &[window]);
    let window_pointer = manager
        .with_lvgl_sync(|access| {
            let last = manager.get_window_count(access)? - 1;
            manager.get_window_identifier(access, last)
        })
        .unwrap() as *mut lvgl::lv_obj_t;
    let text_color = |child_index, nested| {
        manager
            .lock_function_sync(|| unsafe {
                let mut object = lvgl::lv_obj_get_child(window_pointer, child_index);
                if nested {
                    object = lvgl::lv_obj_get_child(object, 0);
                }
                let palette = *lvgl::lv_theme_shadcn_get_palette(lvgl::lv_obj_get_display(object));
                let color = lvgl::lv_obj_get_style_text_color(object, 0);
                Ok((
                    lvgl::lv_color_eq(color, palette.foreground),
                    lvgl::lv_color_eq(color, palette.muted_fg),
                    lvgl::lv_color_eq(color, palette.destructive),
                ))
            })
            .unwrap()
    };
    let invoke = |state: &mut State, memory: &mut LinearMemory<'_>, function, args: &[Word]| {
        call(state, memory, function, args, RESULT)
    };

    // Label error state follows the theme destructive role.
    assert_eq!(text_color(0, false), (true, false, false));
    invoke(
        &mut state,
        &mut memory,
        Function::ObjectSetThemeError,
        &[label, 1],
    )
    .unwrap();
    assert_eq!(text_color(0, false), (false, false, true));
    assert_eq!(
        invoke(
            &mut state,
            &mut memory,
            Function::ObjectSetThemeError,
            &[button, 1]
        ),
        Err(Error::InvalidHandle)
    );
    assert_eq!(
        invoke(
            &mut state,
            &mut memory,
            Function::ObjectSetThemeError,
            &[label, 2]
        ),
        Err(Error::InvalidValue)
    );
    assert_eq!(text_color(0, false), (false, false, true));
    invoke(
        &mut state,
        &mut memory,
        Function::ObjectSetThemeError,
        &[label, 0],
    )
    .unwrap();
    assert_eq!(text_color(0, false), (true, false, false));

    // Text roles apply to labels and containers, and invalid roles change nothing.
    let muted = lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_MUTED as Word;
    let default = lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_DEFAULT as Word;
    let invalid = lvgl::lv_theme_shadcn_text_t_LV_THEME_SHADCN_TEXT_CODE as Word + 1;
    invoke(
        &mut state,
        &mut memory,
        Function::ObjectSetTextRole,
        &[label, muted],
    )
    .unwrap();
    assert_eq!(text_color(0, false), (false, true, false));
    assert_eq!(
        invoke(
            &mut state,
            &mut memory,
            Function::ObjectSetTextRole,
            &[label, invalid]
        ),
        Err(Error::InvalidValue)
    );
    assert_eq!(text_color(0, false), (false, true, false));
    invoke(
        &mut state,
        &mut memory,
        Function::ObjectSetTextRole,
        &[container, muted],
    )
    .unwrap();
    assert_eq!(text_color(1, true), (false, true, false));
    invoke(
        &mut state,
        &mut memory,
        Function::ObjectSetTextRole,
        &[label, default],
    )
    .unwrap();
    assert_eq!(text_color(0, false), (true, false, false));
    assert_eq!(
        invoke(
            &mut state,
            &mut memory,
            Function::ObjectSetTextRole,
            &[0, muted]
        ),
        Err(Error::InvalidHandle)
    );
}
