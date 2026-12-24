//! [`Layout`] — the numbers and separators of the form.

/// The measures of canonical form 1.
pub(super) struct Layout;

impl Layout {
    /// Spaces per level.
    pub(super) const INDENT: usize = 4;
    /// The separators, which end a line or stand between two values.
    pub(super) const NEXT_PROPERTY: &'static str = " ;";
    pub(super) const NEXT_VALUE: &'static str = " ,";
    /// The longest line of several values. A column is one Unicode code
    /// point.
    const WIDTH: usize = 120;

    /// The columns left on a line from `column` on. A separator always counts,
    /// also where none is written, so that adding a line below another does
    /// not break that one.
    pub(super) const fn room(column: usize) -> usize {
        Self::WIDTH.saturating_sub(column + Self::NEXT_PROPERTY.len())
    }
}
