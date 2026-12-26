//! Reads, orders and writes documents.

use {
    iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap, PrefixResolver, PrefixSource},
    iri_rfc3987::{Iri, IriRef},
    rdf_canonical_form::{
        Comment, DocumentOrder, DocumentPlace, OrderedGraph, OrderingLimits, OrderingStage,
        SubjectTree,
    },
    rdf_structural_model::{BlankNodeId, DatasetItem, Subject, Term, Triple},
    rdf_turtle_codec::{
        Comments, DocumentWriter, PrefixComments, RdfVersion, ReadLimits, StartComments, Syntax,
        TurtleReader,
    },
    sort_governor::{SorterConfig, SorterHandle, StaticPressure},
    std::{
        collections::{BTreeMap, hash_map::DefaultHasher},
        hash::{Hash, Hasher},
        num::NonZeroUsize,
        sync::Arc,
    },
    tokio::io::AsyncRead,
};

/// The statements and prefixes of a document.
#[derive(Clone)]
pub struct Document {
    pub triples: Vec<Triple>,
    pub prefixes: Vec<(String, String)>,
    pub comments: Comments,
    pub notes: Vec<(DocumentPlace, Comment)>,
}

impl Document {
    pub async fn read(source: &str) -> Self {
        Self::read_with_base(source, "http://base.example/doc").await
    }

    pub async fn read_with_base(source: &str, base: &str) -> Self {
        Self::read_from(source, source.as_bytes(), base).await
    }

    pub async fn read_from(source: &str, input: impl AsyncRead + Unpin, base: &str) -> Self {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let limits = ReadLimits {
            token_bytes: NonZeroUsize::new(1024 * 1024).unwrap(),
            prefixes: 256,
        };
        let scope = iri("urn:document");
        let mut reader = TurtleReader::new(input, Syntax::Turtle, RdfVersion::V12, scope, limits)
            .with_nesting_limit(4096)
            .with_comments(NonZeroUsize::new(1024 * 1024).unwrap())
            .with_base(iri(base))
            .unwrap();
        let (mut triples, mut notes) = (Vec::new(), Vec::new());
        loop {
            let item = reader.next_item().await;
            notes.append(&mut reader.take_comments());
            match item {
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
            notes,
            triples,
        }
    }

    /// The document in form 1, with the prefixes it uses in block order.
    pub async fn form_1(&self) -> String {
        let mut graph = self.order().await;
        let trees = Self::subjects(&mut graph).await;
        let (_, text) = self.commented(&trees, graph.take_stray_comments());
        text
    }

    /// The subjects in the order of form 1.
    pub async fn trees(&self) -> Vec<SubjectTree> {
        Self::subjects(&mut self.order().await).await
    }

    async fn order(&self) -> OrderedGraph {
        let sorter = SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        );
        let depth = NonZeroUsize::new(OrderingLimits::MAX_DEPTH).unwrap();
        let limits = OrderingLimits::default().with_depth(depth);
        let mut stage = OrderingStage::open(sorter, DocumentOrder::Form1, limits)
            .await
            .unwrap();
        for triple in &self.triples {
            stage.insert(triple.clone()).await.unwrap();
        }
        for (place, comment) in &self.notes {
            if let DocumentPlace::Graph(place) = place {
                let place = (**place).clone();
                stage.comment(place, comment.clone()).await.unwrap();
            }
        }
        stage.finish().await.unwrap()
    }

    async fn subjects(graph: &mut OrderedGraph) -> Vec<SubjectTree> {
        let mut trees = Vec::new();
        while let Some(tree) = graph.next_subject().await.unwrap() {
            trees.push(tree);
        }
        trees
    }

    pub fn write(&self, trees: &[SubjectTree]) -> String {
        self.commented(trees, Vec::new()).1
    }

    /// The document with all comments, and how many of them were written.
    pub fn commented(&self, trees: &[SubjectTree], stray: Vec<Comment>) -> (u64, String) {
        let mut versions = self.triples.iter().map(RdfVersion::of_triple);
        let version = if versions.any(|version| version == RdfVersion::V12) {
            RdfVersion::V12
        } else {
            RdfVersion::V11
        };
        let prefixes = self.used_prefixes();
        let mut writer = DocumentWriter::new(&prefixes, version);
        for tree in trees {
            writer.subject(tree).unwrap();
        }
        let mut prefix_comments = PrefixComments::new();
        let (mut start, mut end) = (Vec::new(), stray);
        for (place, comment) in &self.notes {
            let comment = comment.clone();
            match place {
                DocumentPlace::Start => start.push(comment),
                DocumentPlace::End => end.push(comment),
                DocumentPlace::Prefix(namespace) => {
                    prefix_comments.add_above(namespace.clone(), comment);
                }
                DocumentPlace::PrefixLine(namespace) => {
                    prefix_comments.add_line(namespace.clone(), comment);
                }
                DocumentPlace::Graph(_) => {}
                other => panic!("Turtle has no named graphs: {other:?}"),
            }
        }
        for comment in &end {
            writer.comment_at_end(comment);
        }
        let body = writer.take();
        let unused = prefix_comments.take_unused(&writer);
        let header = writer.header_with_comments(None, &prefix_comments);
        let mut top = StartComments::new();
        let mut text: String = start.iter().map(|comment| top.add(comment)).collect();
        text += &top.add_unused(&unused);
        text += top.end(&header, !body.is_empty());
        text += &header;
        text += &body;
        let count = writer.comments() + top.comments();
        assert_eq!(count, self.notes.len() as u64, "{text}");
        assert_eq!(count, self.comments.count(), "{text}");
        (count, text)
    }

    fn used_prefixes(&self) -> PrefixMap {
        let mut resolver = PrefixResolver::new();
        for (label, namespace) in &self.prefixes {
            let label = PrefixLabel::try_new(label.clone()).unwrap();
            let namespace = IriRef::parse_owned(namespace.clone()).unwrap();
            resolver.declare(PrefixSource::Document, PrefixBinding::new(label, namespace));
        }
        for triple in &self.triples {
            DocumentWriter::names(triple, &mut |_, iri| {
                let _ = resolver.offer_for(iri);
            });
        }
        resolver.resolve().to_prefix_map()
    }

    /// Equal for graphs that differ in blank node labels alone, and, but for
    /// contrived graphs, for no others. It shares no code with the writer.
    pub fn fingerprint(&self) -> Vec<u64> {
        let mut colors = BTreeMap::<String, u64>::new();
        for _ in 0..self.distinct().len().min(24) + 2 {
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
