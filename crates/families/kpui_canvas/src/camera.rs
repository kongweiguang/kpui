// @author kongweiguang

//! Uniform content-space camera transforms for retained canvas paths.

use kpui_render::CanvasError;
use kpui_types::{Affine2D, Point, Px, Rect, Size};

/// A uniform zoom and screen-space pan transform for canvas content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasCamera {
    transform: Affine2D,
    min_zoom: f32,
    max_zoom: f32,
}

impl Default for CanvasCamera {
    /// Creates the default camera with a unit zoom and standard zoom limits.
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasCamera {
    /// Creates a camera at unit zoom with default limits of `0.05..=64.0`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            transform: Affine2D::IDENTITY,
            min_zoom: 0.05,
            max_zoom: 64.0,
        }
    }

    /// Sets finite positive zoom limits and clamps the current zoom into that range.
    pub fn with_zoom_limits(mut self, min_zoom: f32, max_zoom: f32) -> Result<Self, CanvasError> {
        if !min_zoom.is_finite() || !max_zoom.is_finite() || min_zoom <= 0.0 || max_zoom < min_zoom
        {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.min_zoom = min_zoom;
        self.max_zoom = max_zoom;
        let zoom = self.zoom().clamp(min_zoom, max_zoom);
        self.set_zoom_about_origin(zoom)?;
        Ok(self)
    }

    /// Moves content by finite screen-pixel deltas.
    pub fn pan(&mut self, dx_px: f32, dy_px: f32) -> Result<(), CanvasError> {
        if !dx_px.is_finite() || !dy_px.is_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        let [scale_x, shear_y, shear_x, scale_y, tx, ty] = self.transform.coeffs();
        let next_x = tx + dx_px;
        let next_y = ty + dy_px;
        if !next_x.is_finite() || !next_y.is_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.transform =
            Affine2D::from_coeffs([scale_x, shear_y, shear_x, scale_y, next_x, next_y]);
        self.transform
            .is_finite()
            .then_some(())
            .ok_or(CanvasError::NonFiniteGeometry)
    }

    /// Zooms around a screen point while preserving its world-space anchor.
    pub fn zoom_at(&mut self, screen_point: Point<Px>, factor: f32) -> Result<(), CanvasError> {
        if !point_is_finite(screen_point) || !factor.is_finite() || factor <= 0.0 {
            return Err(CanvasError::NonFiniteGeometry);
        }
        let world_anchor = self
            .screen_to_world(screen_point)
            .ok_or(CanvasError::NonFiniteGeometry)?;
        let requested = f64::from(self.zoom()) * f64::from(factor);
        let zoom = requested.clamp(f64::from(self.min_zoom), f64::from(self.max_zoom)) as f32;
        self.set_zoom_around(zoom, world_anchor, screen_point)
    }

    /// Projects a world-space point through the current camera transform.
    #[must_use]
    pub fn world_to_screen(&self, point: Point<Px>) -> Point<Px> {
        self.transform.transform_point(point)
    }

    /// Maps a screen-space point back to world coordinates when inversion is finite.
    #[must_use]
    pub fn screen_to_world(&self, point: Point<Px>) -> Option<Point<Px>> {
        if !point_is_finite(point) {
            return None;
        }
        let inverse = self.inverse_transform()?;
        let world = inverse.transform_point(point);
        point_is_finite(world).then_some(world)
    }

    /// Returns the world-to-screen affine transform.
    #[must_use]
    pub const fn transform(&self) -> Affine2D {
        self.transform
    }

    /// Returns the uniform zoom factor.
    #[must_use]
    pub const fn zoom(&self) -> f32 {
        self.transform.0[0]
    }

    /// Computes the world-space AABB visible in a zero-origin screen viewport.
    #[must_use]
    pub fn visible_world_bounds(&self, viewport: Size<Px>) -> Option<Rect<Px>> {
        if !viewport.width.0.is_finite()
            || !viewport.height.0.is_finite()
            || viewport.width.0 < 0.0
            || viewport.height.0 < 0.0
        {
            return None;
        }
        let inverse = self.inverse_transform()?;
        let corners = [
            inverse.transform_point(Point::new(Px(0.0), Px(0.0))),
            inverse.transform_point(Point::new(viewport.width, Px(0.0))),
            inverse.transform_point(Point::new(Px(0.0), viewport.height)),
            inverse.transform_point(Point::new(viewport.width, viewport.height)),
        ];
        if corners.iter().any(|point| !point_is_finite(*point)) {
            return None;
        }
        let min_x = corners
            .iter()
            .map(|point| point.x.0)
            .fold(f32::INFINITY, f32::min);
        let min_y = corners
            .iter()
            .map(|point| point.y.0)
            .fold(f32::INFINITY, f32::min);
        let max_x = corners
            .iter()
            .map(|point| point.x.0)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = corners
            .iter()
            .map(|point| point.y.0)
            .fold(f32::NEG_INFINITY, f32::max);
        let bounds = Rect::from_xywh(min_x, min_y, max_x - min_x, max_y - min_y);
        bounds.is_valid_finite().then_some(bounds)
    }

    /// Changes scale while preserving the selected world and screen anchor pair.
    fn set_zoom_around(
        &mut self,
        zoom: f32,
        world_anchor: Point<Px>,
        screen_anchor: Point<Px>,
    ) -> Result<(), CanvasError> {
        let tx = f64::from(screen_anchor.x.0) - f64::from(zoom) * f64::from(world_anchor.x.0);
        let ty = f64::from(screen_anchor.y.0) - f64::from(zoom) * f64::from(world_anchor.y.0);
        let next_tx = tx as f32;
        let next_ty = ty as f32;
        if !zoom.is_finite() || !next_tx.is_finite() || !next_ty.is_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        let transform = Affine2D::from_coeffs([zoom, 0.0, 0.0, zoom, next_tx, next_ty]);
        if !transform.is_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.transform = transform;
        Ok(())
    }

    /// Clamps scale without changing the current screen-space pan.
    fn set_zoom_about_origin(&mut self, zoom: f32) -> Result<(), CanvasError> {
        if !zoom.is_finite() || zoom <= 0.0 {
            return Err(CanvasError::NonFiniteGeometry);
        }
        let [_, _, _, _, tx, ty] = self.transform.coeffs();
        let transform = Affine2D::from_coeffs([zoom, 0.0, 0.0, zoom, tx, ty]);
        if !transform.is_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.transform = transform;
        Ok(())
    }

    /// Uses the shared inverse first and a checked uniform-scale fallback near its singularity cutoff.
    fn inverse_transform(&self) -> Option<Affine2D> {
        if !self.transform.is_finite() {
            return None;
        }
        if let Some(inverse) = self.transform.inverse() {
            return Some(inverse);
        }
        let [zoom, _, _, _, tx, ty] = self.transform.coeffs();
        if zoom <= 0.0 {
            return None;
        }
        let reciprocal = 1.0 / f64::from(zoom);
        let inverse = Affine2D::from_coeffs([
            reciprocal as f32,
            0.0,
            0.0,
            reciprocal as f32,
            (-f64::from(tx) * reciprocal) as f32,
            (-f64::from(ty) * reciprocal) as f32,
        ]);
        inverse.is_finite().then_some(inverse)
    }
}

/// Checks both components of a logical point before affine arithmetic.
fn point_is_finite(point: Point<Px>) -> bool {
    point.x.0.is_finite() && point.y.0.is_finite()
}
