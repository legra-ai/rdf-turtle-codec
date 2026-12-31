//! Resolving relative IRI references within a limit.

use iri_rfc3987::{Iri, IriRef};

use super::Core;
use crate::ReadError;

/// How long an IRI may be, and the limit that says so.
#[derive(Clone, Copy)]
pub(super) struct Longest {
    pub(super) bytes: usize,
    limit: usize,
}

impl Longest {
    /// For an IRI of at most `most` bytes that the document has as `written`
    /// ones. If it is longer than that, `resolved` is a limit too.
    fn new(most: usize, written: usize, resolved: usize) -> Self {
        let bytes = resolved.max(written);
        if most <= bytes {
            Self {
                bytes: most,
                limit: most,
            }
        } else {
            Self {
                bytes,
                limit: resolved,
            }
        }
    }

    pub(super) const fn exceeded(self) -> ReadError {
        ReadError::TokenLimit { limit: self.limit }
    }
}

/// A relative reference, or text that is none.
struct Reference<'a>(&'a str);

impl Reference<'_> {
    /// Whether this resolved against `base` has more than `most` bytes. The
    /// answer is no where only resolving can tell.
    fn is_longer_than(&self, most: usize, base: &Iri<String>) -> bool {
        let text = self.0;
        let base_text = base.as_str();
        // The path of a base without one becomes a slash.
        if base_text.len() + 1 + text.len() <= most {
            return false;
        }
        let document = base_text.split('#').next().unwrap_or(base_text);
        let hierarchy = document.split('?').next().unwrap_or(document);
        let before_path = base.before_path();
        let path = &hierarchy[before_path.len()..];
        // RFC 3986 section 5.2.2.
        let (kept, slash, directory) = match text.as_bytes() {
            [] | [b'#', ..] => return document.len() + text.len() > most,
            [b'?', ..] => return hierarchy.len() + text.len() > most,
            [b'/', b'/', ..] => (before_path.find(':').map_or(0, |colon| colon + 1), 0, ""),
            [b'/', ..] => (before_path.len(), 0, ""),
            _ => {
                let directory = path.rfind('/').map_or("", |slash| &path[..=slash]);
                // Section 5.2.3: only a base with an authority gets a slash.
                let slash = usize::from(directory.is_empty() && before_path.contains("//"));
                (before_path.len(), slash, directory)
            }
        };
        kept + slash + directory.len() + text.len() > most
            && !Self::may_have_dot_segments(directory)
            && !Self::may_have_dot_segments(text)
    }

    /// Whether resolving may leave segments of `path` out.
    fn may_have_dot_segments(path: &str) -> bool {
        path.starts_with('.') || path.contains("/.") || path.contains("%2e") || path.contains("%2E")
    }
}

impl Core {
    /// How long the IRI for `written` may be, if it may have `most` bytes.
    pub(super) fn longest(&self, most: usize, written: &str) -> Longest {
        Longest::new(most, written.len(), self.resolved_limit)
    }

    /// `reference`, which `written` spells, as an IRI that is no longer than
    /// `longest`. A failure gives the buffer back.
    ///
    /// Nothing is resolved against a base that is itself longer than a
    /// resolved IRI may be: each reference would read all of it again, also
    /// one that leaves most of it out.
    pub(super) fn resolved(
        &self,
        reference: String,
        written: &str,
        longest: Longest,
    ) -> Result<Iri<String>, (ReadError, String)> {
        let prefixes = self.prefixes.map();
        if let Some(base) = prefixes.base() {
            if base.as_str().len() > self.resolved_limit {
                let limit = self.resolved_limit;
                return Err((ReadError::BaseLimit { limit }, reference));
            }
            if Reference(&reference).is_longer_than(longest.bytes, base) {
                return Err((longest.exceeded(), reference));
            }
        }
        match prefixes.resolve(&reference) {
            // Dot segments leave a part of the buffer unused.
            Ok(resolved) if resolved.capacity() > resolved.as_str().len() => {
                Ok(resolved.to_owned())
            }
            Ok(resolved) => Ok(resolved),
            Err(error) => {
                let error =
                    if prefixes.base().is_none() && IriRef::parse(reference.as_str()).is_ok() {
                        ReadError::RelativeIri {
                            reference: written.into(),
                        }
                    } else {
                        ReadError::Name(error)
                    };
                Err((error, reference))
            }
        }
    }
}
