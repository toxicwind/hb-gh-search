pub mod self_improver;

pub use self_improver::{
    AcceptanceDecision, MetricEntry, MetricsSnapshot, NoveltyDescriptor, SelfImprover,
    SelfImproverError, SelfImproverState, VariantBrief, VariantRecord, DEFAULT_NOVELTY_THRESHOLD,
    LINEAGE_LOG, METRICS_DIR,
};

use std::{cmp::Ordering, time::Duration};

use chrono::{DateTime, Utc};
use futures::future::{join_all, BoxFuture};
use futures::FutureExt;
use reqwest::{header, Client, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;
use tracing::instrument;
use urlencoding::encode;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SearchCategory {
    Repositories,
    Code,
}

impl SearchCategory {
    pub fn defaults() -> Vec<Self> {
        vec![Self::Repositories, Self::Code]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    pub categories: Vec<SearchCategory>,
    pub per_page: u32,
}

impl SearchRequest {
    pub fn normalized_categories(&self) -> Vec<SearchCategory> {
        if self.categories.is_empty() {
            SearchCategory::defaults()
        } else {
            self.categories.clone()
        }
    }
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            categories: SearchCategory::defaults(),
            per_page: 10,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchResult {
    pub category: SearchCategory,
    pub title: String,
    pub subtitle: Option<String>,
    pub url: String,
    pub repository: String,
    pub path: Option<String>,
    pub stars: Option<u64>,
    pub language: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
    pub score: f64,
    pub score_breakdown: ScoreBreakdown,
    pub snippet: Option<String>,
    pub highlights: Vec<String>,
}

impl SearchResult {
    fn by_score_desc(a: &SearchResult, b: &SearchResult) -> Ordering {
        b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ScoreBreakdown {
    pub base: f64,
    pub stars: f64,
    pub recency: f64,
    pub text_match: f64,
    pub fusion: f64,
}

impl ScoreBreakdown {
    pub fn total(&self) -> f64 {
        (self.base * 0.6)
            + (self.stars * 0.15)
            + (self.recency * 0.15)
            + (self.text_match * 0.1)
            + self.fusion
    }
}

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("invalid GitHub token")]
    InvalidToken,
    #[error("unexpected status code {status}: {body}")]
    UnexpectedResponse { status: StatusCode, body: String },
}

pub type Result<T> = std::result::Result<T, SearchError>;

pub struct GitHubSearchClient {
    http: Client,
    token: Option<String>,
    base_url: String,
}

impl GitHubSearchClient {
    pub fn new(token: Option<String>) -> Self {
        let http = Client::builder()
            .user_agent("hb-gh-search/0.1 (+https://github.com/hypebrut)")
            .timeout(Duration::from_secs(15))
            .build()
            .expect("failed to build http client");

        Self {
            http,
            token,
            base_url: "https://api.github.com".to_string(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    #[instrument(name = "github_search", skip(self), fields(query = %request.query))]
    pub async fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>> {
        let categories = request.normalized_categories();
        let per_page = request.per_page.max(1).min(50);
        let query = request.query.trim().to_string();

        let tasks: Vec<BoxFuture<'_, Result<Vec<SearchResult>>>> = categories
            .iter()
            .map(|category| match category {
                SearchCategory::Repositories => {
                    self.search_repositories(query.clone(), per_page).boxed()
                }
                SearchCategory::Code => self.search_code(query.clone(), per_page).boxed(),
            })
            .collect();

        let mut bucketed = Vec::new();
        for outcome in join_all(tasks).await {
            bucketed.push(outcome?);
        }

        let mut aggregated = Vec::new();
        for bucket in bucketed.into_iter() {
            for (rank, mut result) in bucket.into_iter().enumerate() {
                let fusion = 1.0 / (60.0 + rank as f64 + 1.0);
                result.score_breakdown.fusion = fusion;
                result.score = result.score_breakdown.total();
                aggregated.push(result);
            }
        }

        aggregated.sort_by(SearchResult::by_score_desc);
        Ok(aggregated)
    }

    async fn search_repositories(&self, query: String, per_page: u32) -> Result<Vec<SearchResult>> {
        let response: GitHubSearchResponse<RepositoryItem> = self
            .request("search/repositories", &query, per_page)
            .await?;

        if response.incomplete_results {
            tracing::warn!(
                target: "hb-gh-search",
                total = response.total_count,
                "Repository results truncated"
            );
        }

        Ok(response
            .items
            .into_iter()
            .map(|item| {
                let breakdown = repo_breakdown(&item);
                let updated = item
                    .updated_at
                    .as_deref()
                    .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
                    .map(|dt| dt.with_timezone(&Utc));

                SearchResult {
                    category: SearchCategory::Repositories,
                    title: item.full_name.clone(),
                    subtitle: item.description.clone(),
                    url: item.html_url.clone(),
                    repository: item.full_name.clone(),
                    path: None,
                    stars: Some(item.stargazers_count),
                    language: item.language.clone(),
                    updated_at: updated,
                    score: breakdown.total(),
                    score_breakdown: breakdown,
                    snippet: item.description.clone(),
                    highlights: Vec::new(),
                }
            })
            .collect())
    }

    async fn search_code(&self, query: String, per_page: u32) -> Result<Vec<SearchResult>> {
        let response: GitHubSearchResponse<CodeItem> = self
            .request_with_accept(
                "search/code",
                &query,
                per_page,
                Some("application/vnd.github.text-match+json"),
            )
            .await?;

        if response.incomplete_results {
            tracing::warn!(
                target: "hb-gh-search",
                total = response.total_count,
                "Code results truncated"
            );
        }

        Ok(response
            .items
            .into_iter()
            .map(|item| {
                let snippet = item
                    .text_matches
                    .as_ref()
                    .and_then(|matches| matches.first())
                    .map(|m| m.fragment.clone());
                let highlights: Vec<String> = item
                    .text_matches
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .flat_map(|m| m.matches.into_iter())
                    .map(|capture| capture.text)
                    .collect();
                let breakdown = code_breakdown(&item, highlights.len());
                let updated = item
                    .repository
                    .updated_at
                    .as_deref()
                    .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
                    .map(|dt| dt.with_timezone(&Utc));

                SearchResult {
                    category: SearchCategory::Code,
                    title: format!("{} :: {}", item.repository.full_name, item.path),
                    subtitle: Some(item.name.clone()),
                    url: item.html_url.clone(),
                    repository: item.repository.full_name.clone(),
                    path: Some(item.path.clone()),
                    stars: item.repository.stargazers_count,
                    language: item.language,
                    updated_at: updated,
                    score: breakdown.total(),
                    score_breakdown: breakdown,
                    snippet,
                    highlights,
                }
            })
            .collect())
    }

    async fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &str,
        per_page: u32,
    ) -> Result<T> {
        self.request_with_accept(path, query, per_page, None).await
    }

    async fn request_with_accept<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &str,
        per_page: u32,
        accept: Option<&str>,
    ) -> Result<T> {
        let encoded_query = encode(query);
        let url = format!(
            "{base}/{path}?q={query}&per_page={per_page}",
            base = self.base_url,
            path = path,
            query = encoded_query,
            per_page = per_page,
        );

        let mut headers = header::HeaderMap::new();
        if let Some(value) = accept {
            headers.insert(
                header::ACCEPT,
                header::HeaderValue::from_str(value).unwrap(),
            );
        }
        headers.insert(
            header::USER_AGENT,
            header::HeaderValue::from_static("hb-gh-search/0.1"),
        );

        if let Some(token) = &self.token {
            let value = format!("Bearer {}", token);
            let header_value =
                header::HeaderValue::from_str(&value).map_err(|_| SearchError::InvalidToken)?;
            headers.insert(header::AUTHORIZATION, header_value);
        }

        let response = self.http.get(url).headers(headers).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(SearchError::UnexpectedResponse { status, body });
        }

        Ok(response.json::<T>().await?)
    }
}

#[derive(Debug, Deserialize)]
struct GitHubSearchResponse<T> {
    total_count: u64,
    incomplete_results: bool,
    items: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct RepositoryItem {
    full_name: String,
    description: Option<String>,
    html_url: String,
    stargazers_count: u64,
    language: Option<String>,
    updated_at: Option<String>,
    score: f64,
}

#[derive(Debug, Deserialize)]
struct CodeItem {
    name: String,
    path: String,
    html_url: String,
    repository: RepositoryRef,
    score: f64,
    #[serde(default)]
    text_matches: Option<Vec<TextMatch>>,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RepositoryRef {
    full_name: String,
    #[serde(default)]
    stargazers_count: Option<u64>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct TextMatch {
    fragment: String,
    matches: Vec<TextMatchCapture>,
}

#[derive(Clone, Debug, Deserialize)]
struct TextMatchCapture {
    text: String,
}

fn repo_breakdown(item: &RepositoryItem) -> ScoreBreakdown {
    ScoreBreakdown {
        base: item.score,
        stars: star_bonus(item.stargazers_count),
        recency: recency_bonus(item.updated_at.as_deref()),
        text_match: 0.0,
        fusion: 0.0,
    }
}

fn code_breakdown(item: &CodeItem, match_count: usize) -> ScoreBreakdown {
    ScoreBreakdown {
        base: item.score,
        stars: star_bonus(item.repository.stargazers_count.unwrap_or(0)),
        recency: recency_bonus(item.repository.updated_at.as_deref()),
        text_match: highlight_bonus(match_count),
        fusion: 0.0,
    }
}

fn star_bonus(stars: u64) -> f64 {
    (stars as f64).ln_1p().min(6.0)
}

fn recency_bonus(updated_at: Option<&str>) -> f64 {
    updated_at
        .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
        .map(|dt| {
            let delta = Utc::now() - dt.with_timezone(&Utc);
            let age_days = delta.num_days().max(0) as f64;
            let freshness = ((365.0 - age_days) / 365.0).clamp(0.0, 1.0);
            freshness * 6.0
        })
        .unwrap_or(0.0)
}

fn highlight_bonus(count: usize) -> f64 {
    (count.min(6) as f64) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_breakdown_prefers_popular() {
        let popular = RepositoryItem {
            full_name: "popular/tool".to_string(),
            description: None,
            html_url: String::new(),
            stargazers_count: 10_000,
            language: None,
            updated_at: None,
            score: 10.0,
        };
        let niche = RepositoryItem {
            full_name: "niche/tool".to_string(),
            description: None,
            html_url: String::new(),
            stargazers_count: 10,
            language: None,
            updated_at: None,
            score: 10.0,
        };

        assert!(repo_breakdown(&popular).total() > repo_breakdown(&niche).total());
    }

    #[test]
    fn recency_bonus_prefers_newer() {
        let recent = recency_bonus(Some("2025-10-01T00:00:00Z"));
        let old = recency_bonus(Some("2020-01-01T00:00:00Z"));
        assert!(recent > old);
    }
}
