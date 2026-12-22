// @author kongweiguang

//! Reusable conformance checks for third-party layout algorithms.

use super::{ArrangeCtx, LayoutAlgorithm, MeasureCtx};
use crate::{Constraints, LayoutError};
use kpui_types::{Px, ScaleFactor, Size};

/// One deterministic input case for checking custom measure and arrange contracts.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct LayoutConformanceCase {
    children: Vec<Size<Px>>,
    constraints: Constraints,
    assigned: Size<Px>,
}

impl LayoutConformanceCase {
    /// Creates a conformance case with an explicit child snapshot and assigned parent size.
    #[must_use]
    pub fn new(children: Vec<Size<Px>>, constraints: Constraints, assigned: Size<Px>) -> Self {
        Self {
            children,
            constraints,
            assigned,
        }
    }
}

/// Runs shared bounds, completeness, uniqueness, and finite-geometry checks for an algorithm.
pub fn run_layout_algorithm_conformance<A: LayoutAlgorithm>(
    algorithm: &A,
    cases: &[LayoutConformanceCase],
    scale_factor: ScaleFactor,
) -> Result<(), LayoutError> {
    for case in cases {
        verify_measure(algorithm, case, scale_factor)?;
        verify_arrange(algorithm, case, scale_factor)?;
    }
    Ok(())
}

/// Rejects successful measurements outside the case's exact input constraints.
fn verify_measure<A: LayoutAlgorithm>(
    algorithm: &A,
    case: &LayoutConformanceCase,
    scale_factor: ScaleFactor,
) -> Result<(), LayoutError> {
    let mut context = MeasureCtx::new(&case.children, scale_factor);
    let measured = algorithm.measure(&mut context, case.constraints)?;
    let size = measured.size();
    if size.width.0 < case.constraints.min().width.0
        || size.height.0 < case.constraints.min().height.0
        || size.width.0 > case.constraints.max().width.0
        || size.height.0 > case.constraints.max().height.0
        || !size.width.0.is_finite()
        || !size.height.0.is_finite()
    {
        return Err(LayoutError::InvalidCustomOutput);
    }
    Ok(())
}

/// Rejects incomplete or invalid placements after the custom arrange pass.
fn verify_arrange<A: LayoutAlgorithm>(
    algorithm: &A,
    case: &LayoutConformanceCase,
    scale_factor: ScaleFactor,
) -> Result<(), LayoutError> {
    let mut context = ArrangeCtx::new(case.children.len(), scale_factor);
    algorithm.arrange(&mut context, case.assigned)?;
    if context.placements().iter().any(Option::is_none) {
        return Err(LayoutError::InvalidCustomOutput);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Incomplete;

    impl LayoutAlgorithm for Incomplete {
        fn measure(
            &self,
            _context: &mut MeasureCtx<'_>,
            _constraints: Constraints,
        ) -> Result<crate::MeasuredSize, LayoutError> {
            crate::MeasuredSize::new(Size::new(Px(10.0), Px(10.0)), None)
        }

        fn arrange(
            &self,
            context: &mut ArrangeCtx,
            _assigned: Size<Px>,
        ) -> Result<(), LayoutError> {
            context.place_child_at(
                0,
                kpui_types::Point::new(Px(0.0), Px(0.0)),
                Size::new(Px(1.0), Px(1.0)),
            )
        }
    }

    #[test]
    fn conformance_rejects_missing_child_placements() {
        let constraints = Constraints::tight(Size::new(Px(10.0), Px(10.0))).unwrap();
        let case = LayoutConformanceCase::new(
            vec![Size::new(Px(1.0), Px(1.0)), Size::new(Px(1.0), Px(1.0))],
            constraints,
            Size::new(Px(10.0), Px(10.0)),
        );
        assert_eq!(
            run_layout_algorithm_conformance(&Incomplete, &[case], ScaleFactor::STANDARD_1X),
            Err(LayoutError::InvalidCustomOutput)
        );
    }
}
