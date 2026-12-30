//! Paths: [`Path`] and [`PathOwned`].

mod path_owned;
mod path_reference;

pub use path_owned::PathOwned;
pub use path_reference::Path;

#[cfg(test)]
mod tests;
