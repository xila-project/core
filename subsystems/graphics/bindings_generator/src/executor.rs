//! The executor's call table, generated from the registry.
//!
//! The output is one `Function` enum with its ID, argument count and result
//! kind lookups, and one `run` function: a single `match` on the call that
//! either expands a scalar adapter inline, calls a named handler, or falls
//! through to the executor's handwritten match. Besides that code, only the
//! ID and metadata tables (three bytes a call) are stored at runtime.
//!
//! The generated code is included by `xila-graphics` and refers to its
//! `handlers` module, `Kind` enum, `State`, `Transport`, `Call` and
//! `ResultKind` types.

use crate::{
    GeneratorError,
    enumeration::get_variant_identifier,
    registry::{
        AdapterPolicy, AutoObjectScalar, GraphicsRegistry, KindTable, ObjectOperation, StyleValue,
    },
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

/// Generate the call table source for the executor from LVGL's own bindings
/// (the Rust source `lvgl_rust_sys` generated for the build target).
pub fn source(bindings: &str) -> Result<String, GeneratorError> {
    let catalog = crate::abi::catalog(bindings)?;
    let registry = crate::abi::registry(&catalog)?;
    Ok(generate(&registry)?.to_string())
}

pub fn generate(registry: &GraphicsRegistry<'_>) -> Result<TokenStream, GeneratorError> {
    // One row per call, sorted by ID: the ID and a byte holding the argument
    // count (low nibble) and result kind. Three bytes of read-only data per
    // call replace a `match` per property, each of which is a code table.
    let mut variants = Vec::new();
    let mut rows = Vec::new();
    let mut without_reserve = Vec::new();
    for call in registry.calls() {
        let (_, arguments, result, _, id, group) =
            crate::abi::declaration(&call.name).ok_or_else(|| {
                GeneratorError::new(format!(
                    "registry call {} has no ABI declaration",
                    call.name
                ))
            })?;
        let variant = get_variant_identifier(&call.signature.ident);
        let id = *id;
        let compact_id = u16::try_from(id).map_err(|_| {
            GeneratorError::new(format!("identifier {id} exceeds the dispatch table"))
        })?;
        let mut scalars = 0u16;
        for (index, argument) in arguments.iter().enumerate() {
            if *argument == "i32" {
                scalars |= 2 << (index * 2);
            } else if !argument.starts_with('*') || argument.ends_with("lv_obj_t") {
                scalars |= 1 << (index * 2);
            }
        }
        let kind: u8 = match *result {
            "None" => 0,
            "Handle" | "U32" | "I32" => 0x10,
            other => {
                return Err(GeneratorError::new(format!(
                    "{}: unknown result kind {other}",
                    call.name
                )));
            }
        };
        variants.push(quote!(#variant = #id));
        if runs_without_reserve(&call.name) {
            without_reserve.push(variant.clone());
        }
        let metadata = kind | arguments.len() as u8;
        let metadata = match *group {
            "graphics" => quote!(#metadata),
            "file_browser" => {
                let disabled = metadata | 0x80;
                quote!(if cfg!(feature = "file_browser") { #metadata } else { #disabled })
            }
            other => {
                return Err(GeneratorError::new(format!(
                    "unknown feature group {other}"
                )));
            }
        };
        rows.push((compact_id, metadata, scalars));
    }
    rows.sort_by_key(|(id, _, _)| *id);
    let ids = rows.iter().map(|(id, _, _)| *id);
    let meta = rows.iter().map(|(_, meta, _)| meta);
    let scalars = rows.iter().map(|(_, _, scalars)| scalars);
    let count = rows.len();
    let mut arms = Vec::new();
    for call in registry.calls() {
        let Some(policy) = registry.adapter_for(&call.name) else {
            continue;
        };
        let variant = get_variant_identifier(&call.signature.ident);
        let native = &call.signature.ident;
        // Xila's own widgets are declared without the `lv_` prefix.
        let native = if native.to_string().starts_with("lv_") {
            native.clone()
        } else {
            format_ident!("lv_{native}")
        };
        arms.push(match policy {
            AdapterPolicy::AutoObjectScalar(AutoObjectScalar::SetI32) => quote! {
                Function::#variant => handlers::object_set_i32(
                    state, memory, call, None, |o, v| unsafe { crate::lvgl::#native(o, v) },
                )
            },
            AdapterPolicy::AutoObjectScalar(AutoObjectScalar::SetPairI32) => quote! {
                Function::#variant => handlers::object_set_i32_pair(
                    state, memory, call, |o, x, y| unsafe { crate::lvgl::#native(o, x, y) },
                )
            },
            AdapterPolicy::AutoObjectScalar(AutoObjectScalar::GetI32) => quote! {
                Function::#variant => handlers::object_get_i32(
                    state, memory, call, None, |o| unsafe { crate::lvgl::#native(o) },
                )
            },
            AdapterPolicy::Object {
                kind,
                operation,
                native: renamed,
            } => {
                let native = renamed.map_or(native, |name| format_ident!("{name}"));
                let kind = match kind {
                    Some(kind) => {
                        let kind = format_ident!("{kind}");
                        quote!(Some(Kind::#kind))
                    }
                    None => quote!(None),
                };
                match operation {
                    ObjectOperation::Call => quote! {
                        Function::#variant => handlers::object_call(
                            state, call, #kind, |o| unsafe { crate::lvgl::#native(o) },
                        )
                    },
                    ObjectOperation::SetBool => quote! {
                        Function::#variant => handlers::object_set_bool(
                            state, call, #kind, |o, v| unsafe { crate::lvgl::#native(o, v) },
                        )
                    },
                    ObjectOperation::SetU8 => quote! {
                        Function::#variant => handlers::object_set_u8(
                            state, call, #kind, |o, v| unsafe { crate::lvgl::#native(o, v) },
                        )
                    },
                    ObjectOperation::SetU32 { min, max } => quote! {
                        Function::#variant => handlers::object_set_u32(
                            state, call, #kind, #min..=#max,
                            |o, v| unsafe { crate::lvgl::#native(o, v) },
                        )
                    },
                    ObjectOperation::SetMask { mask } => quote! {
                        Function::#variant => handlers::object_set_mask(
                            state, call, #kind, #mask,
                            |o, v| unsafe { crate::lvgl::#native(o, v) },
                        )
                    },
                    ObjectOperation::GetU32 => quote! {
                        Function::#variant => handlers::object_get_u32(
                            state, memory, call, #kind, |o| unsafe { crate::lvgl::#native(o) },
                        )
                    },
                    ObjectOperation::GetBool => quote! {
                        Function::#variant => handlers::object_get_u32(
                            state, memory, call, #kind,
                            |o| u32::from(unsafe { crate::lvgl::#native(o) }),
                        )
                    },
                    ObjectOperation::GetI32 => quote! {
                        Function::#variant => handlers::object_get_i32(
                            state, memory, call, #kind, |o| unsafe { crate::lvgl::#native(o) },
                        )
                    },
                    ObjectOperation::SetEnum { max } => {
                        let max = format_ident!("{max}");
                        quote! {
                            Function::#variant => handlers::object_set_u32(
                                state, call, #kind, 0..=crate::lvgl::#max,
                                |o, v| unsafe { crate::lvgl::#native(o, v) },
                            )
                        }
                    }
                    ObjectOperation::SetU32Limit { max } => quote! {
                        Function::#variant => handlers::object_set_u32_limit(
                            state, call, #kind, #max,
                            |o, v| unsafe { crate::lvgl::#native(o, v) },
                        )
                    },
                    ObjectOperation::SetText { limit } => {
                        let limit = format_ident!("{limit}");
                        quote! {
                            Function::#variant => handlers::object_set_text(
                                state, memory, call, #kind, marshal::#limit,
                                |o, t| unsafe { crate::lvgl::#native(o, t) },
                            )
                        }
                    }
                    ObjectOperation::SetRange => quote! {
                        Function::#variant => handlers::object_set_range(
                            state, memory, call, #kind,
                            |o, min, max| unsafe { crate::lvgl::#native(o, min, max) },
                        )
                    },
                    ObjectOperation::SetStyle(value) => {
                        let convert = match value {
                            StyleValue::Color => quote!(handlers::style_color),
                            StyleValue::Font => quote!(handlers::style_font),
                            StyleValue::I32 { min, max } => quote! {
                                |v, bits| handlers::i32_between(v, bits, #min, #max)
                            },
                            StyleValue::Enum { max } => {
                                let max = format_ident!("{max}");
                                quote! { |v, _| handlers::u32_at_most(v, crate::lvgl::#max) }
                            }
                        };
                        quote! {
                            Function::#variant => handlers::object_set_style(
                                state, memory, call, #kind, #convert,
                                |o, v, selector| unsafe { crate::lvgl::#native(o, v, selector) },
                            )
                        }
                    }
                    ObjectOperation::GetI32ByKind(table) => {
                        let arms = kind_arms(table, true, |native| quote!(#native(o)));
                        quote! {
                            Function::#variant => handlers::object_get_i32_by_kind(
                                state, memory, call,
                                |o, kind| match kind { #arms _ => None },
                            )
                        }
                    }
                    ObjectOperation::SetEnumByKind { max, table } => {
                        let arms = kind_arms(table, false, |native| quote!(#native(o, v as _)));
                        quote! {
                            Function::#variant => handlers::object_set_enum_by_kind(
                                state, call, #max,
                                |o, kind, v| match kind { #arms _ => None },
                            )
                        }
                    }
                    ObjectOperation::SetRangeByKind(table) => {
                        let arms = kind_arms(table, false, |native| quote!(#native(o, min, max)));
                        quote! {
                            Function::#variant => handlers::object_set_range_by_kind(
                                state, memory, call,
                                |o, kind, min, max| match kind { #arms _ => None },
                            )
                        }
                    }
                }
            }
            AdapterPolicy::Create(kind) => {
                let kind = format_ident!("{kind}");
                quote! {
                    Function::#variant => {
                        handlers::create(state, memory, call, Kind::#kind, crate::lvgl::#native)
                    }
                }
            }
            AdapterPolicy::Custom(handler) => {
                let handler = format_ident!("{handler}");
                quote! { Function::#variant => handlers::#handler(state, memory, call) }
            }
            AdapterPolicy::Manual => continue,
        });
    }
    let maximum = crate::MAX_ARGUMENTS;
    // The version that the guest bindings declare: `ABI_MAJOR` and `ABI_MINOR`.
    let version = syn::parse_file(crate::guest::TYPES_SOURCE)
        .map_err(|error| GeneratorError::new(error.to_string()))?
        .items
        .into_iter()
        .filter(|item| matches!(item, syn::Item::Const(item) if item.ident.to_string().starts_with("ABI_")));
    Ok(quote! {
        #(#version)*

        /// The most argument words one call carries.
        pub const MAX_ARGUMENTS: usize = #maximum;

        /// Every call the executor implements, with its catalog ID.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u32)]
        pub enum Function { #(#variants,)* }

        /// Call IDs in ascending order, and each call's argument count and
        /// result kind packed into a byte.
        static IDS: [u16; #count] = [#(#ids),*];
        static META: [u8; #count] = [#(#meta),*];

        #[cfg(target_pointer_width = "64")]
        static SCALARS: [u16; #count] = [#(#scalars),*];

        impl Function {
            pub const fn id(self) -> u32 { self as u32 }

            /// Whether the call may allocate memory in LVGL and so needs the
            /// memory reserve. A call that only reads or releases allocates
            /// little or nothing, so it runs when memory is short.
            pub const fn may_allocate(self) -> bool {
                !matches!(self, #(Function::#without_reserve)|*)
            }

            /// The call with this ID, if any.
            pub fn from_id(id: u32) -> Option<Self> {
                Some(lookup(id)?.0)
            }
        }

        /// Find an enabled call and its packed metadata.
        pub(crate) fn lookup(id: u32) -> Option<(Function, usize, u8)> {
            let index = IDS.binary_search(&u16::try_from(id).ok()?).ok()?;
            let metadata = META[index];
            if metadata & 0x80 != 0 {
                return None;
            }
            // SAFETY: the lookup found one of Function's discriminants.
            let function = unsafe { core::mem::transmute::<u32, Function>(id) };
            Some((function, index, metadata))
        }

        pub(crate) fn run(
            state: &mut State,
            memory: &mut dyn Transport,
            call: &Call,
            function: Function,
            lvgl: &mut lvgl_rust::Lvgl,
        ) -> Result<()> {
            match function {
                #(#arms,)*
                _ => handlers::manual(state, memory, call, function, lvgl),
            }
        }
    })
}

/// Calls that read a value or release memory. They allocate little or nothing,
/// and a caller that is out of memory needs them to recover (see
/// `call::execute`). `object_delete` is the one that can allocate: deleting a
/// focused object moves the focus, which adds the focused state and its style
/// transitions. It stays here because recovery needs it, and the reserve covers
/// its small need. `object_remove_state` and `object_remove_flag` are not here:
/// they allocate (style transitions, animations and the object's special
/// attributes), so they need the reserve like any other call.
fn runs_without_reserve(name: &str) -> bool {
    name.contains("_get_")
        || name.contains("_is_")
        || matches!(
            name,
            "abi_information"
                | "percentage"
                | "grid_fr"
                | "object_delete"
                | "dropdown_close"
                | "window_pop_event"
                | "window_wait_event"
        )
}

/// One arm per kind in the table: the kind's LVGL function, which `call`
/// builds from its name, returning its value or nothing.
fn kind_arms(
    table: KindTable,
    returns: bool,
    call: impl Fn(proc_macro2::Ident) -> TokenStream,
) -> TokenStream {
    let arms = table.iter().map(|(kind, native)| {
        let kind = format_ident!("{kind}");
        let call = call(format_ident!("{native}"));
        if returns {
            quote!(Kind::#kind => Some(unsafe { crate::lvgl::#call }),)
        } else {
            quote!(Kind::#kind => { unsafe { crate::lvgl::#call }; Some(()) })
        }
    });
    quote!(#(#arms)*)
}
