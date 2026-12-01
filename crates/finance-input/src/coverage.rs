use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Coverage {
    pub checkpoint_sequence: i64,
    pub excluded_ranges: Vec<[i64; 2]>,
    pub inclusion_ids: Vec<String>,
}
impl Coverage {
    pub fn from_sequences(mut sequences: Vec<i64>) -> Self {
        sequences.retain(|v| *v > 0);
        sequences.sort_unstable();
        sequences.dedup();
        let mut next = 1;
        let mut excluded = vec![];
        let checkpoint = sequences.last().copied().unwrap_or(0);
        for seq in sequences {
            if seq > next {
                excluded.push([next, seq - 1]);
            }
            next = seq + 1;
        }
        Self {
            checkpoint_sequence: checkpoint,
            excluded_ranges: excluded,
            inclusion_ids: vec![],
        }
    }
    pub fn validate(&self) -> bool {
        let mut previous = 0;
        self.checkpoint_sequence >= 0
            && self.checkpoint_sequence <= 9_007_199_254_740_991
            && self.excluded_ranges.iter().all(|r| {
                let ok =
                    r[0] > previous && r[0] > 0 && r[1] >= r[0] && r[1] <= self.checkpoint_sequence;
                previous = r[1];
                ok
            })
            && self
                .inclusion_ids
                .iter()
                .all(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }
    pub fn covers(&self, id: &str, seq: i64) -> bool {
        self.validate()
            && (self.inclusion_ids.iter().any(|i| i == id)
                || seq > 0
                    && seq <= self.checkpoint_sequence
                    && !self
                        .excluded_ranges
                        .iter()
                        .any(|r| r[0] <= seq && seq <= r[1]))
    }
}
pub fn covered(value: &Value, id: &str, seq: i64) -> bool {
    if let Some(ids) = value.as_array() {
        ids.iter().any(|v| v.as_str() == Some(id))
    } else {
        serde_json::from_value::<Coverage>(value.clone()).is_ok_and(|c| c.covers(id, seq))
    }
}
pub fn valid(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|a| a.iter().all(|v| v.is_string()))
        || serde_json::from_value::<Coverage>(value.clone()).is_ok_and(|c| c.validate())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoint_with_holes_is_exact_and_compact() {
        let c =
            Coverage::from_sequences((1..=100000).filter(|n| ![2, 9, 10].contains(n)).collect());
        assert_eq!(c.excluded_ranges, vec![[2, 2], [9, 10]]);
        assert!(!c.covers("missing", 2));
        assert!(c.covers("included", 100000));
        assert!(serde_json::to_string(&c).unwrap().len() < 150);
    }
    #[test]
    fn invalid_ranges_never_cover() {
        let c = Coverage {
            checkpoint_sequence: 20,
            excluded_ranges: vec![[9, 2]],
            inclusion_ids: vec![],
        };
        assert!(!c.covers("x", 1));
    }
}
