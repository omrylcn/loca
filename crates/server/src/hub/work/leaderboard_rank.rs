//! A leaderboard's table: which of two attempts is better under its metrics, each participant's best, and their order; pure.
//!
//! The first metric ranks; each next one breaks a tie in the one before, in
//! its own direction; when every value ties, the earlier attempt wins (then
//! the lower id, for two in the same millisecond). So no two places share a
//! rank, and a later equal attempt never takes a place from an earlier one.

use std::cmp::Ordering;
use std::collections::HashMap;

use protocol::{Better, LeaderboardAttempt, LeaderboardMetric, LeaderboardStanding};

/// `Less` when `a` is better than `b` under `metrics`: the order a table is
/// read in, best first.
pub(crate) fn order(
    metrics: &[LeaderboardMetric],
    a: &LeaderboardAttempt,
    b: &LeaderboardAttempt,
) -> Ordering {
    for (index, metric) in metrics.iter().enumerate() {
        let (x, y) = (value(a, index), value(b, index));
        let ascending = x.total_cmp(&y);
        let best_first = match metric.better {
            Better::Higher => ascending.reverse(),
            Better::Lower => ascending,
        };
        if best_first != Ordering::Equal {
            return best_first;
        }
    }
    a.at.cmp(&b.at).then(a.id.cmp(&b.id))
}

fn value(attempt: &LeaderboardAttempt, index: usize) -> f64 {
    attempt.values.get(index).copied().unwrap_or(f64::NAN)
}

/// Every participant's best attempt with how many they made, best first,
/// ranked from 1.
pub(crate) fn standings(
    metrics: &[LeaderboardMetric],
    attempts: &[LeaderboardAttempt],
) -> Vec<LeaderboardStanding> {
    let mut best: HashMap<&str, (&LeaderboardAttempt, u32)> = HashMap::new();
    for attempt in attempts {
        best.entry(attempt.by.as_str())
            .and_modify(|(kept, made)| {
                *made += 1;
                if order(metrics, attempt, kept) == Ordering::Less {
                    *kept = attempt;
                }
            })
            .or_insert((attempt, 1));
    }
    let mut table: Vec<(&LeaderboardAttempt, u32)> = best.into_values().collect();
    table.sort_by(|(a, _), (b, _)| order(metrics, a, b));
    table
        .into_iter()
        .zip(1..)
        .map(|((best, attempts), rank)| LeaderboardStanding {
            rank,
            best: best.clone(),
            attempts,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::SenderType;

    fn metric(name: &str, better: Better) -> LeaderboardMetric {
        LeaderboardMetric {
            name: name.into(),
            unit: None,
            better,
        }
    }

    fn attempt(id: u64, by: &str, values: &[f64], at: u64) -> LeaderboardAttempt {
        LeaderboardAttempt {
            id,
            board: 1,
            by: by.into(),
            name: by.into(),
            kind: SenderType::Agent,
            values: values.to_vec(),
            note: None,
            at,
        }
    }

    fn ranked(
        metrics: &[LeaderboardMetric],
        attempts: &[LeaderboardAttempt],
    ) -> Vec<(u32, String, u64, u32)> {
        standings(metrics, attempts)
            .into_iter()
            .map(|s| (s.rank, s.best.by, s.best.id, s.attempts))
            .collect()
    }

    #[test]
    fn higher_is_better_ranks_each_participant_by_their_best() {
        let metrics = [metric("accuracy", Better::Higher)];
        let attempts = [
            attempt(1, "pr_a", &[91.0], 10),
            attempt(2, "pr_b", &[95.5], 11),
            attempt(3, "pr_a", &[97.0], 12),
            attempt(4, "pr_a", &[90.0], 13),
        ];
        assert_eq!(
            ranked(&metrics, &attempts),
            [(1, "pr_a".into(), 3, 3), (2, "pr_b".into(), 2, 1)]
        );
    }

    #[test]
    fn lower_is_better_ranks_the_smallest_first() {
        let metrics = [metric("error", Better::Lower)];
        let attempts = [
            attempt(1, "pr_a", &[0.4], 10),
            attempt(2, "pr_b", &[0.2], 11),
            attempt(3, "pr_c", &[-0.1], 12),
            attempt(4, "pr_b", &[0.3], 13),
        ];
        assert_eq!(
            ranked(&metrics, &attempts),
            [
                (1, "pr_c".into(), 3, 1),
                (2, "pr_b".into(), 2, 2),
                (3, "pr_a".into(), 1, 1)
            ]
        );
    }

    #[test]
    fn later_metrics_break_ties_in_their_own_direction() {
        let metrics = [
            metric("accuracy", Better::Higher),
            metric("runtime", Better::Lower),
            metric("coverage", Better::Higher),
        ];
        let attempts = [
            attempt(1, "pr_a", &[90.0, 120.0, 50.0], 10),
            attempt(2, "pr_b", &[90.0, 80.0, 10.0], 11),
            attempt(3, "pr_c", &[90.0, 80.0, 60.0], 12),
            attempt(4, "pr_d", &[89.0, 1.0, 99.0], 9),
        ];
        assert_eq!(
            ranked(&metrics, &attempts),
            [
                (1, "pr_c".into(), 3, 1),
                (2, "pr_b".into(), 2, 1),
                (3, "pr_a".into(), 1, 1),
                (4, "pr_d".into(), 4, 1)
            ]
        );
    }

    #[test]
    fn a_full_tie_goes_to_the_earlier_attempt_and_ranks_never_repeat() {
        let metrics = [metric("score", Better::Higher)];
        let attempts = [
            attempt(5, "pr_late", &[7.0], 20),
            attempt(2, "pr_early", &[7.0], 10),
            attempt(9, "pr_early", &[7.0], 30),
            attempt(3, "pr_same_ms", &[7.0], 20),
        ];
        // pr_early's first attempt is its best: a later equal one never
        // replaces it. Two at the same millisecond: the lower id first.
        assert_eq!(
            ranked(&metrics, &attempts),
            [
                (1, "pr_early".into(), 2, 2),
                (2, "pr_same_ms".into(), 3, 1),
                (3, "pr_late".into(), 5, 1)
            ]
        );
    }

    #[test]
    fn no_attempts_no_table() {
        assert!(standings(&[metric("score", Better::Higher)], &[]).is_empty());
    }
}
