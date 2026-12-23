// @author kongweiguang

//! Validated executable affine records shared by scalar and future GPU consumers.

use crate::planner::SceneError;
use kpui_types::Affine2D;

/// Classification used to select a renderer's derivative-safe transform path.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransformClass {
    /// No geometric change.
    #[default]
    Identity,
    /// Translation only.
    Translate,
    /// Nonzero scale on the two coordinate axes without rotation or shear.
    AxisAlignedScale,
    /// Rotation or shear requiring a derivative-corrected antialiasing path.
    GeneralAffine,
}

/// Checked forward and inverse matrices used to execute a retained transform ID.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransformRecord {
    world_from_local: Affine2D,
    local_from_world: Affine2D,
    classification: TransformClass,
}

impl TransformRecord {
    /// Builds a finite, invertible transform and canonicalizes every signed zero.
    pub fn new(world_from_local: Affine2D) -> Result<Self, SceneError> {
        let mut coefficients = world_from_local.coeffs();
        for coefficient in &mut coefficients {
            if !coefficient.is_finite() {
                return Err(SceneError::NonFiniteTransform);
            }
            if *coefficient == 0.0 {
                *coefficient = 0.0;
            }
        }
        let world_from_local = Affine2D::from_coeffs(coefficients);
        let mut inverse = world_from_local
            .inverse()
            .ok_or(SceneError::SingularTransform)?
            .coeffs();
        for coefficient in &mut inverse {
            if *coefficient == 0.0 {
                *coefficient = 0.0;
            }
        }
        let [a, b, c, d, tx, ty] = coefficients;
        let classification = if a == 1.0 && b == 0.0 && c == 0.0 && d == 1.0 {
            if tx == 0.0 && ty == 0.0 {
                TransformClass::Identity
            } else {
                TransformClass::Translate
            }
        } else if b == 0.0 && c == 0.0 {
            TransformClass::AxisAlignedScale
        } else {
            TransformClass::GeneralAffine
        };
        Ok(Self {
            world_from_local,
            local_from_world: Affine2D::from_coeffs(inverse),
            classification,
        })
    }

    /// Returns the matrix mapping local points into world pixels.
    #[must_use]
    pub const fn world_from_local(self) -> Affine2D {
        self.world_from_local
    }

    /// Returns the matrix mapping world pixel centers into local coordinates.
    #[must_use]
    pub const fn local_from_world(self) -> Affine2D {
        self.local_from_world
    }

    /// Returns the checked transform classification.
    #[must_use]
    pub const fn classification(self) -> TransformClass {
        self.classification
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Canonicalizes negative zero while deriving the inverse and transform class.
    #[test]
    fn transform_record_normalizes_zero_and_classifies() {
        let record = TransformRecord::new(Affine2D::from_coeffs([1.0, -0.0, 0.0, 1.0, -0.0, 2.0]))
            .expect("finite translation is invertible");
        assert_eq!(record.classification(), TransformClass::Translate);
        assert_eq!(
            record.world_from_local().coeffs()[1].to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(
            record.world_from_local().coeffs()[4].to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(record.local_from_world().coeffs()[5], -2.0);
    }

    /// Rejects non-finite and singular transforms before they enter retained tables.
    #[test]
    fn transform_record_rejects_invalid_matrices() {
        assert_eq!(
            TransformRecord::new(Affine2D::from_coeffs([
                1.0,
                0.0,
                0.0,
                1.0,
                f32::INFINITY,
                0.0
            ])),
            Err(SceneError::NonFiniteTransform),
        );
        assert_eq!(
            TransformRecord::new(Affine2D::scale(0.0, 1.0)),
            Err(SceneError::SingularTransform),
        );
    }
}
