//! Native NURBS geometry and editing.
#![forbid(unsafe_code)]
pub mod nurbs;
pub use nurbs::{ControlPoint, NurbsCurve, NurbsError, NurbsPath, NurbsPaste, PasteAnchor, PasteMode};
