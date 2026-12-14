//! Checks on the text a model is trained to produce, and on record length.

use serde_json::{Map, Value};

/// Answers shorter than this are not judged: "Paris" is not truncated.
const MIN_WORDS: usize = 20;

/// Words a finished sentence does not end with. Prepositions and forms of
/// "to be" are deliberately absent: "someone to talk to" and "whatever it is"
/// are complete.
const DANGLING: &[&str] = &["a", "an", "and", "because", "but", "or", "the", "which"];

/// The last line must have at least this many words to be judged, which
/// leaves out letter closings ("Sincerely,") and short list items.
const MIN_LAST_LINE_WORDS: usize = 5;

/// The text the model learns to generate: the last assistant message, or the
/// `completion` or `output` field.
fn answer(record: &Map<String, Value>) -> Option<&str> {
    if let Some(messages) = record.get("messages") {
        let last = messages.as_array()?.last()?.as_object()?;
        if last.get("role")?.as_str()? != "assistant" {
            return None;
        }
        return last.get("content")?.as_str();
    }
    record
        .get("completion")
        .or_else(|| record.get("output"))?
        .as_str()
}

/// Why the answer looks cut off, if it does.
pub(crate) fn truncation(record: &Map<String, Value>) -> Option<String> {
    let text = answer(record)?.trim_end();

    let fences = text
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    if fences % 2 == 1 {
        return Some("answer ends inside an unclosed code block".into());
    }

    if text.split_whitespace().count() < MIN_WORDS {
        return None;
    }
    let last_line = text.lines().next_back()?;
    // Prose only: a trailing comma or keyword is ordinary in code.
    if last_line.split_whitespace().count() < MIN_LAST_LINE_WORDS
        || last_line.contains(['(', ')', '[', ']', '{', '}', '='])
    {
        return None;
    }
    if last_line.ends_with(',') {
        return Some("answer ends with a comma".into());
    }
    let last = last_line.split_whitespace().next_back()?;
    if DANGLING.contains(&last) {
        return Some(format!("answer ends with the word `{last}`"));
    }
    None
}

/// Total number of characters in the record's string values.
pub(crate) fn length(value: &Value) -> u32 {
    let chars = match value {
        Value::String(text) => text.chars().count(),
        Value::Array(items) => items.iter().map(|v| length(v) as usize).sum(),
        Value::Object(map) => map.values().map(|v| length(v) as usize).sum(),
        _ => 0,
    };
    chars.min(u32::MAX as usize) as u32
}

/// With fewer records the notion of a typical length is too shaky.
const MIN_RECORDS: usize = 100;

/// Given every record length, returns the typical (median) length and the
/// length above which a record counts as an outlier.
///
/// Lengths of text are roughly log-normal, so the test runs on logarithms and
/// uses the median and the median absolute deviation, which a handful of huge
/// records cannot distort. A record must be 4 robust standard deviations above
/// the median and at least 4 times the median to be flagged.
pub(crate) fn outlier_limit(lengths: impl Iterator<Item = u32>) -> Option<(f64, f64)> {
    let mut logs: Vec<f64> = lengths.map(|len| f64::from(len.max(1)).ln()).collect();
    if logs.len() < MIN_RECORDS {
        return None;
    }
    let median = median(&mut logs);
    let mut deviations: Vec<f64> = logs.iter().map(|log| (log - median).abs()).collect();
    let sigma = 1.4826 * self::median(&mut deviations);
    let limit = (median + 4.0 * sigma).max(median + 4f64.ln());
    Some((median.exp(), limit.exp()))
}

fn median(values: &mut [f64]) -> f64 {
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f64::total_cmp).1
}
