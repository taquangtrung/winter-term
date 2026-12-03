//! GTD (Getting Things Done): the tasks kept in Markdown files under one
//! folder, sorted into the standard lists.

pub(crate) mod board;
pub mod capture;
pub(crate) mod due;
pub mod model;
pub(crate) mod page;
pub mod parser;
pub(crate) mod selection;
pub mod store;
pub mod view;

pub use self::model::{GtdKeyword, GtdList, GtdPriority, GtdTask};
pub use self::store::GtdStore;
pub use self::view::GtdView;
