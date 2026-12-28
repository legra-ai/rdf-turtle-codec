//! The fixed IRIs the reader emits, parsed once for all readers.

use std::sync::LazyLock;

use iri_rfc3987::Iri;

/// An IRI that Turtle syntax produces without spelling it out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BuiltinIri {
    Type,
    First,
    Rest,
    Nil,
    Reifies,
    Boolean,
    Integer,
    Decimal,
    Double,
    XsdString,
    LangString,
    DirLangString,
}

impl BuiltinIri {
    const ALL: [Self; 12] = [
        Self::Type,
        Self::First,
        Self::Rest,
        Self::Nil,
        Self::Reifies,
        Self::Boolean,
        Self::Integer,
        Self::Decimal,
        Self::Double,
        Self::XsdString,
        Self::LangString,
        Self::DirLangString,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Type => "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            Self::First => "http://www.w3.org/1999/02/22-rdf-syntax-ns#first",
            Self::Rest => "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest",
            Self::Nil => "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil",
            Self::Reifies => "http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies",
            Self::Boolean => "http://www.w3.org/2001/XMLSchema#boolean",
            Self::Integer => "http://www.w3.org/2001/XMLSchema#integer",
            Self::Decimal => "http://www.w3.org/2001/XMLSchema#decimal",
            Self::Double => "http://www.w3.org/2001/XMLSchema#double",
            Self::XsdString => "http://www.w3.org/2001/XMLSchema#string",
            Self::LangString => "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString",
            Self::DirLangString => "http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString",
        }
    }
}

/// Parsed forms of every [`BuiltinIri`], cloned instead of re-parsed.
pub(crate) struct Vocabulary {
    iris: [Iri<String>; BuiltinIri::ALL.len()],
}

impl Vocabulary {
    /// The table that all readers use. It holds only constants. Parsing them
    /// for every reader costs more than reading a small document.
    pub(crate) fn shared() -> &'static Self {
        static SHARED: LazyLock<Vocabulary> = LazyLock::new(Vocabulary::new);
        &SHARED
    }

    fn new() -> Self {
        Self {
            iris: BuiltinIri::ALL.map(|builtin| {
                Iri::parse_owned(builtin.as_str().to_owned()).expect("built-in IRIs are absolute")
            }),
        }
    }

    pub(crate) fn get(&self, builtin: BuiltinIri) -> &Iri<String> {
        &self.iris[builtin as usize]
    }
}
