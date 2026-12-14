//! Record layouts and per-record structure checks.

use serde_json::{Map, Value};

type Emit<'a> = &'a mut dyn FnMut(&'static str, String);

/// Field names of a conversation layout.
#[derive(Clone, Copy)]
pub(crate) struct ChatKeys {
    pub(crate) messages: &'static str,
    pub(crate) role: &'static str,
    pub(crate) content: &'static str,
}

/// `{"messages": [{"role": ..., "content": ...}]}`, the OpenAI layout.
const OPENAI: ChatKeys = ChatKeys {
    messages: "messages",
    role: "role",
    content: "content",
};

/// `{"conversations": [{"from": ..., "value": ...}]}`, the ShareGPT layout.
const SHAREGPT: ChatKeys = ChatKeys {
    messages: "conversations",
    role: "from",
    content: "value",
};

/// Layouts with one input field and one field the model learns to produce.
const PAIRS: &[(&str, &str)] = &[
    ("prompt", "completion"),
    ("prompt", "response"),
    ("instruction", "output"),
    ("instruction", "response"),
    ("question", "answer"),
];

pub(crate) fn chat_keys(record: &Map<String, Value>) -> Option<ChatKeys> {
    [OPENAI, SHAREGPT]
        .into_iter()
        .find(|keys| record.contains_key(keys.messages))
}

/// The (input, target) field names of a pair layout the record matches.
pub(crate) fn pair(record: &Map<String, Value>) -> Option<(&'static str, &'static str)> {
    PAIRS
        .iter()
        .copied()
        .find(|(input, target)| record.contains_key(*input) && record.contains_key(*target))
}

/// Maps the role names in use across datasets onto the four that matter here.
pub(crate) fn canonical_role(name: &str) -> Option<&'static str> {
    Some(match name {
        "system" | "developer" => "system",
        "user" | "human" => "user",
        "assistant" | "gpt" | "chatgpt" | "bard" | "bing" | "model" => "assistant",
        "tool" | "function" | "function_call" | "observation" => "tool",
        _ => return None,
    })
}

pub(crate) fn check_record(record: &Map<String, Value>, emit: Emit) {
    if let Some(keys) = chat_keys(record) {
        check_chat(&record[keys.messages], keys, emit);
    } else if let Some((input, target)) = pair(record) {
        require_text(record, &[input, target], emit);
    } else if record.contains_key("text") {
        require_text(record, &["text"], emit);
    } else {
        emit(
            "FMT003",
            "unrecognized record layout; see the README for the supported ones".into(),
        );
    }
}

fn require_text(record: &Map<String, Value>, fields: &[&str], emit: Emit) {
    for field in fields {
        match record.get(*field) {
            Some(Value::String(s)) if !s.trim().is_empty() => {}
            Some(Value::String(_)) => emit("REC001", format!("`{field}` is empty")),
            _ => emit("REC001", format!("`{field}` must be a string")),
        }
    }
}

fn check_chat(messages: &Value, keys: ChatKeys, emit: Emit) {
    let list = keys.messages;
    let messages = match messages.as_array() {
        Some(m) if !m.is_empty() => m,
        Some(_) => return emit("CHAT001", format!("`{list}` is empty")),
        None => return emit("CHAT001", format!("`{list}` must be an array")),
    };

    let mut prev_role: Option<&str> = None;
    let mut has_assistant = false;
    // A conversation broken in one way is usually broken the same way many
    // times over; these two are reported once, with a count.
    let mut repeated = Tally::default();
    let mut empty = Tally::default();

    for (i, message) in messages.iter().enumerate() {
        let n = i + 1;
        let Some(msg) = message.as_object() else {
            emit("CHAT002", format!("message {n} is not an object"));
            prev_role = None;
            continue;
        };
        let (name, role) = match msg.get(keys.role).and_then(Value::as_str) {
            Some(name) => match canonical_role(name) {
                Some(role) => (name, role),
                None => {
                    emit("CHAT002", format!("message {n} has unknown role `{name}`"));
                    prev_role = None;
                    continue;
                }
            },
            None => {
                emit("CHAT002", format!("message {n} has no `{}`", keys.role));
                prev_role = None;
                continue;
            }
        };

        if role == "system" && i > 0 {
            emit(
                "CHAT007",
                format!("system message at position {n}, expected first"),
            );
        }
        if matches!(role, "user" | "assistant") && prev_role == Some(role) {
            repeated.add(|| format!("messages {i} and {n} are both `{name}`"));
        }
        if !has_content(msg, keys) && !(role == "assistant" && has_tool_calls(msg)) {
            empty.add(|| format!("message {n} (`{name}`) has no content"));
        }

        has_assistant |= role == "assistant";
        prev_role = Some(role);
    }

    repeated.report("CHAT004", emit);
    empty.report("CHAT003", emit);
    if !has_assistant {
        emit("CHAT005", "conversation has no assistant message".into());
    } else if prev_role != Some("assistant") {
        emit(
            "CHAT006",
            "conversation does not end with an assistant message".into(),
        );
    }
}

/// The first occurrence of a problem in a record, and how many followed.
#[derive(Default)]
struct Tally {
    first: Option<String>,
    more: usize,
}

impl Tally {
    fn add(&mut self, describe: impl FnOnce() -> String) {
        match self.first {
            None => self.first = Some(describe()),
            Some(_) => self.more += 1,
        }
    }

    fn report(self, code: &'static str, emit: Emit) {
        match (self.first, self.more) {
            (None, _) => {}
            (Some(first), 0) => emit(code, first),
            (Some(first), more) => emit(code, format!("{first} (and {more} more in this record)")),
        }
    }
}

fn has_content(msg: &Map<String, Value>, keys: ChatKeys) -> bool {
    match msg.get(keys.content) {
        Some(Value::String(s)) => !s.trim().is_empty(),
        // Multi-part content (text + images) in the OpenAI layout.
        Some(Value::Array(parts)) => !parts.is_empty(),
        _ => false,
    }
}

fn has_tool_calls(msg: &Map<String, Value>) -> bool {
    msg.get("tool_calls")
        .and_then(Value::as_array)
        .is_some_and(|calls| !calls.is_empty())
        || msg.get("function_call").is_some_and(Value::is_object)
}

/// Calls `visit` with each piece of text the model is trained to produce:
/// every assistant message, or the target field of a pair layout.
pub(crate) fn targets<'a>(record: &'a Map<String, Value>, visit: &mut dyn FnMut(&'a str)) {
    if let Some(keys) = chat_keys(record) {
        let messages = record[keys.messages].as_array();
        for message in messages.into_iter().flatten() {
            let role = message.get(keys.role).and_then(Value::as_str);
            if role.and_then(canonical_role) == Some("assistant") {
                if let Some(text) = message.get(keys.content).and_then(Value::as_str) {
                    visit(text);
                }
            }
        }
    } else if let Some((_, target)) = pair(record) {
        if let Some(text) = record[target].as_str() {
            visit(text);
        }
    }
}

/// The last thing the model is trained to say: the final message if it is the
/// assistant's, or the target field of a pair layout.
pub(crate) fn final_answer(record: &Map<String, Value>) -> Option<&str> {
    if let Some(keys) = chat_keys(record) {
        let last = record[keys.messages].as_array()?.last()?;
        let role = last.get(keys.role)?.as_str()?;
        if canonical_role(role)? != "assistant" {
            return None;
        }
        return last.get(keys.content)?.as_str();
    }
    record[pair(record)?.1].as_str()
}

/// The part of a record that makes it what it is, for duplicate detection.
/// For conversations that is the message list alone: the same conversation
/// under two ids is still the same conversation.
pub(crate) fn content<'a>(record: &'a Map<String, Value>, whole: &'a Value) -> &'a Value {
    match chat_keys(record) {
        Some(keys) => &record[keys.messages],
        None => whole,
    }
}
