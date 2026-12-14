# Rules

Every rule tunelint can report, with the reason it matters, an example that triggers it and the usual fix.
The examples are checked by the test suite: each one is run through the linter and must produce its rule.

Turn a rule off with `--ignore CODE` or in `tunelint.toml`; change its severity under `[severity]` there.

## FMT001 invalid-json

Severity: error.

The line cannot be parsed as JSON. Training tools either stop at such a line or skip it without saying so, and a skipped line is an example you believe the model saw.

```jsonl
{"prompt": "What is 2+2?", "completion": "4"
```

Fix: Fix or remove the line. A common cause is a file cut short by an interrupted write, or a newline inside a string that was not escaped.

## FMT002 not-an-object

Severity: error.

The line is valid JSON but not an object: an array, a string or a number. Every supported layout is an object with named fields.

```jsonl
["What is 2+2?", "4"]
```

Fix: Write each record as an object with field names.

## FMT003 unknown-schema

Severity: warning.

The record is an object, but tunelint does not recognize its fields, so none of the layout-specific checks ran on it. This is a warning because the layout may be valid for your training tool.

```jsonl
{"q": "What is 2+2?", "a": "4"}
```

Fix: Rename the fields to a supported layout (see the README), or turn the rule off if the layout is intended.

## FMT004 blank-line

Severity: warning.

There is an empty line between records. Some JSONL readers treat it as a parse error, others as the end of the file.

```jsonl
{"prompt": "What is 2+2?", "completion": "4"}

{"prompt": "What is 3+3?", "completion": "6"}
```

Fix: Delete blank lines.

## FMT005 invalid-utf8

Severity: error.

The line contains bytes that are not valid UTF-8, usually because the file was saved in another encoding or was truncated in the middle of a character.

No example: such a line cannot be shown in a UTF-8 document.

Fix: Re-export the data as UTF-8.

## REC001 empty-field

Severity: error.

A field that must hold text is missing, is not a string, or is empty. An example with an empty answer teaches the model to say nothing.

```jsonl
{"instruction": "Translate 'cat' to French.", "output": ""}
```

Fix: Fill in the field or drop the record.

## CHAT001 bad-messages

Severity: error.

The list of messages is missing its contents or is not a list, so the record holds no conversation at all.

```jsonl
{"messages": []}
```

Fix: Drop the record, or fix the export that produced it.

## CHAT002 bad-role

Severity: error.

A message is not an object, or its role is missing or unknown. Training tools map roles onto special tokens; an unknown role is rejected or, worse, silently treated as something else. Accepted roles are `system`, `developer`, `user`, `human`, `assistant`, `gpt`, `chatgpt`, `bard`, `bing`, `model`, `tool`, `function`, `function_call` and `observation`.

```jsonl
{"messages": [{"role": "bot", "content": "Hello!"}, {"role": "assistant", "content": "Hi."}]}
```

Fix: Use the role names your training tool expects.

## CHAT003 empty-content

Severity: error.

A message has no text. An empty user turn gives the model nothing to respond to; an empty assistant turn teaches it to answer with nothing. Assistant messages that carry tool calls are exempt. Reported once per record.

```jsonl
{"messages": [{"role": "user", "content": ""}, {"role": "assistant", "content": "Could you say that again?"}]}
```

Fix: Remove the empty message or the record.

## CHAT004 repeated-role

Severity: error.

Two user messages or two assistant messages follow each other. Chat templates expect the two to alternate, and many training tools reject or mangle a conversation that does not. It usually means a turn was lost or two turns were not merged during export. Reported once per record.

```jsonl
{"messages": [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}, {"role": "assistant", "content": "How can I help?"}]}
```

Fix: Merge the two messages, or restore the missing turn between them.

## CHAT005 no-assistant

Severity: error.

The conversation has no assistant message, so there is nothing for the model to learn to produce.

```jsonl
{"messages": [{"role": "user", "content": "What is the capital of France?"}]}
```

Fix: Add the answer or drop the record.

## CHAT006 last-not-assistant

Severity: warning.

The conversation ends with a user or tool message. The trailing turn has no answer and contributes nothing to training. A warning, because some pipelines use such records as prompts for generation.

```jsonl
{"messages": [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}, {"role": "user", "content": "What is the capital of France?"}]}
```

Fix: Remove the trailing message, or add the answer.

## CHAT007 system-not-first

Severity: error.

A system message appears after the conversation has started. Most chat templates accept a system message only in first position.

```jsonl
{"messages": [{"role": "user", "content": "Hi"}, {"role": "system", "content": "You are a pirate."}, {"role": "assistant", "content": "Arr!"}]}
```

Fix: Move the system message to the front.

## TXT001 truncated-answer

Severity: warning.

The text the model is trained to produce looks cut off: a code block that is opened and never closed, or an answer of 20 words or more whose last line ends with a comma or with one of `a an and because but or the which`. A model trained on cut-off answers learns to stop mid-sentence. The usual cause is a generation length limit when the data was produced.

```jsonl
{"prompt": "Explain how the database migration works.", "completion": "The migration runs in three steps. First it copies every table to the new cluster, then it replays the write log that accumulated during the copy, and finally it switches the application over and"}
```

Fix: Regenerate the answer with a higher length limit, or drop the record.

## LEN001 length-outlier

Severity: warning.

The record is far longer than the rest of the dataset: at least 4 times the median length and 4 robust standard deviations above it on a logarithmic scale. Such records are usually two examples glued together or a whole document pasted into one field; they are also the ones silently truncated by the context limit during training. Reported after all files are read; needs at least 100 records.

No example: the rule needs a dataset of at least 100 records to compare against.

Fix: Look at the record. Split it, trim it, or drop it.

## SEC001 secret

Severity: error.

The text contains a credential with a recognizable format: a private key header, an AWS access key, a GitHub, Slack, Hugging Face or Stripe token, a Google API key, an `sk-` API key or a JSON Web Token. A model can reproduce what it was trained on, and a dataset is copied far more widely than the system the key belonged to. The diagnostic gives the kind and the location, never the value.

```jsonl
{"prompt": "Why does my upload fail?", "completion": "Your script sets AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE but never sets the secret."}
```

Fix: Remove or mask the credential, and revoke it: it has already been exposed.

## PII001 email-address

Severity: warning.

The text contains an email address. Addresses under `example.com`, `.test` and `.invalid`, and SSH remotes such as `git@github.com`, are not reported.

```jsonl
{"prompt": "Who do I contact?", "completion": "Write to maria.keller@northwind-traders.com."}
```

Fix: Replace it with a placeholder such as `name@example.com`.

## PII002 phone-number

Severity: warning.

The text contains a phone number: an international number written with `+` and 10 to 15 digits, or a number in the 3-3-4 grouping.

```jsonl
{"prompt": "Who do I contact?", "completion": "Call the front desk at (415) 555-2671."}
```

Fix: Replace it with a placeholder.

## PII003 card-number

Severity: warning.

The text contains 15 or 16 digits, in a row or in the usual printed groupings, that pass the Luhn check used by payment cards.

```jsonl
{"prompt": "Which card is on file?", "completion": "The card ending 4111 1111 1111 1111."}
```

Fix: Remove or mask the number.

## DUP001 exact-duplicate

Severity: error.

The record is identical to an earlier one in the same split. Duplicates give some examples more weight than others for no reason, and inflate the apparent size of the dataset. Key order is ignored. For conversations only the message list is compared, so the same conversation stored under two ids is a duplicate.

```jsonl
{"id": 1, "messages": [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}]}
{"id": 2, "messages": [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!"}]}
```

Fix: Keep one copy.

## DUP002 normalized-duplicate

Severity: warning.

The record matches an earlier one once letter case and whitespace are ignored.

```jsonl
{"prompt": "What is the capital of France?", "completion": "Paris"}
{"prompt": "what is the capital of  france?", "completion": "Paris"}
```

Fix: Keep one copy.

## DUP003 near-duplicate

Severity: warning.

The record is a lightly edited copy of an earlier one: similar as a whole (by default at least 80% of three-word sequences in common) and similar in what the model is trained to say. The second condition keeps apart records that share a long context but ask and answer different things. Records under 8 words are not compared, and system messages are left out. See the README for what to expect.

```jsonl
{"prompt": "Explain how the database migration works.", "completion": "The migration runs in three steps. First it copies every table to the new cluster, then it replays the write log that accumulated during the copy, and finally it switches the application over once the two sides agree on a checksum of each table."}
{"prompt": "Explain how the database migration works.", "completion": "The migration runs in three stages. First it copies every table to the new cluster, then it replays the write log that accumulated during the copy, and finally it switches the application over once the two sides agree on a checksum of each table."}
```

Fix: Keep one copy, or raise `near-threshold` if your data is built from a template.

## LEAK001 train-eval-leak

Severity: error.

The same record is in the training and the evaluation split, ignoring case and whitespace. The model is then graded on examples it has memorized, and the score says nothing about new inputs.

Training file:

```jsonl
{"prompt": "What is the capital of France?", "completion": "Paris"}
```

Evaluation file:

```jsonl
{"prompt": "What is the capital of France?", "completion": "paris"}
```

Fix: Remove the record from one of the splits, normally from training.

## LEAK002 near-duplicate-leak

Severity: warning.

A record in one split is a lightly edited copy of a record in the other, by the same measure as `DUP003`. The effect on evaluation is the same as for `LEAK001`, only harder to notice.

Training file:

```jsonl
{"prompt": "Explain how the database migration works.", "completion": "The migration runs in three steps. First it copies every table to the new cluster, then it replays the write log that accumulated during the copy, and finally it switches the application over once the two sides agree on a checksum of each table."}
```

Evaluation file:

```jsonl
{"prompt": "Explain how the database migration works.", "completion": "The migration runs in three stages. First it copies every table to the new cluster, then it replays the write log that accumulated during the copy, and finally it switches the application over once the two sides agree on a checksum of each table."}
```

Fix: Remove the record from one of the splits, and split the data by source document or conversation rather than by row.
