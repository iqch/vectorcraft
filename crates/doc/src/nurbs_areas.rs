//! VectorCraft adapters for the shared NURBS Areas model.
pub use craft_nurbs::areas::{Area, MaterialRef, RasterAssignment, MAX_AREAS, MAX_DIVIDERS, MAX_MATERIALS, raster_dimensions_valid};
pub type Areas = craft_nurbs::areas::Areas<crate::Appearance, crate::ImageObject>;
pub type Material = craft_nurbs::areas::Material<crate::ImageObject>;
impl craft_nurbs::areas::AreaAppearance for crate::Appearance {
    fn default_art() -> Self { Self::default_art() }
    fn transform_gradients(&mut self, xf: vectorcraft_geom::Affine) { crate::Appearance::transform_gradients(self, xf); }
}
impl craft_nurbs::areas::RasterResource for crate::ImageObject {
    fn key(&self) -> &str { &self.key }
    fn dimensions(&self) -> (u32, u32) { (self.width, self.height) }
    fn placement(&self) -> vectorcraft_geom::Affine { self.xf }
}
