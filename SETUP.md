# Setup

## Warnings

- This is an unfinished project, under development. All software has bugs.
- AI and LLMs are new technology
- This is a project for developers and power users

## Installation

### Standard Installation

```bash
cargo install --git https://github.com/MartinKuhne/personal-productivity-ai
```

### Installation with Vector Search (RAG) Support

To enable semantic vector search with Qdrant:

```bash
cargo install --git https://github.com/MartinKuhne/personal-productivity-ai --features vector-search
```

### PDF Export (Typst)

FastMD supports exporting Markdown documents directly to styled PDF documents. To keep FastMD's binary footprint lightweight and build times fast, PDF compilation is delegated to the official [Typst](https://typst.app/) CLI.

FastMD automatically detects whether `typst` is present in your system `PATH`. When found, the **"Save as PDF..."** action is automatically available in the file context menu.

#### Installing Typst

- **Windows** (winget):
  ```bash
  winget install --id Typst.Typst
  ```
- **macOS** (Homebrew):
  ```bash
  brew install typst
  ```
- **Linux**:
  ```bash
  # Arch Linux
  pacman -S typst
  # Or download prebuilt release from https://github.com/typst/typst/releases
  ```
- **Cargo**:
  ```bash
  cargo install --locked typst-cli
  ```

Verify the installation in your terminal:
```bash
typst --version
```

---

## Infrastructure Services (Docker Compose)

FastMD includes an integrated Docker Compose stack in `deploy/` for local infrastructure dependencies:
- **Qdrant** (Vector database for semantic search)
- **SearXNG** (Privacy-respecting metasearch engine)
- **Valkey** (In-memory cache for SearXNG)

### Starting the Services

From the project root:

```bash
docker compose -f deploy/docker-compose.yml up -d
```

- **Qdrant Web Dashboard**: [http://localhost:6333/dashboard](http://localhost:6333/dashboard) (gRPC API on port `6334`)
- **SearXNG Search Web UI & API**: [http://localhost:3001](http://localhost:3001) (bound to `127.0.0.1` by default; matches FastMD's default `searxng_url`)

Optional environment overrides (ports, `SEARXNG_SECRET`, `SEARXNG_CONTACT_URL`) are documented in [`deploy/.env.example`](deploy/.env.example). Copy it to `deploy/.env` only if you want to customize the defaults.

---

## Configuration

FastMD uses a YAML configuration file for internal settings, AI agent configurations, model endpoints, and external service integrations.

On Windows, the preferred location is `%AppData%\fastmd\config.yaml`.

The application searches for the configuration file in the following order:
1. `%APPDATA%\fastmd\config.yaml`
2. `%USERPROFILE%\.fastmd.yaml`
3. `.fastmd.yaml` (in the current working directory)

If no configuration file is found, a default one will be automatically created at the first available location.

### Setting up a Library

FastMD is centered around one or more libraries of markdown formatted notes:

```yaml
content_libraries:
  - name: "Notes"
    root_folder: "C:\\path\\to\\your\\workspace"
    kind: "text"
    readonly: false
  - name: "Reference"
    root_folder: "C:\\path\\to\\reference\\docs"
    kind: "text"
    readonly: true
```

### LLMs and Embeddings

FastMD communicates with OpenAI-compatible chat and embedding endpoints, as well as OpenAI / ChatGPT subscriptions via OAuth 2.0 + PKCE and the Responses API. It does not run LLMs in-process; self-hosting is strongly recommended for privacy (protecting personal PII).

- **Local Runners**: [LM Studio](https://lmstudio.ai/), Ollama, or vLLM.
- **Cloud Providers**: [OpenRouter](https://openrouter.ai/), OpenAI, Anthropic, etc.
- **ChatGPT Subscriptions**: ChatGPT Plus / Pro / Team accounts via OAuth sign-in (no static API key required).

Configure your models in `config.yaml`:

```yaml
models:
  chat-model:
    model: "qwen/qwen-2.5-32b-instruct"
    api_url: "http://localhost:1234/v1"
    api_key: "lm-studio"
    cost: 0
    use_case:
      - chat

  embed-model:
    model: "qwen3-embedding-4b" # or text-embedding-3-small
    api_url: "http://localhost:1234/v1"
    api_key: "lm-studio"
    cost: 0
    use_case:
      - embeddings
```

#### Using ChatGPT Subscriptions (No API Key)

If you have a ChatGPT consumer subscription (Plus, Pro, or Team), you can use it directly in FastMD without creating an OpenAI Platform API key by setting `backend: "chatgpt_oauth"` on a model entry. FastMD authenticates with OpenAI via OAuth 2.0 + PKCE (`S256`) and routes requests over the OpenAI Responses API.

```yaml
models:
  chatgpt:
    backend: "chatgpt_oauth"
    model: "gpt-5"
    cost: 0
    use_case:
      - chat
      - vision
    # Optional overrides (omit to use defaults):
    # oauth_client_id: "dynamic_agent_client"
    # api_url: "https://api.openai.com/v1/responses"

  # ChatGPT subscriptions do not support embeddings — pair with a local
  # Ollama or LM Studio model if you use semantic vector search.
  local-embed:
    model: "nomic-embed-text"
    api_url: "http://localhost:11434/v1"
    api_key: "ollama"
    cost: 0
    use_case:
      - embeddings
```

- **Optional fields**:
  - `api_key` is not required when `backend: "chatgpt_oauth"` is set.
  - `oauth_client_id` defaults to `"dynamic_agent_client"` when omitted.
  - `api_url` defaults to `https://api.openai.com/v1/responses` when omitted (matching the RFC 8707 `https://api.openai.com/v1` resource scope); set it only if you need to target a custom Responses API endpoint (for example, `https://chatgpt.com/backend-api/codex/responses`).
- **Signing in and signing out**:
  - Once at least one `chatgpt_oauth` model is configured, open **`☰ menu → Chat models → Sign in with ChatGPT...`**. FastMD opens your system browser to complete the OAuth 2.0 + PKCE sign-in and captures the callback on a local loopback port (`127.0.0.1`).
  - Access and refresh tokens are persisted locally in `llm-oauth-tokens.json` alongside your `config.yaml` (for example, `%APPDATA%\fastmd\llm-oauth-tokens.json` on Windows) with restrictive OS file permissions (`0600` on POSIX; owner-only Full Control ACL via `icacls` on Windows).
  - Tokens refresh automatically in the background when expired; FastMD never opens a browser automatically during a chat turn.
  - To revoke the local session and delete stored tokens, select **`☰ menu → Chat models → Sign out of ChatGPT`**.
- **Consumer plan rate limits**:
  - ChatGPT consumer subscriptions share rolling **5-hour and weekly token quotas** across ChatGPT web/mobile and connected clients. Long multi-turn tool-calling sessions can trigger HTTP `429` rate-limit responses; consider pairing a local model for routine tasks.
- **Embeddings are not supported**:
  - ChatGPT consumer subscriptions do not provide an embeddings endpoint. FastMD automatically skips `chatgpt_oauth` entries when resolving the `embeddings` use case. If you enable `--features vector-search`, configure a separate OpenAI-compatible embedding model (such as Ollama or LM Studio, shown above) with `use_case: ["embeddings"]`.

### Vector Search (Qdrant)

When compiled with `--features vector-search` and an embedding model configured above, FastMD automatically indexes your Markdown notes into Qdrant chunks for semantic search.

```yaml
qdrant_url: "http://localhost:6334"
qdrant_collection: "fastmd_chunks"
# qdrant_api_key: "optional-key"
```

#### How to Use Vector Search Effectively

- **Semantic vs. Keyword Queries**: Vector search operates on dense embeddings (meaning, context, concepts) rather than exact word matching.
  - ❌ *Isolated keywords* (e.g. `"invoice"` or `"2007"`): Embeddings for single keywords have weak semantic context against full paragraphs and may be filtered out. For exact terms, IDs, or filenames, use `grep_search`.
  -  *Descriptive / Conceptual queries* (e.g. `"Monthly electricity utility bills from 2024"` or `"Checking account statement and balance history"`): Natural language queries carry strong directional vectors that match relevant paragraphs accurately.
- **Distance Threshold (`max_distance`)**:
  - `0.6` (Default): Standard semantic threshold ($1.0 - \text{cosine\_similarity} \le 0.6$, corresponding to $\ge 0.40$ cosine similarity).
  - `0.3`–`0.5`: High precision / strict matches (only chunks very closely aligned with the query).
  - `0.8`–`1.0`: Broad thematic discovery or shorter search terms.


### Web Search (SearXNG)

FastMD supports SearXNG to perform web searches via its JSON API (`/search?q=...&format=json`).

The included [`deploy/docker-compose.yml`](deploy/docker-compose.yml) and [`deploy/searxng-config/settings.yml`](deploy/searxng-config/settings.yml) pre-configure a local SearXNG + Valkey stack with JSON output enabled and a verified set of general-web and reference engines (`google cse`, `bing`, `brave`, `yahoo`, `duckduckgo`, `wikipedia`, `wikidata`) listening on `http://localhost:3001`.

Because FastMD defaults `searxng_url` to `http://localhost:3001`, no `config.yaml` changes are required when using the default Docker Compose setup. To point at a different host or port (or set `null` to disable web search):

```yaml
searxng_url: "http://localhost:3001"
```

Verify that SearXNG is healthy and returning JSON results:

```bash
curl -s http://localhost:3001/healthz
curl -s "http://localhost:3001/search?q=rust+programming&format=json"
```

### Email (JMAP)

Connect to a JMAP-compatible email host (e.g. Fastmail):

```yaml
jmap_clients:
  work:
    url: "https://api.fastmail.com/jmap/api"
    token: "your-fastmail-token"
```

### DAV (Calendar & Contacts)

Configure CalDAV and CardDAV synchronization:

```yaml
caldav_clients:
  personal:
    url: "https://caldav.fastmail.com/"
    username: "you@fastmail.com"
    password: "app-password"
```

### To-Do Lists (Trello)

FastMD can integrate with Trello for maintaining tasks and to-do lists:

```yaml
trello_client:
  token: "your-trello-token"
  api_key: "your-trello-key"
```

### PDF Conversion

When provided with a PDF-to-Markdown conversion command, FastMD automatically extracts Markdown representations for PDF documents:

```yaml
pdf_converter_command:
  - marker_single
  - '{input}'
  - --output_dir
  - '{output}'
  - --output_format
  - markdown
  - --disable_image_extraction
```

### Configuration Reference

The `config.yaml` file supports the following top-level options:

| Option | Type | Default Value | Description |
|--------|------|---------------|-------------|
| `system_prompt_extension` | String (Optional) | `null` | Additional text to append to the AI system prompt. |
| `inline_editor_enabled` | Boolean | `false` | Enable the built-in inline text editor. |
| `csv_db_path` | String (Optional) | `null` | Override the default storage location for CSV databases. |
| `searxng_url` | String (Optional) | `http://localhost:3001` | Endpoint for the SearXNG web search engine. |
| `qdrant_url` | String (Optional) | `http://localhost:6334` | gRPC endpoint for the Qdrant vector database. |
| `qdrant_collection` | String (Optional) | `fastmd_chunks` | Collection name for vector embeddings. |
| `qdrant_api_key` | String (Optional) | `null` | Optional API key for authenticated Qdrant instances. |
| `max_tokens` | Integer | `32768` | Maximum tokens for LLM response generation. |
| `table_width_strategy` | String | `hybrid` | Markdown table width deficit layout strategy. |
