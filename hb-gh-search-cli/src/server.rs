use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use hb_gh_search_core::{
    GitHubSearchClient, SearchCategory, SearchError, SearchRequest, SearchResult,
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

#[derive(Clone)]
struct ApiState {
    client: Arc<GitHubSearchClient>,
    default_per_page: u32,
}

type SharedState = Arc<ApiState>;

pub struct ServerConfig {
    pub addr: SocketAddr,
    pub token: Option<String>,
    pub default_per_page: u32,
}

pub async fn run(config: ServerConfig) -> anyhow::Result<()> {
    let client = Arc::new(GitHubSearchClient::new(config.token.clone()));
    let state = Arc::new(ApiState {
        client,
        default_per_page: config.default_per_page,
    });

    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/search", get(http_search))
        .route("/ws/search", get(ws_search))
        .route("/v1/chat/completions", post(chat_completions))
        .with_state(state)
        .layer(CorsLayer::permissive());

    let listener = TcpListener::bind(config.addr).await?;

    tracing::info!(
        target: "hb-gh-search",
        address = %config.addr,
        "HTTP server listening"
    );

    axum::serve(listener, app.into_make_service())
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::warn!(target: "hb-gh-search", "Shutdown signal failed: {err}");
    }
}

async fn healthz() -> &'static str {
    "ok"
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    query: Option<String>,
    categories: Option<String>,
    per_page: Option<u32>,
}

#[derive(Debug, Serialize)]
struct SearchEnvelope {
    query: String,
    categories: Vec<SearchCategory>,
    total: usize,
    results: Vec<SearchResult>,
}

#[derive(Debug, Serialize)]
struct ApiError {
    message: String,
}

async fn http_search(
    Query(params): Query<SearchParams>,
    State(state): State<SharedState>,
) -> Result<Json<SearchEnvelope>, (StatusCode, Json<ApiError>)> {
    let query = params
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .ok_or_else(|| http_error(StatusCode::BAD_REQUEST, "query parameter required"))?;

    let categories = parse_categories(params.categories.as_deref());
    let per_page = params.per_page.unwrap_or(state.default_per_page);

    let request = SearchRequest {
        query: query.to_string(),
        categories: categories.clone(),
        per_page,
    };

    let results = state
        .client
        .search(request)
        .await
        .map_err(|err| map_search_error(err))?;

    Ok(Json(SearchEnvelope {
        query: query.to_string(),
        categories,
        total: results.len(),
        results,
    }))
}

async fn ws_search(
    Query(params): Query<SearchParams>,
    State(state): State<SharedState>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state, params))
}

async fn handle_ws(mut socket: WebSocket, state: SharedState, params: SearchParams) {
    let Some(query) = params
        .query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| q.to_string())
    else {
        let _ = socket
            .send(Message::Close(Some(CloseFrame {
                code: 1002,
                reason: "query required".into(),
            })))
            .await;
        return;
    };

    let categories = parse_categories(params.categories.as_deref());
    let per_page = params.per_page.unwrap_or(state.default_per_page);
    let request = SearchRequest {
        query: query.clone(),
        categories,
        per_page,
    };

    match state.client.search(request).await {
        Ok(results) => {
            for result in results {
                if let Ok(payload) = serde_json::to_string(&result) {
                    if socket.send(Message::Text(payload)).await.is_err() {
                        break;
                    }
                }
            }
            let _ = socket.send(Message::Close(None)).await;
        }
        Err(err) => {
            let payload = serde_json::json!({
                "error": format!("GitHub search failed: {err}"),
            })
            .to_string();
            let _ = socket.send(Message::Text(payload)).await;
            let _ = socket.send(Message::Close(None)).await;
        }
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionRequest {
    model: Option<String>,
    messages: Vec<ChatMessage>,
    #[serde(default)]
    tools: Vec<ToolDefinition>,
    #[serde(default)]
    stream: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ToolDefinition {
    #[serde(rename = "type")]
    kind: String,
    function: ToolMeta,
}

#[derive(Debug, Deserialize)]
struct ToolMeta {
    name: String,
}

#[derive(Debug, Serialize)]
struct ChatCompletionResponse {
    id: String,
    object: String,
    created: i64,
    model: String,
    choices: Vec<ChatChoice>,
    usage: UsageMetrics,
}

#[derive(Debug, Serialize)]
struct ChatChoice {
    index: u32,
    message: ChatResponseMessage,
    finish_reason: String,
}

#[derive(Debug, Serialize)]
struct ChatResponseMessage {
    role: String,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ToolCall>>,
}

#[derive(Debug, Serialize)]
struct ToolCall {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    function: ToolCallFunction,
}

#[derive(Debug, Serialize)]
struct ToolCallFunction {
    name: String,
    arguments: String,
}

#[derive(Debug, Serialize)]
struct UsageMetrics {
    prompt_tokens: u32,
    completion_tokens: u32,
    total_tokens: u32,
}

async fn chat_completions(
    State(state): State<SharedState>,
    Json(body): Json<ChatCompletionRequest>,
) -> Result<Json<ChatCompletionResponse>, (StatusCode, Json<ApiError>)> {
    let ChatCompletionRequest {
        model,
        messages,
        tools,
        stream,
    } = body;

    let query = messages
        .iter()
        .rev()
        .find(|m| m.role == "user" && !m.content.trim().is_empty())
        .map(|m| m.content.trim().to_string())
        .ok_or_else(|| http_error(StatusCode::BAD_REQUEST, "user message required"))?;

    let categories = SearchCategory::defaults();
    let request = SearchRequest {
        query: query.clone(),
        categories: categories.clone(),
        per_page: state.default_per_page,
    };

    let results = state
        .client
        .search(request)
        .await
        .map_err(|err| map_search_error(err))?;

    let summary = summarize_results(&results);
    let tool_args = serde_json::json!({
        "query": query,
        "categories": categories,
        "per_page": state.default_per_page,
    });

    let tool_call = ToolCall {
        id: format!("call_{}", Uuid::new_v4()),
        kind: "function".to_string(),
        function: ToolCallFunction {
            name: "search".to_string(),
            arguments: serde_json::to_string(&tool_args).unwrap_or_else(|_| "{}".into()),
        },
    };

    let include_tool_call = tools
        .iter()
        .any(|tool| tool.kind == "function" && tool.function.name == "search");
    let tool_calls = if include_tool_call {
        Some(vec![tool_call])
    } else {
        None
    };

    let finish_reason = if stream { "tool_calls" } else { "stop" };

    let response = ChatCompletionResponse {
        id: format!("chatcmpl-{}", Uuid::new_v4()),
        object: "chat.completion".to_string(),
        created: Utc::now().timestamp(),
        model: model.unwrap_or_else(|| "hb-gh-search-v0".to_string()),
        choices: vec![ChatChoice {
            index: 0,
            message: ChatResponseMessage {
                role: "assistant".to_string(),
                content: summary,
                tool_calls,
            },
            finish_reason: finish_reason.to_string(),
        }],
        usage: UsageMetrics::new(&messages, &results),
    };

    Ok(Json(response))
}

impl UsageMetrics {
    fn new(messages: &[ChatMessage], results: &[SearchResult]) -> Self {
        let prompt_chars: usize = messages.iter().map(|m| m.content.len()).sum();
        let completion_chars: usize = results.iter().map(|r| r.title.len() + r.url.len()).sum();
        let prompt_tokens = estimate_tokens(prompt_chars);
        let completion_tokens = estimate_tokens(completion_chars);
        Self {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
        }
    }
}

fn estimate_tokens(chars: usize) -> u32 {
    ((chars / 4).max(1)) as u32
}

fn summarize_results(results: &[SearchResult]) -> String {
    if results.is_empty() {
        return "No GitHub matches were returned".to_string();
    }

    let mut summary_lines = Vec::new();
    for result in results.iter().take(3) {
        let line = format!("{} — {}", result.title, result.url);
        summary_lines.push(line);
    }
    summary_lines.join("\n")
}

fn parse_categories(raw: Option<&str>) -> Vec<SearchCategory> {
    match raw {
        Some(value) if !value.trim().is_empty() => value
            .split(',')
            .filter_map(|part| match part.trim().to_lowercase().as_str() {
                "code" => Some(SearchCategory::Code),
                "repositories" | "repo" | "repos" => Some(SearchCategory::Repositories),
                _ => None,
            })
            .collect::<Vec<_>>(),
        _ => SearchCategory::defaults(),
    }
}

fn http_error(status: StatusCode, message: &str) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            message: message.to_string(),
        }),
    )
}

fn map_search_error(err: SearchError) -> (StatusCode, Json<ApiError>) {
    let status = match err {
        SearchError::InvalidToken => StatusCode::UNAUTHORIZED,
        SearchError::UnexpectedResponse { .. } => StatusCode::BAD_GATEWAY,
        SearchError::Http(_) => StatusCode::BAD_GATEWAY,
    };
    http_error(status, &format!("GitHub search failed: {err}"))
}
