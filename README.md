# hb-gh-search

Rust-first search orchestrator that wraps the legacy GitHub Search API with a CLI, an Axum HTTP/OpenAI façade, and a Vite SPA. Each change is informed by recursive hb-github-finder research and logged sources.

## Features

- **CLI**: Concurrent code + repository search with colorful summaries, keyboard hint (`⌘/Ctrl + K`), and `--serve` flag to host the API locally.
- **Core library**: Typed GitHub client with structured scoring, term snippets, and Reciprocal Rank Fusion to blend category ranks.
- **HTTP server**: `/search`, `/ws/search`, and `/v1/chat/completions` endpoints so tools or LLMs can fetch results + summaries.
- **SPA**: Command-palette inspired UI (React + Vite) that calls the API, groups results per category, and streams chat summaries.
- **Recursive research loop**: Every cycle runs hb-github-finder queries and documents which repos inspired UX, ranking, or DX decisions.

## Architecture overview

```
┌────────────────────────┐   ┌──────────────────┐
│hb-gh-search-cli        │   │hb-gh-search-web  │
│  • Clap-based CLI      │   │  • Vite/React SPA│
│  • `--serve` uses Axum │   │  • Talks to API  │
└────────────┬───────────┘   └────────┬─────────┘
             │                        │
             ▼                        ▼
      ┌────────────────────────────────────────┐
      │hb-gh-search-core (library)             │
      │  • GitHub REST client (reqwest)        │
      │  • ScoreBreakdown + RRF fusion         │
      │  • Shared types for CLI + server + SPA │
      └────────────────────────────────────────┘
```

## Prerequisites

- Rust 1.81+
- `cargo-watch` (`cargo install cargo-watch`) if you want live reloads.
- Node 20 + `pnpm`
- GitHub token (`export GITHUB_TOKEN=...`) for higher rate limits.

## Running everything (tmux layout)

The repo already launches a tmux session named `hbgh`:

- **Pane 0**: `cargo watch -x "run -- --serve --host 127.0.0.1 --port 8877"`
- **Pane 1**: `pnpm run dev -- --host 127.0.0.1`
- **Pane 2**: shell reserved for `hb-github-finder` + `hb-rg` queries.

To recreate manually:

```bash
cd ~/development/hb-gh-search
cargo watch -x "run -- --serve"
# in another terminal
cd hb-gh-search-web
pnpm install
pnpm run dev
```

The SPA reads `VITE_API_BASE` (defaulted to `http://localhost:8877`).

## CLI usage

```bash
# basic search
hb-gh-search --query "vector search rust" --per-page 8 --category code --category repositories

# start HTTP + WebSocket server
hb-gh-search --serve --host 0.0.0.0 --port 8877 --token $GITHUB_TOKEN
```

Useful flags:

| Flag | Description |
| --- | --- |
| `--category <code|repositories>` | limit to specific categories (defaults to both) |
| `--per-page <N>` | results per category, clamped to 3-20 |
| `--serve` | run Axum server + OpenAI façade |
| `--host/--port` | bind address when serving |
| `--token` | PAT (falls back to `GITHUB_TOKEN`) |

## HTTP & OpenAI façade

- `GET /search?query=rayon&categories=code,repositories&per_page=8`
- `GET /ws/search?...` streams each match as a JSON text frame.
- `POST /v1/chat/completions` accepts OpenAI-style payloads and returns a tool_call that already bundles ranked results.

## Rank & scoring notes

Each match carries a `score_breakdown`:

| Component | Description |
| --- | --- |
| `base` | raw GitHub score |
| `stars` | `ln(1 + stars)` capped for diminishing returns |
| `recency` | bonus for repos updated within ~1 year |
| `text_match` | highlights/snippet density |
| `fusion` | Reciprocal Rank Fusion when merging categories |

See [`docs/DESIGN_NOTES.md`](docs/DESIGN_NOTES.md) for detailed rationale + source ledger.

## Recursive research ledger

Every cycle lists its hb-github-finder queries and sources in the commit log + [`docs/DESIGN_NOTES.md`](docs/DESIGN_NOTES.md). Re-run `hb-github-finder` in tmux pane 2 as you evolve the tool.

## Contributing

1. Run `cargo fmt`, `cargo test`, and `pnpm run build`.
2. Document new research inspiration in the log + `docs/DESIGN_NOTES.md`.
3. Keep the tmux panes alive when testing full-stack flows.

## Self-Improver seed

- Run `hb-gh-search dev self-improver` (or `--json`) to inspect lineage + metrics summaries.
- Metrics snapshots and lineage records live under `target/hb-gh-search-metrics/` and `target/hb-gh-search-lineage.jsonl` respectively.
- Full details live in [`docs/self-improver.md`](docs/self-improver.md); future agents must read lineage + metrics first, propose incremental changes, benchmark, and append new variants with honest metadata.
