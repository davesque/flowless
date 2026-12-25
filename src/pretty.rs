mod table;
mod whole;
pub use table::{
    TableLayout,
    TableRow,
};
mod formats;
pub const DEFAULT_INDENT: u8 = 2;
pub use formats::{
    Format,
    Paging,
    Settings,
    Strategy,
};
mod json;
#[cfg(test)]
pub use json::{
    fragment,
    json,
};

// A checkpoint records the indentation and string context at a page edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    depth: i64,
    pub(crate) quoted: bool,
}
