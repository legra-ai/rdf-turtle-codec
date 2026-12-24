//! What the document writer cannot say.

use std::fmt;

/// The graph says something that the document has no way to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// A triple term or a literal with a base direction, in a document that
    /// was started as RDF 1.1.
    RequiresRdf12 {
        /// The term.
        term: String,
    },
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RequiresRdf12 { term } => {
                write!(f, "cannot write {term} in a document of RDF 1.1")
            }
        }
    }
}

impl std::error::Error for DocumentError {}
