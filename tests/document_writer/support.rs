//! Reads, orders and writes documents.

use {
    iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap, PrefixResolver, PrefixSource},
    iri_rfc3987::{Iri, IriRef},
    rdf_canonical_form::{DocumentOrder, OrderingLimits, OrderingStage},
    rdf_structural_model::{BlankNodeId, DatasetItem, Subject, Term, Triple},
    rdf_turtle_codec::{Comments, DocumentWriter, RdfVersion, ReadLimits, Syntax, TurtleReader},
    sort_governor::{SorterConfig, SorterHandle, StaticPressure},
    std::{
        collections::{BTreeMap, hash_map::DefaultHasher},
        hash::{Hash, Hasher},
        num::NonZeroUsize,
        sync::Arc,
    },
};

/// The statements and prefixes of a document.
#[derive(Clone)]
pub struct Document {
    pub triples: Vec<Triple>,
    pub prefixes: Vec<(String, String)>,
    pub comments: Comments,
}

impl Document {
    pub async fn read(source: &str) -> Self {
        Self::read_with_base(source, "http://base.example/doc").await
    }

    pub async fn read_with_base(source: &str, base: &str) -> Self {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let limits = ReadLimits {
            token_bytes: NonZeroUsize::new(1024 * 1024).unwrap(),
            prefixes: 256,
        };
        let input = source.as_bytes();
        let scope = iri("urn:document");
        let mut reader = TurtleReader::new(input, Syntax::Turtle, RdfVersion::V12, scope, limits)
            .with_nesting_limit(4096)
            .with_base(iri(base))
            .unwrap();
        let mut triples = Vec::new();
        loop {
            match reader.next_item().await {
                Ok(Some(DatasetItem::Quad(quad))) => triples.push(quad.triple().clone()),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => panic!("{error} at {:?} in\n{source}", reader.error_position()),
            }
        }
        let prefixes = reader.prefixes();
        Self {
            prefixes: prefixes
                .map(|(label, iri)| (label.to_owned(), iri.to_owned()))
                .collect(),
            comments: reader.comments(),
            triples,
        }
    }

    /// The document in form 1, with the prefixes it uses in block order.
    pub async fn form_1(&self) -> String {
        let sorter = SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        );
        let limits = OrderingLimits::default();
        let mut stage = OrderingStage::open(sorter, DocumentOrder::Form1, limits)
            .await
            .unwrap();
        let mut version = RdfVersion::V11;
        for triple in &self.triples {
            if RdfVersion::of_triple(triple) == RdfVersion::V12 {
                version = RdfVersion::V12;
            }
            stage.insert(triple.clone()).await.unwrap();
        }
        let prefixes = self.used_prefixes();
        let mut writer = DocumentWriter::new(&prefixes, version);
        writer.start(None);
        let mut graph = stage.finish().await.unwrap();
        while let Some(tree) = graph.next_subject().await.unwrap() {
            writer.subject(&tree).unwrap();
        }
        writer.end();
        writer.take()
    }

    fn used_prefixes(&self) -> PrefixMap {
        let mut resolver = PrefixResolver::new();
        for (label, namespace) in &self.prefixes {
            let label = PrefixLabel::try_new(label.clone()).unwrap();
            let namespace = IriRef::parse_owned(namespace.clone()).unwrap();
            resolver.declare(PrefixSource::Document, PrefixBinding::new(label, namespace));
        }
        for triple in &self.triples {
            Self::offer(&mut resolver, triple);
        }
        resolver.resolve().to_prefix_map()
    }

    fn offer(resolver: &mut PrefixResolver, triple: &Triple) {
        let mut offer = |iri: &Iri<String>| {
            let _ = resolver.offer_for(iri);
        };
        if let Subject::Iri(iri) = triple.subject() {
            offer(iri);
        }
        if !triple.predicate().as_str().ends_with("#type") {
            offer(triple.predicate());
        }
        match triple.object() {
            Term::Iri(iri) => offer(iri),
            Term::Literal(literal) => offer(literal.metadata().datatype()),
            Term::Triple(nested) => Self::offer(resolver, nested),
            _ => {}
        }
    }

    /// Equal for graphs that differ in blank node labels alone, and, but for
    /// contrived graphs, for no others. It shares no code with the writer.
    pub fn fingerprint(&self) -> Vec<u64> {
        let mut colors = BTreeMap::<String, u64>::new();
        for _ in 0..self.triples.len().min(24) + 2 {
            let mut next = BTreeMap::<String, Vec<u64>>::new();
            for triple in &self.triples {
                let hash = Self::hash(triple, &colors);
                Self::nodes(triple, &mut |node, place| {
                    let mut hasher = DefaultHasher::new();
                    (hash, place).hash(&mut hasher);
                    next.entry(node.label().to_owned())
                        .or_default()
                        .push(hasher.finish());
                });
            }
            colors = next
                .into_iter()
                .map(|(node, mut hashes)| {
                    hashes.sort_unstable();
                    hashes.dedup();
                    let mut hasher = DefaultHasher::new();
                    hashes.hash(&mut hasher);
                    (node, hasher.finish())
                })
                .collect();
        }
        let mut hashes: Vec<_> = self
            .distinct()
            .iter()
            .map(|triple| Self::hash(triple, &colors))
            .collect();
        hashes.sort_unstable();
        hashes
    }

    fn distinct(&self) -> Vec<Triple> {
        let mut distinct = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for triple in &self.triples {
            if seen.insert(triple.clone()) {
                distinct.push(triple.clone());
            }
        }
        distinct
    }

    fn nodes(triple: &Triple, see: &mut dyn FnMut(&BlankNodeId<String>, u8)) {
        if let Subject::BlankNode(node) = triple.subject() {
            see(node, 0);
        }
        match triple.object() {
            Term::BlankNode(node) => see(node, 1),
            Term::Triple(nested) => Self::nodes(nested, &mut |node, at| see(node, at + 2)),
            _ => {}
        }
    }

    fn hash(triple: &Triple, colors: &BTreeMap<String, u64>) -> u64 {
        let color = |node: &BlankNodeId<String>| colors.get(node.label()).copied().unwrap_or(0);
        let mut hasher = DefaultHasher::new();
        match triple.subject() {
            Subject::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        triple.predicate().hash(&mut hasher);
        match triple.object() {
            Term::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            Term::Triple(nested) => (1, Self::hash(nested, colors)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        hasher.finish()
    }
}
