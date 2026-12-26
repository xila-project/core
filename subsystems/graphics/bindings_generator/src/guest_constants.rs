//! Guest state/style constants discovered from the host's LVGL exports.
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::Item;

pub fn generate(source: &str) -> syn::Result<TokenStream> {
    let file = syn::parse_file(source)?;
    let mut states = Vec::new();
    let mut types = Vec::new();
    for item in file.items {
        match item {
            Item::Const(item) => {
                let name = item.ident.to_string();
                let value = item.expr;
                if let Some(name) = name.strip_prefix("lv_state_t_LV_STATE_") {
                    let name = format_ident!("STATE_{name}");
                    states.push(quote! { pub const #name: State = #value; });
                } else if let Some(name) = name.strip_prefix("lv_key_t_LV_KEY_") {
                    let name = format_ident!("KEY_{name}");
                    states.push(quote! { pub const #name: u32 = #value; });
                }
            }
            Item::Type(item) => {
                let name = match item.ident.to_string().as_str() {
                    "lv_state_t" => Some("State"),
                    "lv_blur_quality_t" => Some("BlurQuality"),
                    "lv_text_leading_trim_t" => Some("TextLeadingTrim"),
                    _ => None,
                };
                if let Some(name) = name {
                    let name = format_ident!("{name}");
                    // The width is part of the interface. LVGL's C type is `unsigned int`.
                    types.push(quote! { pub type #name = u32; });
                }
            }
            _ => {}
        }
    }
    Ok(quote! {
        #(#types)*
        #(#states)*
    })
}

/// Check the numeric values before generating either side of the interface.
pub(crate) fn validate(source: &str) -> Result<(), crate::GeneratorError> {
    use quote::ToTokens;
    use std::collections::BTreeMap;

    let file =
        syn::parse_file(source).map_err(|error| crate::GeneratorError::new(error.to_string()))?;
    let values: BTreeMap<_, _> = file
        .items
        .into_iter()
        .filter_map(|item| {
            let Item::Const(item) = item else { return None };
            Some((
                item.ident.to_string(),
                item.expr.to_token_stream().to_string().replace(' ', ""),
            ))
        })
        .collect();
    for row in include_str!("lvgl-values-v1.tsv").lines() {
        let (name, value) = row.split_once('\t').expect("frozen LVGL value");
        let actual = values.get(name).map(String::as_str);
        // Keep the frozen guest values. LVGL omits the native declarations
        // when the corresponding widget is disabled in the C header.
        let disabled = (name.starts_with("lv_menu_")
            && values.get("LV_USE_MENU").map(String::as_str) == Some("0"))
            || (name.starts_with("lv_table_")
                && values.get("LV_USE_TABLE").map(String::as_str) == Some("0"));
        if actual != Some(value) && !(actual.is_none() && disabled) {
            return Err(crate::GeneratorError::new(format!(
                "changed frozen LVGL value {name}: expected {value}, found {:?}",
                values.get(name)
            )));
        }
    }
    Ok(())
}
