//! Reads, orders and writes datasets.

use {
    iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap, PrefixResolver, PrefixSource},
    iri_rfc3987::{Iri, IriRef},
    rdf_canonical_form::{Comment, DocumentPlace, OrderedGraph, OrderingLimits, OrderingStage},
    rdf_structural_model::{DatasetItem, GraphName},
    rdf_turtle_codec::{
        DocumentWriter, PrefixComments, RdfVersion, ReadLimits, StartComments, Syntax, TurtleReader,
    },
    sort_governor::{SorterConfig, SorterHandle, StaticPressure},
    std::{collections::HashSet, num::NonZeroUsize, sync::Arc},
};

/// A TriG document.
pub struct Dataset {
    items: Vec<DatasetItem>,
    prefixes: PrefixMap,
    version: RdfVersion,
    notes: Vec<(DocumentPlace, Comment)>,
}

impl Dataset {
    pub async fn read(source: &str) -> Self {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let bytes = NonZeroUsize::new(1024 * 1024).unwrap();
        let limits = ReadLimits {
            token_bytes: bytes,
            prefixes: 256,
        };
        let input = source.as_bytes();
        let scope = iri("urn:document");
        let mut reader = TurtleReader::new(input, Syntax::TriG, RdfVersion::V12, scope, limits)
            .with_comments(bytes);
        let (mut items, mut notes) = (Vec::new(), Vec::new());
        loop {
            let item = reader.next_item().await;
            notes.append(&mut reader.take_comments());
            match item {
                Ok(Some(item)) => items.push(item),
                Ok(None) => break,
                Err(error) => panic!("{error} at {:?} in\n{source}", reader.error_position()),
            }
        }
        assert_eq!(reader.comments().count(), notes.len() as u64, "{source}");
        let mut resolver = PrefixResolver::new();
        for (label, namespace) in reader.prefixes() {
            let label = PrefixLabel::try_new(label.to_owned()).unwrap();
            let namespace = IriRef::parse_owned(namespace.to_owned()).unwrap();
            resolver.declare(PrefixSource::Document, PrefixBinding::new(label, namespace));
        }
        let mut version = RdfVersion::V11;
        for item in &items {
            let graph = match item {
                DatasetItem::Quad(quad) => {
                    DocumentWriter::names(quad.triple(), &mut |_, iri| {
                        let _ = resolver.offer_for(iri);
                    });
                    if RdfVersion::of_triple(quad.triple()) == RdfVersion::V12 {
                        version = RdfVersion::V12;
                    }
                    quad.graph()
                }
                DatasetItem::Graph(graph) => graph,
            };
            if let GraphName::Iri(iri) = graph {
                let _ = resolver.offer_for(iri);
            }
        }
        Self {
            prefixes: resolver.resolve().to_prefix_map(),
            items,
            version,
            notes,
        }
    }

    /// The number of comments, of distinct statements and of named graphs.
    pub fn size(&self) -> (usize, usize, usize) {
        let mut quads = HashSet::new();
        let mut graphs = HashSet::new();
        for item in &self.items {
            match item {
                DatasetItem::Quad(quad) => {
                    quads.insert(quad.clone());
                }
                DatasetItem::Graph(GraphName::Default) => {}
                DatasetItem::Graph(graph) => {
                    graphs.insert(graph.clone());
                }
            }
        }
        (self.notes.len(), quads.len(), graphs.len())
    }

    async fn order(&self) -> OrderedGraph {
        let sorter = SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        );
        let limits = OrderingLimits::default();
        let mut stage = OrderingStage::open_dataset(sorter, limits).await.unwrap();
        for item in &self.items {
            match item {
                DatasetItem::Quad(quad) => stage.insert_quad(quad.clone()).await.unwrap(),
                DatasetItem::Graph(graph) => stage.declare_graph(graph.clone()).await.unwrap(),
            }
        }
        for (place, comment) in self.notes.iter().cloned() {
            match place {
                DocumentPlace::Graph(place) => stage.comment(*place, comment).await.unwrap(),
                DocumentPlace::InGraph(name, place) => {
                    let graph = match *name {
                        rdf_structural_model::Subject::Iri(iri) => GraphName::Iri(iri),
                        rdf_structural_model::Subject::BlankNode(node) => {
                            GraphName::BlankNode(node)
                        }
                        rdf_structural_model::Subject::Extension(never) => match never {},
                    };
                    stage.comment_in(graph, *place, comment).await.unwrap();
                }
                DocumentPlace::OfGraph(name, place) => {
                    stage.graph_comment(*name, place, comment).await.unwrap();
                }
                _ => {}
            }
        }
        stage.finish().await.unwrap()
    }

    /// The document in form 1, with all its comments.
    pub async fn form_1(&self) -> String {
        let mut graph = self.order().await;
        let mut writer = DocumentWriter::new(&self.prefixes, self.version);
        while let Some(tree) = graph.next_subject().await.unwrap() {
            writer.subject(&tree).unwrap();
        }
        let mut end = graph.take_stray_comments();
        while let Some(block) = graph.next_graph().await.unwrap() {
            writer.begin_graph(&block);
            while let Some(tree) = graph.next_subject().await.unwrap() {
                writer.subject(&tree).unwrap();
            }
            for comment in graph.take_stray_comments() {
                writer.comment_at_end(&comment);
            }
            writer.end_graph(&block);
        }
        let mut prefixes = PrefixComments::new();
        let mut top = StartComments::new();
        let mut text = String::new();
        for (place, comment) in self.notes.iter().cloned() {
            match place {
                DocumentPlace::Start => text += &top.add(&comment),
                DocumentPlace::End => end.push(comment),
                DocumentPlace::Prefix(namespace) => prefixes.add_above(namespace, comment),
                DocumentPlace::PrefixLine(namespace) => prefixes.add_line(namespace, comment),
                _ => {}
            }
        }
        for comment in &end {
            writer.comment_at_end(comment);
        }
        let body = writer.take();
        text += &top.add_unused(&prefixes.take_unused(&writer));
        let header = writer.header_with_comments(None, &prefixes);
        text += top.end(&header, !body.is_empty());
        text += &header;
        text += &body;
        let written = writer.comments() + top.comments();
        assert_eq!(written, self.notes.len() as u64, "{text}");
        text
    }
}
