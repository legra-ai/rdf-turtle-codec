//! Turtle for a program that takes any ontology format.

use std::num::NonZeroUsize;

use owl_structural_model::{
    DocumentBytes, DocumentSyntax, FormatError, FormatInput, PassedOver, TripleFormat, TripleReader,
};
use rdf_structural_model::{DatasetItem, Triple};
use tokio::io::{AsyncRead, BufReader};

use crate::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

/// Reads the triples of Turtle documents, RDF 1.1 and 1.2, for a loader or a
/// tool that takes any [`TripleFormat`].
///
/// A blank node is scoped to its document, and a relative IRI is resolved
/// against its location. A token has at most 1 MiB, and a document at most 4096
/// prefixes; the other limits are those of [`TurtleReader`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurtleFormat;

/// The triples of one Turtle document.
pub struct TurtleTriples<R>(
    // Boxed, because its state is large.
    Box<TurtleReader<BufReader<R>>>,
);

impl TurtleFormat {
    const LIMITS: ReadLimits = ReadLimits {
        token_bytes: NonZeroUsize::new(1 << 20).expect("1 MiB is not zero"),
        prefixes: 4096,
    };
}

impl TripleFormat for TurtleFormat {
    type Triples<S>
        = TurtleTriples<S::Reader>
    where
        S: DocumentBytes + 'static;

    fn reads(&self, syntax: DocumentSyntax) -> bool {
        syntax == DocumentSyntax::Turtle
    }

    async fn triples<S: DocumentBytes + 'static>(
        &self,
        input: &mut FormatInput<'_, S>,
    ) -> Result<Self::Triples<S>, FormatError> {
        let iri = input.location().iri().clone();
        let bytes = BufReader::new(input.read().await?);
        let (syntax, version) = (Syntax::Turtle, RdfVersion::V12);
        TurtleReader::new(bytes, syntax, version, iri.clone(), Self::LIMITS)
            .with_base(iri)
            .map(|reader| TurtleTriples(Box::new(reader)))
            .map_err(ReadError::into_format_error)
    }
}

impl<R: AsyncRead + Send + Unpin> TripleReader for TurtleTriples<R> {
    async fn next_triple(&mut self) -> Result<Option<Triple>, FormatError> {
        loop {
            match self.0.next_item().await {
                Ok(Some(DatasetItem::Quad(quad))) => return Ok(Some(quad.into_parts().0)),
                // A prefix or a base.
                Ok(Some(_)) => {}
                Ok(None) => return Ok(None),
                Err(error) => return Err(error.into_format_error().at(self.0.error_position())),
            }
        }
    }

    /// Turtle has no named graphs; a graph block of TriG is an error.
    fn passed_over(&self) -> PassedOver {
        PassedOver::NOTHING
    }
}

impl ReadError {
    fn into_format_error(self) -> FormatError {
        match self {
            Self::Io(error) => FormatError::read_failed(error),
            Self::TokenLimit { .. }
            | Self::PrefixLimit { .. }
            | Self::NamespaceLimit { .. }
            | Self::BaseLimit { .. }
            | Self::NestingLimit { .. }
            | Self::NestedTextLimit { .. }
            | Self::CommentLimit { .. }
            | Self::BlankNodeExhausted => FormatError::limit(self),
            Self::Syntax(_)
            | Self::Name(_)
            | Self::RelativeIri { .. }
            | Self::Unsupported(_)
            | Self::Stopped => FormatError::decode(self),
        }
    }
}

impl<R> std::fmt::Debug for TurtleTriples<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurtleTriples")
            .finish_non_exhaustive()
    }
}
