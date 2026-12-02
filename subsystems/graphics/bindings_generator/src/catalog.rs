use crate::{MAX_ARGUMENTS, context::LvglContext, function::get_function_identifier};
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};
use syn::{FnArg, Pat, ReturnType, Signature, Type};

#[derive(Debug)]
pub struct GeneratorError(String);

impl GeneratorError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for GeneratorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for GeneratorError {}

#[derive(Debug)]
pub struct Call {
    pub id: Option<u32>,
    pub name: String,
    pub signature: Signature,
    pub argument_count: usize,
    pub host_arguments: Vec<String>,
}

impl Call {
    /// Ensure a handwritten adapter still agrees with the discovered C ABI.
    /// Context-only helper arguments are not part of the guest contract.
    pub fn validate_signature(
        &self,
        arguments: &[&str],
        output: Option<&str>,
    ) -> Result<(), GeneratorError> {
        fn normalize(text: &str) -> String {
            text.chars().filter(|c| !c.is_whitespace()).collect()
        }
        let actual: Vec<_> = self
            .signature
            .inputs
            .iter()
            .filter_map(|arg| {
                let FnArg::Typed(arg) = arg else { return None };
                let Pat::Ident(name) = &*arg.pat else {
                    return None;
                };
                if name.ident.to_string().starts_with("__") {
                    return None;
                }
                Some(normalize(&arg.ty.to_token_stream().to_string()))
            })
            .collect();
        let result = match &self.signature.output {
            ReturnType::Default => None,
            ReturnType::Type(_, ty) => Some(normalize(&ty.to_token_stream().to_string())),
        };
        if self.signature.variadic.is_some()
            || actual
                != arguments
                    .iter()
                    .map(|arg| normalize(arg))
                    .collect::<Vec<_>>()
            || result != output.map(normalize)
        {
            return Err(GeneratorError(format!(
                "adapter signature changed for {}",
                self.name
            )));
        }
        Ok(())
    }

    /// The type of the guest argument at `index`, skipping context-only helpers.
    fn guest_argument(&self, index: usize) -> Option<&Type> {
        self.signature
            .inputs
            .iter()
            .filter(|argument| match argument {
                FnArg::Typed(argument) => !matches!(
                    &*argument.pat,
                    Pat::Ident(name) if name.ident.to_string().starts_with("__")
                ),
                FnArg::Receiver(_) => true,
            })
            .nth(index)
            .and_then(|argument| match argument {
                FnArg::Typed(argument) => Some(&*argument.ty),
                FnArg::Receiver(_) => None,
            })
    }

    /// Whether the guest argument at `index` is an LVGL object pointer.
    pub fn argument_is_object(&self, index: usize) -> bool {
        matches!(
            self.guest_argument(index),
            Some(Type::Ptr(pointer)) if pointer.elem.to_token_stream().to_string() == "lv_obj_t"
        )
    }

    /// Whether the guest argument at `index` is a non-pointer integer: a
    /// primitive or C integer type, or one of the catalog's integer aliases.
    pub fn argument_is_integer(&self, index: usize, catalog: &CallCatalog) -> bool {
        self.signature.variadic.is_none()
            && self
                .guest_argument(index)
                .is_some_and(|argument| catalog.is_integer(argument))
    }

    /// Conservative policy: pointer lifetimes cannot be inferred from a C signature.
    /// Strings, arrays, native structures and unions need explicit adapters.
    pub fn generic_safe(&self) -> bool {
        fn safe_type(ty: &Type) -> bool {
            match ty {
                Type::Path(path) => {
                    let name = path.to_token_stream().to_string();
                    matches!(
                        name.as_str(),
                        "u8" | "u16"
                            | "u32"
                            | "u64"
                            | "i8"
                            | "i16"
                            | "i32"
                            | "i64"
                            | "bool"
                            | "usize"
                            | "isize"
                            | "lv_coord_t"
                            | "lv_state_t"
                            | "lv_obj_flag_t"
                            | "lv_style_selector_t"
                            | "lv_flex_flow_t"
                            | "lv_opa_t"
                    )
                }
                Type::Ptr(ptr) => ptr.elem.to_token_stream().to_string() == "lv_obj_t",
                _ => false,
            }
        }
        self.signature.variadic.is_none()
            && self.signature.inputs.iter().all(|arg| {
                let FnArg::Typed(arg) = arg else { return false };
                let Pat::Ident(name) = &*arg.pat else {
                    return false;
                };
                !name.ident.to_string().starts_with("__") && safe_type(&arg.ty)
            })
            && match &self.signature.output {
                ReturnType::Default => true,
                ReturnType::Type(_, ty) => safe_type(ty),
            }
    }
}

/// The last path segment of a plain, non-generic type such as `c_uint`.
fn plain_type_name(ty: &Type) -> Option<String> {
    let Type::Path(path) = ty else { return None };
    let last = path.path.segments.last()?;
    (path.qself.is_none() && last.arguments.is_none()).then(|| last.ident.to_string())
}

fn is_integer_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "isize"
            | "c_char"
            | "c_schar"
            | "c_uchar"
            | "c_short"
            | "c_ushort"
            | "c_int"
            | "c_uint"
            | "c_long"
            | "c_ulong"
            | "c_longlong"
            | "c_ulonglong"
    )
}

#[derive(Debug)]
pub struct CallCatalog {
    calls: Vec<Call>,
    /// Type aliases that resolve to an integer, such as LVGL's enumerations.
    integer_aliases: BTreeSet<String>,
    /// Every LVGL function, by name, including those guests cannot call.
    natives: BTreeMap<String, Signature>,
}

impl CallCatalog {
    pub fn parse(source: &str) -> Result<Self, GeneratorError> {
        let context =
            LvglContext::parse(source).map_err(|error| GeneratorError(error.to_string()))?;
        let mut catalog = Self::from_signatures(context.get_signatures())?;
        catalog.integer_aliases = integer_aliases(&context.get_aliases());
        catalog.natives = context.get_natives();
        Ok(catalog)
    }

    /// Whether the LVGL function `name` takes `(object, integer)`, so a
    /// generated `v as _` cast from a guest word is an integer conversion.
    pub fn native_sets_integer(&self, name: &str) -> bool {
        let Some(signature) = self.natives.get(name) else {
            return false;
        };
        let arguments: Vec<_> = signature
            .inputs
            .iter()
            .filter_map(|argument| match argument {
                FnArg::Typed(argument) => Some(&*argument.ty),
                FnArg::Receiver(_) => None,
            })
            .collect();
        signature.variadic.is_none()
            && signature.inputs.len() == 2
            && matches!(
                arguments[..],
                [Type::Ptr(object), value]
                    if object.elem.to_token_stream().to_string() == "lv_obj_t"
                        && self.is_integer(value)
            )
    }

    /// Whether `ty` is a non-pointer integer, directly or through an alias.
    pub fn is_integer(&self, ty: &Type) -> bool {
        plain_type_name(ty)
            .is_some_and(|name| is_integer_name(&name) || self.integer_aliases.contains(&name))
    }

    pub fn from_signatures(signatures: Vec<Signature>) -> Result<Self, GeneratorError> {
        let mut names = BTreeSet::new();
        let calls = signatures
            .into_iter()
            .map(|signature| {
                let name = get_function_identifier("", &signature.ident).to_string();
                let id = crate::abi::declaration(&name).map(|entry| entry.4);
                if !names.insert(name.clone()) {
                    return Err(GeneratorError(format!("duplicate guest call {name}")));
                }
                let mut argument_count = 0;
                let mut host_arguments = Vec::new();
                for argument in &signature.inputs {
                    let FnArg::Typed(argument) = argument else {
                        return Err(GeneratorError(format!("receiver in {name}")));
                    };
                    let Pat::Ident(ident) = &*argument.pat else {
                        return Err(GeneratorError(format!("unnamed argument in {name}")));
                    };
                    let ident = ident.ident.to_string();
                    if ident.starts_with("__") {
                        host_arguments.push(ident);
                    } else {
                        argument_count += 1;
                    }
                }
                if argument_count > MAX_ARGUMENTS {
                    return Err(GeneratorError(format!(
                        "{name} exceeds seven guest arguments"
                    )));
                }
                Ok(Call {
                    id,
                    name,
                    signature,
                    argument_count,
                    host_arguments,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            calls,
            integer_aliases: BTreeSet::new(),
            natives: BTreeMap::new(),
        })
    }

    pub fn calls(&self) -> &[Call] {
        &self.calls
    }

    /// Select a registry subset by normalized call name without changing catalog IDs.
    pub fn select(&self, names: &[&str]) -> Result<Vec<&Call>, GeneratorError> {
        let mut selected = Vec::with_capacity(names.len());
        let mut unique = BTreeSet::new();
        for name in names {
            if !unique.insert(*name) {
                return Err(GeneratorError(format!("duplicate supported call {name}")));
            }
            let call = self
                .calls
                .iter()
                .find(|call| call.name == *name)
                .ok_or_else(|| {
                    GeneratorError(format!("supported call {name} is not in the LVGL catalog"))
                })?;
            selected.push(call);
        }
        Ok(selected)
    }

    pub fn signatures(&self) -> Vec<Signature> {
        self.calls
            .iter()
            .map(|call| call.signature.clone())
            .collect()
    }
}

/// The aliases that resolve, possibly through other aliases, to an integer.
fn integer_aliases(aliases: &BTreeMap<String, Type>) -> BTreeSet<String> {
    let mut integers = BTreeSet::new();
    loop {
        let before = integers.len();
        for (alias, target) in aliases {
            if let Some(name) = plain_type_name(target)
                && (is_integer_name(&name) || integers.contains(&name))
            {
                integers.insert(alias.clone());
            }
        }
        if integers.len() == before {
            return integers;
        }
    }
}
