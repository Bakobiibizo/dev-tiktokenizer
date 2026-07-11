# dev-tiktokenizer

A small, deterministic HTTP service around `tiktoken-rs`. It exposes explicit
encoding contracts, bounded single and batch tokenization, and lossless Unicode
decode operations without a Python or GPU runtime.

## API contract

The stable API is `/v1`. Responses identify both the API version and the exact
`tiktoken-rs` crate version at `GET /v1`. Supported encodings are
`cl100k_base`, `o200k_base`, `p50k_base`, `p50k_edit`, `r50k_base`, and `gpt2`
(an alias for `r50k_base`). Unknown names are rejected; they are never silently
replaced by the default.

```bash
cargo run
curl -s http://127.0.0.1:7105/v1/tokenize \
  -H 'content-type: application/json' \
  -d '{"input":"hello world","encoding":"cl100k_base"}'

curl -s http://127.0.0.1:7105/v1/tokenize/batch \
  -H 'content-type: application/json' \
  -d '{"inputs":["hello","こんにちは🌍"]}'

curl -s http://127.0.0.1:7105/v1/decode \
  -H 'content-type: application/json' \
  -d '{"ids":[15339,1917],"encoding":"cl100k_base"}'
```

Tokenization returns token IDs and a count. It intentionally does not label
individual tokens as UTF-8 strings: a BPE token can contain only part of a
Unicode code point. `/v1/decode` is the lossless text boundary.

`GET /health` reports process liveness and `GET /ready` reports tokenizer
readiness. When `API_KEY` is set, every route requires
`Authorization: Bearer <key>`.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `API_HOST` | `127.0.0.1` | Bind address; safe for local development |
| `API_PORT` | `7105` | Listen port |
| `DEFAULT_ENCODING` | `cl100k_base` | Encoding used when omitted |
| `API_KEY` | unset | Optional bearer authentication |
| `MAX_INPUT_BYTES` | `1048576` | Maximum UTF-8 bytes per input |
| `MAX_BATCH_ITEMS` | `128` | Maximum inputs in one batch |
| `MAX_BODY_BYTES` | `2097152` | Maximum JSON request body |

## Containers and development

```bash
API_KEY='replace-me' docker compose up --build -d
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
```

The production image runs as an unprivileged user with no shell-time setup.
The Dockerfile and CI build both `linux/amd64` and `linux/arm64`; no accelerator
is required. Compose publishes only to loopback unless `PUBLISHED_HOST` is set.
