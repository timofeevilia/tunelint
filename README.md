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
records, not on file size: about 600 MB per million records with every rule
on. See [docs/rules.md](docs/rules.md) for what each rule means and how to fix
what it reports.

## Status

Early. The rule set works and is tested, including against the real datasets
below. Nothing is published to PyPI or crates.io yet, so for now tunelint is
installed from a checkout.

## What it finds in public datasets

Results on four widely used datasets, as downloaded, with default settings:

| Dataset | Records | Time | Notable findings |
|---------|--------:|-----:|------------------|
| Stanford Alpaca | 52,002 | 1.1 s | 28 empty outputs |
| Databricks Dolly 15k | 15,011 | 0.5 s | 8 exact and 33 near-duplicates, 6 truncated answers |
| No Robots | 9,500 | 0.6 s | 15 conversations with two assistant turns in a row, 3 truncated answers |
| ShareGPT (Vicuna unfiltered, 617 MB) | 94,145 | 16 s | 14,142 duplicate conversations, 775 empty ones, 884 truncated answers, 52 credentials |

The ShareGPT credentials are private keys, access tokens for AWS, GitHub and
Slack, and JSON Web Tokens that people pasted into their chats. Times are from
one core of a cloud VM; the ShareGPT run peaked at 86 MB of memory.

## Install

From a checkout, with Rust installed, either as a Python package:

```bash
pip install .
```

or as a plain binary:

```bash
cargo install --path crates/tunelint
```

The Python package contains only the `tunelint` command; there is no module to
import.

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
| `--config FILE` | Settings file. Default: `tunelint.toml` in the current directory, if present. |
| `--format text\|json\|github` | `json` prints one object per diagnostic; `github` prints annotations for GitHub Actions. |

Exit codes: `0` no errors, `1` errors found, `2` bad arguments or unreadable file.

## Running it automatically

The two snippets below install tunelint from PyPI, so they work once the first
release is published.

In GitHub Actions, as a step of any workflow; findings appear as annotations on
the run:

```yaml
- run: pip install tunelint
- run: tunelint check data/train.jsonl --eval data/eval.jsonl --format github
```

With [pre-commit](https://pre-commit.com), in `.pre-commit-config.yaml`:

```yaml
repos:
  - repo: local
    hooks:
      - id: tunelint
        name: tunelint
        entry: tunelint check
        language: python
        additional_dependencies: ["tunelint"]
        files: \.jsonl$
```

pre-commit passes only the files staged for the commit, so duplicates of
records in files you did not touch are not seen there; run the full check in
CI as well.

## Settings file

Put a `tunelint.toml` next to your data to avoid repeating flags:

```toml
ignore = ["FMT003"]
strict = true
near-threshold = 0.9

[severity]
DUP003 = "error"    # fail the run on near-duplicates
PII001 = "off"      # same as listing it in `ignore`
```

Command-line flags win over the file; `--ignore` adds to the file's list.
Unknown keys and unknown rule codes are errors, so a typo cannot silently
disable a check.

## Supported record layouts

| Layout | Fields |
|--------|--------|
| Chat (OpenAI) | `messages`: list of `{role, content}` |
| Chat (ShareGPT) | `conversations`: list of `{from, value}` |
| Pair | `prompt` + `completion`, `prompt` + `response`, `instruction` + `output`, `instruction` + `response`, `question` + `answer` |
| Plain text | `text` |

Other fields (`id`, `input`, `context`, `category` and so on) are allowed.
Role names from both chat layouts are understood: `human` and `gpt` mean the
same as `user` and `assistant`.

## Rules

`tunelint rules` prints this list; [docs/rules.md](docs/rules.md) explains each
rule with an example.

| Code | Severity | Meaning |
|------|----------|---------|
| `FMT001` | error | Line is not valid JSON. |
| `FMT002` | error | Record is valid JSON but not an object. |
| `FMT003` | warning | Record matches none of the supported layouts. |
| `FMT004` | warning | Blank line inside the file. |
| `FMT005` | error | Line is not valid UTF-8. |
| `REC001` | error | A required text field is missing, not a string, or empty. |
| `CHAT001` | error | The message list is not a non-empty array. |
| `CHAT002` | error | Message is not an object or has a missing or unknown role. |
| `CHAT003` | error | Message has no content (assistant tool calls are exempt). |
| `CHAT004` | error | Two user or two assistant messages in a row. |
| `CHAT005` | error | Conversation has no assistant message. |
| `CHAT006` | warning | Conversation does not end with an assistant message. |
| `CHAT007` | error | System message appears after the first position. |
| `TXT001` | warning | The answer looks cut off: an unclosed code block, or a long answer ending mid-sentence. |
| `LEN001` | warning | Record is far longer than the rest of the dataset. |
| `SEC001` | error | Text contains a credential: an API key, access token or private key. |
| `PII001` | warning | Text contains an email address. |
| `PII002` | warning | Text contains a phone number. |
| `PII003` | warning | Text contains a payment card number (passes the Luhn check). |
| `DUP001` | error | Record is identical to an earlier one in the same split. Key order is ignored; conversations are compared by their messages only. |
| `DUP002` | warning | Record differs from an earlier one only in letter case or whitespace. |
| `DUP003` | warning | Record is nearly identical to an earlier one in the same split. |
| `LEAK001` | error | Record appears in both the training and the evaluation split (case and whitespace are ignored). |
| `LEAK002` | warning | Record is nearly identical to one in the other split. |

## Truncated answers and length outliers

`TXT001` looks at the text the model is trained to produce (the last assistant
message, `completion` or `output`) and flags two signs of a cut-off answer: an
odd number of code fences, and an answer of 20 words or more whose last line
ends with a comma or with one of `a an and because but or the which`. The rule
is tuned to stay quiet rather than to catch everything: an answer cut after
"equal to" is not flagged, because "someone to talk to" is a complete sentence.

`LEN001` flags records far longer than the rest: usually two examples glued
together or a whole file pasted into one field. It is reported after all files
are read, since "typical" is only known then. A record must be at least 4 times
the median length and 4 robust standard deviations above it on a logarithmic
scale, so a dataset whose lengths simply vary a lot produces no warnings. The
rule needs at least 100 records.

## Secrets and personal data

A model can memorize and repeat what it was trained on, so credentials and
personal data are worth removing before training.

- `SEC001` recognizes credential formats with a fixed shape: private key
  headers, AWS access keys, GitHub, Slack, Hugging Face and Stripe tokens,
  Google API keys, `sk-` API keys and JSON Web Tokens. Generic high-entropy
  strings are not flagged.
- `PII001` skips documentation addresses (`example.com`, `.test`, `.invalid`)
  and SSH remotes such as `git@github.com`.
- `PII002` matches international numbers written with a `+` and numbers in the
  3-3-4 grouping; other national formats are not recognized yet.
- `PII003` requires 15 or 16 digits, in a row or in the usual printed
  groupings, that pass the Luhn check.

Diagnostics say what was found and where (for example
``GitHub token in `messages[0].content` ``), never the value itself, so the output is safe to keep
in CI logs. Names, postal addresses and other free-form personal data are out
of scope: finding them needs a language model, not patterns.

## Near-duplicates

`DUP003` and `LEAK002` catch records that were copied and lightly edited: a
changed word, added punctuation, a different number. Similarity is the Jaccard
similarity of three-word shingles, estimated with MinHash; candidates are found
with locality-sensitive hashing, so records are never compared all against all.

Two records are reported only if what the model is trained to say (the
assistant messages, or the answer field) is similar as well. Records that share
a long context but ask and answer different things, as in reading-comprehension
datasets, are not near-duplicates.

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
