//! Size targeting without re-rendering the picture. The model only proposes
//! candidates; each accepted byte buffer has actually been encoded and measured.
#[path = "size_model.rs"]
mod size_model;
use size_model::{BYTES_PER_PIXEL, QUALITY, RELATIVE_TO_85};

const MIN_Q: u8 = 1;
const MAX_Q: u8 = 99;
const MAX_ATTEMPTS: usize = 8;
const TARGET_FRACTION: f64 = 0.98;

pub(super) struct Selected {
    pub quality: u8,
    pub bytes: Vec<u8>,
}

pub(super) struct Outcome {
    pub best: Option<Selected>,
    pub attempts: usize,
    pub smallest: Option<usize>,
}

// Interpolate the learned log-size curve. Below Q50 the slope is only an
// extrapolation, not training evidence; real measurements and bounds win.
fn curve(q: u8, values: &[f64; 14]) -> f64 {
    let i = QUALITY
        .windows(2)
        .position(|pair| q <= pair[1])
        .unwrap_or(QUALITY.len() - 2);
    let t = (f64::from(q) - f64::from(QUALITY[i])) / f64::from(QUALITY[i + 1] - QUALITY[i]);
    values[i].ln() * (1.0 - t) + values[i + 1].ln() * t
}

fn prediction(q: u8, pixels: u64, seen: &[Option<usize>; 100]) -> f64 {
    let left = (MIN_Q..=q).rev().find(|&k| seen[usize::from(k)].is_some());
    let right = (q..=MAX_Q).find(|&k| seen[usize::from(k)].is_some());
    let (Some(a), Some(b)) = (left.or(right), right.or(left)) else {
        return (curve(q, &BYTES_PER_PIXEL) + (pixels.max(1) as f64).ln()).exp();
    };
    let correction =
        |k: u8| (seen[usize::from(k)].unwrap().max(1) as f64).ln() - curve(k, &RELATIVE_TO_85);
    let t = if a == b {
        0.0
    } else {
        (f64::from(q) - f64::from(a)) / f64::from(b - a)
    };
    (curve(q, &RELATIVE_TO_85) + correction(a) * (1.0 - t) + correction(b) * t).exp()
}

/// Usually increasing size with quality, but not guaranteed. Stop at a
/// near-full valid buffer, adjacent bounds, or a bounded number of encodes.
/// If no trial fits, probe Q1 before giving up. No unmeasured prediction can
/// ever be returned. This is not exhaustive optimization of all 99 levels.
pub(super) fn search<E>(
    pixels: u64,
    limit: u64,
    mut encode: impl FnMut(u8) -> Result<Vec<u8>, E>,
) -> Result<Outcome, E> {
    let mut seen: [Option<usize>; 100] = [None; 100];
    let mut best: Option<Selected> = None;
    let mut attempts = 0;
    let mut smallest = None;
    while attempts < MAX_ATTEMPTS {
        let lower = best.as_ref().map_or(0, |b| b.quality);
        if best.as_ref().is_some_and(|b| {
            b.quality == MAX_Q || b.bytes.len() as f64 >= limit as f64 * TARGET_FRACTION
        }) {
            break;
        }
        let upper = ((lower + 1)..=MAX_Q)
            .find(|&q| seen[usize::from(q)].is_some_and(|n| n as u64 > limit))
            .unwrap_or(MAX_Q + 1);
        let from = (lower + 1).max(MIN_Q);
        if from >= upper {
            break;
        }
        let candidates = from..upper;
        let proposed = if attempts + 1 == MAX_ATTEMPTS && best.is_none() {
            MIN_Q
        } else {
            candidates
                .clone()
                .rev()
                .find(|&q| {
                    seen[usize::from(q)].is_none() && prediction(q, pixels, &seen) <= limit as f64
                })
                .or_else(|| candidates.clone().find(|&q| seen[usize::from(q)].is_none()))
                .unwrap_or(0)
        };
        // A very different image/backend can defeat the reference curve.
        // Fall back to interval halving if repeated predictions only nibble
        // at a wide interval; preserve a last probe at Q1 for no-fit cases.
        let q = if attempts >= 2
            && upper - from > 8
            && proposed != MIN_Q
            && (best.is_none() || attempts >= 4)
        {
            from + (upper - from - 1) / 2
        } else {
            proposed
        };
        if q == 0 || seen[usize::from(q)].is_some() {
            break;
        }
        let bytes = encode(q)?;
        let size = bytes.len();
        seen[usize::from(q)] = Some(size);
        attempts += 1;
        smallest = Some(smallest.map_or(size, |n: usize| n.min(size)));
        if size as u64 <= limit && best.as_ref().is_none_or(|b| q > b.quality) {
            best = Some(Selected { quality: q, bytes });
        }
    }
    Ok(Outcome {
        best,
        attempts,
        smallest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    #[test]
    fn dw9_size_curve_positive_and_increasing() {
        for values in [&BYTES_PER_PIXEL, &RELATIVE_TO_85] {
            for q in 2..=MAX_Q {
                assert!(curve(q, values) > curve(q - 1, values));
            }
        }
    }

    #[test]
    fn dw9_size_search_never_returns_over_limit_or_unmeasured() {
        // Deterministic non-monotone and monotone cases; no random dependency.
        for seed in 0..127usize {
            for cap in [1, 150, 500, 1400, 3000] {
                let mut measured = Vec::new();
                let result = search(1000, cap, |q| {
                    let size = 100 + usize::from(q) * 10 + (usize::from(q) * seed) % 400;
                    measured.push((q, size));
                    Ok::<_, Infallible>(vec![0; size])
                })
                .unwrap();
                assert!(result.attempts <= MAX_ATTEMPTS);
                assert_eq!(measured.len(), result.attempts);
                assert_eq!(result.smallest, measured.iter().map(|&(_, n)| n).min());
                if let Some(best) = result.best {
                    assert!(best.bytes.len() as u64 <= cap);
                    assert!(measured.contains(&(best.quality, best.bytes.len())));
                    assert!(
                        measured
                            .iter()
                            .all(|&(q, n)| n as u64 > cap || q <= best.quality)
                    );
                } else {
                    assert!(measured.iter().any(|&(q, _)| q == MIN_Q));
                    assert!(measured.iter().all(|&(_, n)| n as u64 > cap));
                }
            }
        }
    }

    #[test]
    fn dw9_size_search_reaches_intermediate_quality() {
        let result = search(1000, 830, |q| {
            Ok::<_, Infallible>(vec![0; usize::from(q) * 10])
        })
        .unwrap();
        let best = result.best.unwrap();
        assert!(best.quality >= 81 && best.quality <= 83);
        assert!(best.bytes.len() <= 830);
    }

    #[test]
    fn dw9_size_search_propagates_encoder_errors() {
        assert!(search(1000, 100, |_| Err::<Vec<u8>, _>("encoder error")).is_err());
    }
}
