//! One statement, as it continues the one before.

use iri_namespace::NameSyntax;

use super::{TurtleEncoder, output::ItemOutput};
use crate::{
    RdfVersion, WriteError,
    view::{GraphView, IriView, ObjectView, SubjectView, TripleView},
    write_encoder::Encoder,
    write_group::{Join, NodeRef},
};

/// The parts of a statement that is being encoded.
struct Statement<'s, 'v> {
    graph: &'s GraphView<'v>,
    subject: &'s SubjectView<'v>,
    predicate: IriView<'v>,
    /// `None` starts an anonymous node.
    object: Option<&'s ObjectView<'v>>,
    /// The named graph and the subject, as the open statement knows them.
    graph_node: Option<NodeRef<'v>>,
    subject_node: NodeRef<'v>,
}

impl TurtleEncoder {
    /// Encode one statement and record it as the open one.
    #[inline(always)]
    pub(super) fn stage_statement(
        &mut self,
        syntax: NameSyntax,
        graph: &GraphView<'_>,
        triple: &TripleView<'_>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage(
            syntax,
            graph,
            &triple.subject,
            triple.predicate,
            Some(&triple.object),
            text,
        )
    }

    /// Encode a statement with `object`, or with a new anonymous node.
    #[inline(always)]
    pub(super) fn stage(
        &mut self,
        syntax: NameSyntax,
        graph: &GraphView<'_>,
        subject: &SubjectView<'_>,
        predicate: IriView<'_>,
        object: Option<&ObjectView<'_>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        let statement = Statement {
            graph,
            subject,
            predicate,
            object,
            graph_node: NodeRef::graph(graph),
            subject_node: NodeRef::subject(subject),
        };
        let join = self.group.join(
            statement.graph_node,
            statement.subject_node,
            predicate.as_str(),
        );
        let lead = match join {
            Join::Fresh => self.group.closing(),
            Join::Object | Join::Predicate | Join::Subject => join.separator(),
        };
        self.prefix_use.start_item(true);
        let mut output = ItemOutput::after(text);
        let encoded = self.encode(syntax, &statement, join, lead, &mut output);
        if self.prefix_use.needs_declarations() {
            return if self.prefix_use.is_deferred() {
                self.stage_deferred(syntax, &statement, join, encoded, &mut output)
            } else {
                self.stage_with_declarations(syntax, &statement, encoded, &mut output)
            };
        }
        output.keep_if(encoded)?;
        self.record(&statement, join);
        self.started = true;
        Ok(())
    }

    /// Encode `statement` again, after the declarations that it needs. They
    /// end the open statement and its graph block.
    #[cold]
    fn stage_with_declarations(
        &mut self,
        syntax: NameSyntax,
        statement: &Statement<'_, '_>,
        encoded: Result<(), WriteError>,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        let encoded = encoded.and_then(|()| {
            self.bind_generated();
            let declarations = self.prefix_use.declarations(&self.prefixes);
            let lead = format!("{}{declarations}", self.group.closing());
            self.encode(syntax, statement, Join::Fresh, &lead, output)
        });
        if encoded.is_err() {
            self.prefix_use.drop_needed();
            // They hold the prefixes that were not declared after all.
            self.clear_namespaces();
            return output.keep_if(encoded);
        }
        self.prefix_use.accept_needed();
        self.record(statement, Join::Fresh);
        self.started = true;
        Ok(())
    }

    /// Leave the declarations that `statement` needs to the header. It still
    /// continues the open one as `join`.
    #[cold]
    fn stage_deferred(
        &mut self,
        syntax: NameSyntax,
        statement: &Statement<'_, '_>,
        join: Join,
        encoded: Result<(), WriteError>,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        self.defer_declarations(encoded, output, |encoder, output| {
            let lead = match join {
                Join::Fresh => encoder.group.closing(),
                Join::Object | Join::Predicate | Join::Subject => join.separator(),
            };
            encoder.encode(syntax, statement, join, lead, output)
        })?;
        self.record(statement, join);
        self.started = true;
        Ok(())
    }

    /// Encode `statement` as the continuation `join` of the open one, after
    /// `lead`.
    #[inline(always)]
    fn encode(
        &mut self,
        syntax: NameSyntax,
        statement: &Statement<'_, '_>,
        join: Join,
        lead: &str,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        let nesting = self.triple_nesting;
        let mut encoder = self.start_item(syntax, lead, output)?;
        match join {
            Join::Object => {}
            Join::Predicate => {
                encoder.predicate(statement.predicate)?;
                encoder.push_byte(b' ')?;
            }
            Join::Subject | Join::Fresh => {
                if join == Join::Fresh {
                    encoder.graph(statement.graph)?;
                    if statement.graph_node.is_some() {
                        encoder.push("{ ")?;
                    }
                }
                encoder.subject(statement.subject)?;
                encoder.push_byte(b' ')?;
                encoder.predicate(statement.predicate)?;
                encoder.push_byte(b' ')?;
            }
        }
        encoder.object_or_anonymous(statement.object, nesting)
    }

    #[inline(always)]
    fn record(&mut self, statement: &Statement<'_, '_>, join: Join) {
        self.group.record(
            join,
            statement.graph_node,
            statement.subject_node,
            statement.predicate.as_str(),
        );
    }

    /// Start an item with `lead`: the text that ends or continues the open
    /// statement. The first item starts with what the document starts with.
    pub(super) fn start_item<'a>(
        &'a mut self,
        syntax: NameSyntax,
        lead: &str,
        output: &'a mut ItemOutput<'_>,
    ) -> Result<Encoder<'a>, WriteError> {
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        let mut encoder = if self.started {
            self.item_encoder(syntax, output)
        } else {
            self.first_encoder(syntax, output)?
        };
        encoder.push(lead)?;
        Ok(encoder)
    }

    /// Start the first item with the version announcement and the opening
    /// declarations.
    #[cold]
    fn first_encoder<'a>(
        &'a mut self,
        syntax: NameSyntax,
        output: &'a mut ItemOutput<'_>,
    ) -> Result<Encoder<'a>, WriteError> {
        if self.prefix_use.is_deferred() {
            return Ok(self.item_encoder(syntax, output));
        }
        let announce = self.announces_version && self.version == RdfVersion::V12;
        let opening = self.opening.clone();
        let mut encoder = self.item_encoder(syntax, output);
        if announce {
            encoder.push(Self::VERSION_LINE)?;
        }
        encoder.end = encoder.end.saturating_add(opening.len());
        encoder.push(&opening)?;
        Ok(encoder)
    }

    /// An encoder of an empty item.
    pub(super) fn item_encoder<'a>(
        &'a mut self,
        syntax: NameSyntax,
        output: &'a mut ItemOutput<'_>,
    ) -> Encoder<'a> {
        let limit = self.limits.item_bytes.get();
        let output = output.restart();
        Encoder {
            scope: &self.scope,
            prefixes: &self.prefixes,
            prefix_use: &mut self.prefix_use,
            namespaces: match syntax {
                NameSyntax::TriG => &mut self.trig_namespaces,
                _ => &mut self.namespaces,
            },
            version: self.version,
            literals: self.literals,
            labels: self.labels,
            limit,
            end: output.len().saturating_add(limit),
            output,
        }
    }
}
