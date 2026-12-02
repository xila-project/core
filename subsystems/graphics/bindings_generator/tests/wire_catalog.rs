use graphics_bindgen::abi;

#[test]
fn public_call_catalog_matches_major_version_one() {
    assert_eq!(
        abi::frozen_inventory(),
        include_str!("fixtures/calls-v1.tsv")
    );
    let source = lvgl_rust_sys::_bindgen_raw_src();
    let catalog = abi::catalog(source).unwrap();
    let registry = abi::registry(&catalog).unwrap();
    for call in registry.calls() {
        assert_eq!(call.id, abi::declaration(&call.name).map(|entry| entry.4));
    }
}
