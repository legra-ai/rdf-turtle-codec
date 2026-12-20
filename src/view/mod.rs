//! Borrowed statements for the writer: a caller's own text, not copied.

mod convert;
mod literal;
mod node;
mod statement;

pub(crate) use literal::LiteralAnnotation;
pub use literal::{LanguageView, LiteralView};
pub use node::{BlankNodeView, IriView};
pub use statement::{
    DatasetItemView, GraphView, NestedView, ObjectView, QuadView, SubjectView, TripleView,
};
