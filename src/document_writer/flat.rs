//! Values that fit on one line.

use rdf_canonical_form::{NodeId, SubjectTree, Value};

use super::{DocumentError, DocumentWriter, comments::Commented, layout::Layout, text::Text};

impl DocumentWriter<'_> {
    /// The values on one line, if they fit in `room` columns.
    pub(super) fn flat_values(
        &mut self,
        tree: &SubjectTree,
        values: &[Value],
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        if values.iter().any(|value| !tree.above(value).is_empty()) {
            return Ok(None);
        }
        let mut line = String::new();
        let mut left = room;
        for (at, value) in values.iter().enumerate() {
            if at > 0 {
                let separator = [Layout::NEXT_VALUE, " "].concat();
                let Some(rest) = left.checked_sub(separator.len()) else {
                    return Ok(None);
                };
                line.push_str(&separator);
                left = rest;
            }
            let Some(flat) = self.flat_value(tree, value, left)? else {
                return Ok(None);
            };
            left -= Text::columns(&flat);
            line.push_str(&flat);
        }
        Ok(Some(line))
    }

    /// A value on one line, if it fits in `room` columns. A blank node with
    /// several properties never does. This calls itself for nested nodes, but
    /// each of them takes columns, so not often.
    pub(super) fn flat_value(
        &mut self,
        tree: &SubjectTree,
        value: &Value,
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        let flat = match value {
            Value::Node(node) => match self.flat_node(tree, *node, room)? {
                Some(flat) => flat,
                None => return Ok(None),
            },
            _ => self.terms.value(value)?,
        };
        let fits = !flat.contains('\n') && Text::columns(&flat) <= room;
        Ok(fits.then_some(flat))
    }

    fn flat_node(
        &mut self,
        tree: &SubjectTree,
        node: NodeId,
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        if let Some(Ok(members)) = tree.collection(node) {
            let has_above = |member: &&Value| !tree.above(member).is_empty();
            if tree.collection_comments(node).is_some() || members.iter().any(has_above) {
                return Ok(None);
            }
            let mut line = String::from("(");
            let Some(mut left) = room.checked_sub("( )".len()) else {
                return Ok(None);
            };
            for member in members {
                let Some(rest) = left.checked_sub(" ".len()) else {
                    return Ok(None);
                };
                let Some(flat) = self.flat_value(tree, member, rest)? else {
                    return Ok(None);
                };
                left = rest - Text::columns(&flat);
                line.push(' ');
                line.push_str(&flat);
            }
            line.push_str(" )");
            return Ok(Some(line));
        }
        if tree.has_inside(node) {
            return Ok(None);
        }
        match tree.properties(node) {
            [] => Ok(Some("[]".to_owned())),
            [property] => {
                let verb = self.terms.verb(property.predicate());
                let Some(left) = room.checked_sub(Text::columns(&verb) + "[   ]".len()) else {
                    return Ok(None);
                };
                let values = self.flat_values(tree, property.values(), left)?;
                Ok(values.map(|values| format!("[ {verb} {values} ]")))
            }
            _ => Ok(None),
        }
    }
}
