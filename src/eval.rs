//! Deterministic evaluation harness.
//!
//! A task's `payload` doubles as the evaluation spec. It may declare:
//!
//! * `expected_answer` (string) — the result's `answer` must match it exactly.
//! * `required_fields` (array of strings) — the result object must contain each.
//! * `ranges` (object) — `{"field": {"min": n, "max": n}}`; numeric result
//!   values must fall inside the inclusive range.
//!
//! Generic checks always run: the result must be a JSON object, must carry
//! an `answer` field, and any numeric `score` field must be in [0, 100].
//! Correction: an earlier draft said every check weighs the same. It does
//! not — `exact_match_answer` weighs 2, the rest weigh 1. The final score is
//! `100 * passed_weight / total_weight`, rounded to two decimals.
//! No randomness, no wall-clock, no I/O — the same (spec, result) pair
//! always yields the same score and breakdown.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckResult {
    pub name: String,
    pub passed: bool,
    pub detail: String,
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Evaluation {
    pub score: f64,
    pub checks: Vec<CheckResult>,
    pub passed: usize,
    pub total: usize,
}

/// Evaluate `result` against the rubric declared in the task `spec`.
pub fn evaluate(spec: &Value, result: &Value) -> Evaluation {
    let mut checks: Vec<CheckResult> = Vec::new();

    // --- Generic checks (always run) -------------------------------------
    let is_object = result.is_object();
    checks.push(CheckResult {
        name: "result_is_object".to_string(),
        passed: is_object,
        detail: if is_object {
            "result is a JSON object".to_string()
        } else {
            "result must be a JSON object".to_string()
        },
        weight: 1.0,
    });

    let has_answer = result.get("answer").is_some();
    checks.push(CheckResult {
        name: "has_answer".to_string(),
        passed: has_answer,
        detail: if has_answer {
            "result contains an 'answer' field".to_string()
        } else {
            "result is missing the required 'answer' field".to_string()
        },
        weight: 1.0,
    });

    // A numeric `score` field, when present, must be in [0, 100].
    match result.get("score") {
        None => checks.push(CheckResult {
            name: "score_in_range".to_string(),
            passed: true,
            detail: "no 'score' field present; nothing to range-check".to_string(),
            weight: 1.0,
        }),
        Some(Value::Number(n)) => {
            let v = n.as_f64().unwrap_or(f64::NAN);
            let ok = (0.0..=100.0).contains(&v);
            checks.push(CheckResult {
                name: "score_in_range".to_string(),
                passed: ok,
                detail: format!("result.score = {v} (must be within [0, 100])"),
                weight: 1.0,
            });
        }
        Some(other) => checks.push(CheckResult {
            name: "score_in_range".to_string(),
            passed: false,
            detail: format!("result.score must be a number, got {other}"),
            weight: 1.0,
        }),
    }

    // --- Spec-declared checks --------------------------------------------
    if let Some(expected) = spec.get("expected_answer") {
        let got = result.get("answer");
        let passed = got == Some(expected);
        checks.push(CheckResult {
            name: "exact_match_answer".to_string(),
            passed,
            detail: match got {
                Some(v) => format!("expected {expected}, got {v}"),
                None => format!("expected {expected}, got no 'answer' field"),
            },
            weight: 2.0, // exact match counts double.
        });
    }

    if let Some(Value::Array(fields)) = spec.get("required_fields") {
        for field in fields {
            if let Value::String(name) = field {
                let present = result.get(name).is_some();
                checks.push(CheckResult {
                    name: format!("required_field:{name}"),
                    passed: present,
                    detail: if present {
                        format!("result contains required field '{name}'")
                    } else {
                        format!("result is missing required field '{name}'")
                    },
                    weight: 1.0,
                });
            }
        }
    }

    if let Some(Value::Object(ranges)) = spec.get("ranges") {
        for (field, bound) in ranges {
            let min = bound.get("min").and_then(Value::as_f64);
            let max = bound.get("max").and_then(Value::as_f64);
            let got = result.get(field).and_then(Value::as_f64);
            let (passed, detail) = match (got, min, max) {
                (Some(v), Some(lo), Some(hi)) => (
                    (lo..=hi).contains(&v),
                    format!("{field} = {v} (must be within [{lo}, {hi}])"),
                ),
                (Some(v), Some(lo), None) => (
                    v >= lo,
                    format!("{field} = {v} (must be >= {lo})"),
                ),
                (Some(v), None, Some(hi)) => (
                    v <= hi,
                    format!("{field} = {v} (must be <= {hi})"),
                ),
                (None, _, _) => (
                    false,
                    format!("{field} is missing or not a number in the result"),
                ),
                (Some(v), None, None) => (
                    false,
                    format!("range for {field} declares neither min nor max (got {v})"),
                ),
            };
            checks.push(CheckResult {
                name: format!("range:{field}"),
                passed,
                detail,
                weight: 1.0,
            });
        }
    }

    let total_weight: f64 = checks.iter().map(|c| c.weight).sum();
    let passed_weight: f64 = checks
        .iter()
        .filter(|c| c.passed)
        .map(|c| c.weight)
        .sum();
    let score = if total_weight > 0.0 {
        (100.0 * passed_weight / total_weight * 100.0).round() / 100.0
    } else {
        0.0
    };
    let passed = checks.iter().filter(|c| c.passed).count();
    let total = checks.len();

    Evaluation {
        score,
        checks,
        passed,
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn perfect_result_scores_100() {
        let spec = json!({
            "expected_answer": "42",
            "required_fields": ["reasoning", "confidence"],
            "ranges": {"confidence": {"min": 0.0, "max": 1.0}},
        });
        let result = json!({"answer": "42", "reasoning": "…", "confidence": 0.9, "score": 95});
        let ev = evaluate(&spec, &result);
        assert_eq!(ev.score, 100.0);
        assert_eq!(ev.passed, ev.total);
    }

    #[test]
    fn wrong_answer_fails_exact_match_only() {
        let spec = json!({"expected_answer": "42"});
        let result = json!({"answer": "43"});
        let ev = evaluate(&spec, &result);
        // weights: 3 generic (1 each) + exact match (2) = 5; passed 3/5 -> 60.
        assert_eq!(ev.score, 60.0);
        assert!(ev
            .checks
            .iter()
            .find(|c| c.name == "exact_match_answer")
            .unwrap()
            .passed
            == false);
    }

    #[test]
    fn out_of_range_score_and_missing_field_are_caught() {
        let spec = json!({"required_fields": ["reasoning"]});
        let result = json!({"answer": "x", "score": 150});
        let ev = evaluate(&spec, &result);
        assert!(ev.score < 100.0);
        assert!(ev
            .checks
            .iter()
            .any(|c| c.name == "score_in_range" && !c.passed));
        assert!(ev
            .checks
            .iter()
            .any(|c| c.name == "required_field:reasoning" && !c.passed));
    }

    #[test]
    fn evaluation_is_deterministic() {
        let spec = json!({"expected_answer": "a", "ranges": {"n": {"min": 1, "max": 5}}});
        let result = json!({"answer": "a", "n": 3});
        assert_eq!(evaluate(&spec, &result), evaluate(&spec, &result));
    }

    #[test]
    fn non_object_result_fails_generic_checks() {
        let ev = evaluate(&json!({}), &json!("just a string"));
        assert!(ev.score < 100.0);
        assert!(!ev.checks.iter().find(|c| c.name == "result_is_object").unwrap().passed);
    }
}
