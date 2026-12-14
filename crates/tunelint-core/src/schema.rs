//! Per-record structure checks.

use serde_json::{Map, Value};

const ROLES: &[&str] = &[
    "system",
    "developer",
    "user",
    "assistant",
    "tool",
    "function",
];

type Emit<'a> = &'a mut dyn FnMut(&'static str, String);

pub(crate) fn check_record(obj: &Map<String, Value>, emit: Emit) {
    if let Some(messages) = obj.get("messages") {
        check_chat(messages, emit);
    } else if obj.contains_key("prompt") && obj.contains_key("completion") {
        require_text(obj, &["prompt", "completion"], emit);
    } else if obj.contains_key("instruction") && obj.contains_key("output") {
        require_text(obj, &["instruction", "output"], emit);
    } else if obj.contains_key("text") {
        require_text(obj, &["text"], emit);
    } else {
        emit(
            "FMT003",
            "unrecognized record layout; expected `messages`, `prompt`+`completion`, \
             `instruction`+`output` or `text`"
                .into(),
        );
    }
}

fn require_text(obj: &Map<String, Value>, fields: &[&str], emit: Emit) {
    for field in fields {
        match obj.get(*field) {
            Some(Value::String(s)) if !s.trim().is_empty() => {}
            Some(Value::String(_)) => emit("REC001", format!("`{field}` is empty")),
            _ => emit("REC001", format!("`{field}` must be a string")),
        }
    }
}

fn check_chat(messages: &Value, emit: Emit) {
    let messages = match messages.as_array() {
        Some(m) if !m.is_empty() => m,
        Some(_) => return emit("CHAT001", "`messages` is empty".into()),
        None => return emit("CHAT001", "`messages` must be an array".into()),
    };

    let mut prev_role: Option<&str> = None;
    let mut has_assistant = false;

    for (i, message) in messages.iter().enumerate() {
        let n = i + 1;
        let Some(msg) = message.as_object() else {
            emit("CHAT002", format!("message {n} is not an object"));
            prev_role = None;
            continue;
        };
        let role = match msg.get("role").and_then(Value::as_str) {
            Some(r) if ROLES.contains(&r) => r,
            Some(r) => {
                emit("CHAT002", format!("message {n} has unknown role `{r}`"));
                prev_role = None;
                continue;
            }
            None => {
                emit("CHAT002", format!("message {n} has no `role`"));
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
            emit("CHAT004", format!("messages {i} and {n} are both `{role}`"));
        }
        if !has_content(msg) && !(role == "assistant" && has_tool_calls(msg)) {
            emit("CHAT003", format!("message {n} (`{role}`) has no content"));
        }

        has_assistant |= role == "assistant";
        prev_role = Some(role);
    }

    if !has_assistant {
        emit("CHAT005", "conversation has no assistant message".into());
    } else if prev_role != Some("assistant") {
        emit(
            "CHAT006",
            "conversation does not end with an assistant message".into(),
        );
    }
}

fn has_content(msg: &Map<String, Value>) -> bool {
    match msg.get("content") {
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
