use graphics_bindgen::{CallCatalog, MAX_ARGUMENTS};

#[test]
fn guest_state_constants_follow_lvgl_exports() {
    let generated =
        graphics_bindgen::guest_constants::generate(lvgl_rust_sys::_bindgen_raw_src()).unwrap();
    let file = syn::parse2::<syn::File>(generated).unwrap();
    let pressed = file
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Const(item) if item.ident == "STATE_PRESSED" => Some(item),
            _ => None,
        })
        .unwrap();
    let syn::Expr::Lit(value) = &*pressed.expr else {
        panic!("nonliteral state value")
    };
    let syn::Lit::Int(value) = &value.lit else {
        panic!("noninteger state value")
    };
    assert_eq!(
        value.base10_parse::<u32>().unwrap(),
        lvgl_rust_sys::lv_state_t_LV_STATE_PRESSED
    );
}

/// A C compiler can select a smaller type for an enumeration without a fixed width.
#[test]
fn guest_enumerations_have_a_fixed_width() {
    let file = syn::parse_file(graphics_bindgen::guest::TYPES_SOURCE).unwrap();
    for item in &file.items {
        if let syn::Item::Enum(item) = item {
            assert!(
                item.attrs.contains(&syn::parse_quote!(#[repr(u32)])),
                "{} needs repr(u32)",
                item.ident
            );
        }
    }
}

#[test]
fn guest_chart_types_match_lvgl_exports() {
    let file = syn::parse_file(graphics_bindgen::guest::TYPES_SOURCE).unwrap();
    let chart_type = file
        .items
        .iter()
        .find_map(|item| match item {
            syn::Item::Enum(item) if item.ident == "ChartType" => Some(item),
            _ => None,
        })
        .expect("ChartType enum in guest_types.rs");
    let expected = [
        ("None", lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_NONE),
        ("Line", lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_LINE),
        ("Curve", lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_CURVE),
        ("Bar", lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_BAR),
        (
            "Stacked",
            lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_STACKED,
        ),
        (
            "Scatter",
            lvgl_rust_sys::lv_chart_type_t_LV_CHART_TYPE_SCATTER,
        ),
    ];
    let variants: Vec<_> = chart_type.variants.iter().collect();
    assert_eq!(variants.len(), expected.len());
    for (index, (variant, (name, lvgl_value))) in variants.into_iter().zip(expected).enumerate() {
        assert_eq!(variant.ident, name);
        assert!(
            variant.discriminant.is_none(),
            "ChartType::{name} should stay sequentially numbered"
        );
        assert_eq!(index as u32, lvgl_value);
    }
}

#[test]
fn discovery_keeps_unsupported_signatures_without_identifiers() {
    let catalog = CallCatalog::parse(
        r#"
        unsafe extern "C" {
            fn lv_obj_create(parent: *mut lv_obj_t) -> *mut lv_obj_t;
            fn lv_label_set_text_fmt(obj: *mut lv_obj_t, text: *const i8, ...);
            fn lv_label_set_text(obj: *mut lv_obj_t, text: *const i8);
            fn lv_obj_add_event_cb(obj: *mut lv_obj_t, cb: lv_event_cb_t);
            fn lv_timer_handler() -> u32;
        }
    "#,
    )
    .unwrap();
    let calls = catalog.calls();
    let call = |name| calls.iter().find(|call| call.name == name).unwrap();
    assert_eq!(call("label_set_text").id, Some(175));
    assert_eq!(call("label_set_text_fmt").id, None);
    assert!(!call("label_set_text_fmt").generic_safe());
    assert_eq!(call("object_create").id, Some(248));
    assert!(calls.iter().all(|call| !call.name.contains("event_cb")));
    let delete = calls
        .iter()
        .find(|call| call.name == "object_delete")
        .unwrap();
    assert_eq!(delete.argument_count, 1);
    assert_eq!(delete.host_arguments, ["__translator"]);
    assert_eq!(MAX_ARGUMENTS, 7);
}

#[test]
fn malformed_and_ambiguous_catalogs_have_diagnostics() {
    assert!(CallCatalog::parse("not Rust").is_err());
    let duplicate =
        CallCatalog::parse("unsafe extern \"C\" { fn lv_obj_create(); fn lv_object_create(); }");
    // Explicit same-normalized-name collision using a helper.
    let duplicate_helper =
        CallCatalog::parse("unsafe extern \"C\" { fn lv_obj_create(); fn lv_obj_create(); }");
    assert!(
        duplicate_helper
            .unwrap_err()
            .to_string()
            .contains("object_create")
    );
    assert!(duplicate.is_ok()); // lv_object_ isn't a legacy-authorized prefix.
    let too_many = CallCatalog::parse(
        "unsafe extern \"C\" { fn lv_obj_create(a:u32,b:u32,c:u32,d:u32,e:u32,f:u32,g:u32,h:u32); }",
    );
    assert!(too_many.unwrap_err().to_string().contains("seven"));
}

#[test]
fn retained_pointers_never_enter_the_generic_emitter() {
    let catalog = CallCatalog::parse(
        r#"unsafe extern "C" {
        fn lv_buttonmatrix_set_map(obj: *mut lv_obj_t, map: *const *const i8);
        fn lv_label_set_text_static(obj: *mut lv_obj_t, text: *const i8);
        fn lv_obj_set_width(obj: *mut lv_obj_t, width: i32);
        fn lv_point_transform(point: lv_point_t);
        fn lv_style_set_prop(value: lv_style_value_t);
    }"#,
    )
    .unwrap();
    assert!(
        !catalog
            .calls()
            .iter()
            .find(|c| c.name == "buttonmatrix_set_map")
            .unwrap()
            .generic_safe()
    );
    assert!(
        !catalog
            .calls()
            .iter()
            .find(|c| c.name == "label_set_text_static")
            .unwrap()
            .generic_safe()
    );
    assert!(
        catalog
            .calls()
            .iter()
            .find(|c| c.name == "object_set_width")
            .unwrap()
            .generic_safe()
    );
    assert!(
        !catalog
            .calls()
            .iter()
            .find(|c| c.name == "point_transform")
            .unwrap()
            .generic_safe()
    );
    assert!(
        !catalog
            .calls()
            .iter()
            .find(|c| c.name == "style_set_prop")
            .unwrap()
            .generic_safe()
    );
}

#[test]
fn generation_rejects_a_changed_frozen_lvgl_value() {
    let source = lvgl_rust_sys::_bindgen_raw_src();
    let changed = source.replace(
        "lv_key_t_LV_KEY_UP: lv_key_t = 17;",
        "lv_key_t_LV_KEY_UP: lv_key_t = 16;",
    );
    let error = graphics_bindgen::abi::catalog(&changed).unwrap_err();
    assert!(error.to_string().contains("lv_key_t_LV_KEY_UP"));
}
