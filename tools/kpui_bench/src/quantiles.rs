// @author kongweiguang
#![deny(unsafe_code)]

//! Deterministic nearest-rank percentile selection for benchmark sample windows.

/// Four reported nearest-rank percentiles, represented in the input unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quantiles {
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) p99: f64,
    pub(crate) p999: f64,
}

/// Sorts a copy of the samples and selects `ceil(p*N)-1` for each requested percentile.
pub(crate) fn nearest_rank_quantiles(samples: &[f64]) -> Result<Quantiles, String> {
    if samples.is_empty() {
        return Err("cannot compute nearest-rank quantiles from an empty sample set".to_owned());
    }
    if samples.iter().any(|sample| !sample.is_finite()) {
        return Err("quantile samples must all be finite".to_owned());
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    Ok(Quantiles {
        p50: select_rank(&sorted, 0.50),
        p95: select_rank(&sorted, 0.95),
        p99: select_rank(&sorted, 0.99),
        p999: select_rank(&sorted, 0.999),
    })
}

/// Applies the nearest-rank formula and clamps its one-based rank to the nonempty sample set.
fn select_rank(sorted: &[f64], percentile: f64) -> f64 {
    let rank = (percentile * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies nearest-rank selection is stable and follows the documented ceiling formula.
    #[test]
    fn nearest_rank_percentiles_select_expected_samples() {
        let values = [9.0, 1.0, 8.0, 2.0, 7.0, 3.0, 6.0, 4.0, 5.0];
        assert_eq!(
            nearest_rank_quantiles(&values),
            Ok(Quantiles {
                p50: 5.0,
                p95: 9.0,
                p99: 9.0,
                p999: 9.0
            })
        );
    }

    /// Verifies empty and non-finite inputs are rejected instead of producing unstable JSON.
    #[test]
    fn nearest_rank_rejects_empty_and_non_finite_inputs() {
        assert!(nearest_rank_quantiles(&[]).is_err());
        assert!(nearest_rank_quantiles(&[1.0, f64::NAN]).is_err());
    }
}
