# tunelint

A fast linter for LLM fine-tuning datasets.

`tunelint` reads JSONL training data and reports the problems that quietly
ruin a fine-tune: broken records, malformed conversations, duplicates, and
evaluation examples that leaked into the training set. It reports them the way
a compiler does, with a file, a line and a rule code, and exits non-zero so it
can gate CI.

```console
$ tunelint check train.jsonl --eval eval.jsonl
train.jsonl:3: DUP001 error: duplicate of train.jsonl:1
train.jsonl:4: CHAT005 error: conversation has no assistant message
train.jsonl:5: FMT001 error: invalid JSON: key must be a string at line 1 column 2
eval.jsonl:1: LEAK001 error: also in the training split at train.jsonl:2
6 records checked: 4 errors, 0 warnings
```

Files are processed as a stream, so memory use depends on the number of
records, not on file size.

## Status

Early. The rule set below works and is tested; near-duplicate detection,
secret and PII detection, a config file and Python bindings are planned.

## Install

From a checkout:

```bash
cargo install --path crates/tunelint
```

## Usage

```bash
tunelint check train.jsonl
```

```bash
tunelint check train-*.jsonl --eval eval.jsonl
```

```bash
tunelint check train.jsonl --ignore DUP002,FMT003 --format json
```

| Option | Meaning |
|--------|---------|
| `--eval FILE` | Evaluation file; may be repeated. Enables `LEAK001`. |
| `--ignore CODES` | Comma-separated rule codes to turn off. |
| `--strict` | Fail on warnings as well as errors. |
| `--format text\|json` | `json` prints one object per diagnostic. |

Exit codes: `0` no errors, `1` errors found, `2` bad arguments or unreadable file.

## Supported record layouts

| Layout | Required fields |
|--------|-----------------|
| Chat | `messages`: array of `{role, content}` |
| Completion | `prompt`, `completion` |
| Instruction | `instruction`, `output` (`input` optional) |
| Plain text | `text` |

## Rules

`tunelint rules` prints this list.

| Code | Severity | Meaning |
|------|----------|---------|
| `FMT001` | error | Line is not valid JSON. |
| `FMT002` | error | Record is valid JSON but not an object. |
| `FMT003` | warning | Record matches none of the supported layouts. |
| `FMT004` | warning | Blank line inside the file. |
| `FMT005` | error | Line is not valid UTF-8. |
| `REC001` | error | A required text field is missing, not a string, or empty. |
| `CHAT001` | error | `messages` is not a non-empty array. |
| `CHAT002` | error | Message is not an object or has a missing or unknown role. |
| `CHAT003` | error | Message has no content (assistant tool calls are exempt). |
| `CHAT004` | error | Two user or two assistant messages in a row. |
| `CHAT005` | error | Conversation has no assistant message. |
| `CHAT006` | warning | Conversation does not end with an assistant message. |
| `CHAT007` | error | System message appears after the first position. |
| `DUP001` | error | Record is identical to an earlier one in the same split (key order is ignored). |
| `DUP002` | warning | Record differs from an earlier one only in letter case or whitespace. |
| `LEAK001` | error | Record appears in both the training and the evaluation split (case and whitespace are ignored). |

## Development

```bash
cargo test --workspace
```

The rule engine lives in `crates/tunelint-core`, the command-line interface in
`crates/tunelint`.

## License

MIT
