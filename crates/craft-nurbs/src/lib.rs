//! Host-independent native NURBS objects and CPU rendering.
#![forbid(unsafe_code)]
pub use craft_nurbs_math::nurbs;
pub use craft_nurbs_math::{ControlPoint, NurbsCurve, NurbsError, NurbsPath, NurbsPaste, PasteAnchor, PasteMode};
pub use vectorcraft_color as color;
pub use vectorcraft_geom as geom;
pub use vectorcraft_pathops as pathops;
pub mod areas;
pub mod colored;
pub mod model;
pub mod prepare;
pub mod raster;
pub mod raster_parallel;
pub mod region;
pub mod sdf_meta;
pub use model::{NodeId, MeshQuad, LineCap, LineJoin};
