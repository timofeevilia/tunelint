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
records, not on file size. On a 4-core cloud VM, using one core, a file of one
million chat records (880 MB) takes about 17 seconds and 600 MB of memory with
every rule on, or about 10 seconds with near-duplicate detection off.

## Status

Early. The rule set below works and is tested; secret and PII detection, a
config file and Python bindings are planned.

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
| `--eval FILE` | Evaluation file; may be repeated. Enables `LEAK001` and `LEAK002`. |
| `--ignore CODES` | Comma-separated rule codes to turn off. |
| `--near-threshold RATIO` | Similarity from which records count as near-duplicates, 0 to 1. Default `0.8`. |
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
| `DUP003` | warning | Record is nearly identical to an earlier one in the same split. |
| `LEAK001` | error | Record appears in both the training and the evaluation split (case and whitespace are ignored). |
| `LEAK002` | warning | Record is nearly identical to one in the other split. |

## Near-duplicates

`DUP003` and `LEAK002` catch records that were copied and lightly edited: a
changed word, added punctuation, a different number. Similarity is the Jaccard
similarity of three-word shingles, estimated with MinHash; candidates are found
with locality-sensitive hashing, so records are never compared all against all.

What to expect at the default threshold of `0.8`:

- In a record of about 100 words, one or two changed words are always caught,
  four changed words most of the time, eight rarely.
- Records under 8 words are skipped; exact and normalized duplicates still
  apply to them.
- System and developer messages are left out of the comparison, so a system
  prompt shared by the whole dataset does not make every record look alike.
- A long instruction template repeated inside user messages still will. Raise
  the threshold, or turn the rules off with `--ignore DUP003,LEAK002`.
- Words are split on non-alphanumeric characters, so text in languages written
  without spaces is not compared well yet.

## Development

```bash
cargo test --workspace
```

The rule engine lives in `crates/tunelint-core`, the command-line interface in
`crates/tunelint`.

## License

MIT
