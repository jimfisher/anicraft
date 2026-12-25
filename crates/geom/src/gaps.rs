//! Closing outlines that have pieces missing.

use crate::Vec2;

/// Most open runs of one outline that are paired. The rest of an outline in more pieces is closed
/// run by run, so hostile artwork can't make the pairing slow.
const MAX_RUNS: usize = 64;
/// How often the pairs are gone over; each pass only ever makes the bridges shorter.
const MAX_PASSES: usize = 8;
/// A pairing has to save this much, in pixels, to be taken.
const SAVING: f32 = 0.01;

/// An outline with gaps comes as open runs, each from its first point to its last. For every run,
/// which one a straight line from its end leads to, so that those lines are short in all: itself
/// when the run is best closed on its own, another where the gap's other side is another run.
///
/// The result is a permutation, so following it from any run comes back to that run.
pub fn bridge(runs: &[(Vec2, Vec2)]) -> Vec<usize> {
    let mut next: Vec<usize> = (0..runs.len()).collect();
    let gap = |from: usize, to: usize| match (runs.get(from), runs.get(to)) {
        (Some((_, end)), Some((start, _))) => end.distance(*start),
        _ => f32::INFINITY,
    };
    let paired = runs.len().min(MAX_RUNS);
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for i in 0..paired {
            for j in i + 1..paired {
                let (Some(&a), Some(&b)) = (next.get(i), next.get(j)) else { continue };
                if gap(i, b) + gap(j, a) + SAVING < gap(i, a) + gap(j, b) {
                    next.swap(i, j);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(points: &[[f32; 4]]) -> Vec<(Vec2, Vec2)> {
        points.iter().map(|&[a, b, c, d]| (Vec2::new(a, b), Vec2::new(c, d))).collect()
    }

    #[test]
    fn runs_are_joined_across_their_gaps() {
        assert_eq!(bridge(&runs(&[[0.0, 1.0, 0.0, 0.0]])), [0], "one gap closes on itself");
        // A square in two halves, then in four sides, each a pixel apart at the corners.
        assert_eq!(bridge(&runs(&[[0.0, 0.0, 10.0, 9.0], [10.0, 10.0, 0.0, 1.0]])), [1, 0]);
        let sides = runs(&[[1.0, 0.0, 9.0, 0.0], [9.0, 10.0, 1.0, 10.0], [10.0, 1.0, 10.0, 9.0], [0.0, 9.0, 0.0, 1.0]]);
        assert_eq!(bridge(&sides), [2, 3, 1, 0]);
    }

    #[test]
    fn separate_shapes_with_a_side_missing_stay_separate() {
        // Two cups, open at the top, 2 px apart: the end of the first is nearer to the second's
        // start than to its own, but joining them would cost a line back over both.
        assert_eq!(bridge(&runs(&[[0.0, 0.0, 10.0, 0.0], [12.0, 0.0, 22.0, 0.0]])), [0, 1]);
    }

    #[test]
    fn any_runs_give_a_permutation() {
        let odd = [0.0, 3.0, f32::NAN, f32::INFINITY, -7.0];
        let many: Vec<_> = (0..500).map(|i| (Vec2::new(odd[i % 5], i as f32), Vec2::new(i as f32, odd[i % 3]))).collect();
        let mut next = bridge(&many);
        next.sort_unstable();
        assert!(next.into_iter().eq(0..many.len()));
    }
}
