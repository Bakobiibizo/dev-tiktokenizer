use std::{env, sync::Arc};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{header::AUTHORIZATION, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tiktoken_rs::CoreBPE;

pub const API_VERSION: &str = "v1";

#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub default_encoding: String,
    pub api_key: Option<String>,
    pub max_input_bytes: usize,
    pub max_batch_items: usize,
    pub max_body_bytes: usize,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            host: env::var("API_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            port: parse_env("API_PORT", 7105)?,
            default_encoding: env::var("DEFAULT_ENCODING").unwrap_or_else(|_| "cl100k_base".into()),
            api_key: env::var("API_KEY").ok().filter(|value| !value.is_empty()),
            max_input_bytes: parse_env("MAX_INPUT_BYTES", 1_048_576)?,
            max_batch_items: parse_env("MAX_BATCH_ITEMS", 128)?,
            max_body_bytes: parse_env("MAX_BODY_BYTES", 2_097_152)?,
        })
    }
}

fn parse_env<T: std::str::FromStr>(name: &str, default: T) -> anyhow::Result<T>
where
    T::Err: std::fmt::Display,
{
    match env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|err| anyhow::anyhow!("invalid {name}: {err}")),
        Err(_) => Ok(default),
    }
}

#[derive(Clone)]
pub struct AppState {
    config: Config,
    default_bpe: Arc<CoreBPE>,
}

impl AppState {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let default_bpe = Arc::new(encoding(&config.default_encoding)?);
        Ok(Self {
            config,
            default_bpe,
        })
    }
}

#[derive(Serialize)]
struct ServiceInfo {
    status: &'static str,
    api_version: &'static str,
    crate_version: &'static str,
    tokenizer: &'static str,
    default_encoding: String,
}

#[derive(Deserialize)]
pub struct TokenizeRequest {
    pub input: String,
    #[serde(default)]
    pub encoding: Option<String>,
}

#[derive(Deserialize)]
pub struct BatchTokenizeRequest {
    pub inputs: Vec<String>,
    #[serde(default)]
    pub encoding: Option<String>,
}

#[derive(Deserialize)]
pub struct DecodeRequest {
    pub ids: Vec<usize>,
    #[serde(default)]
    pub encoding: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct TokenizeResponse {
    pub encoding: String,
    pub ids: Vec<usize>,
    pub count: usize,
}

#[derive(Serialize)]
struct BatchTokenizeResponse {
    encoding: String,
    results: Vec<TokenizeResponse>,
}

#[derive(Serialize)]
struct DecodeResponse {
    encoding: String,
    text: String,
}

#[derive(Serialize)]
struct ApiError<'a> {
    error: &'a str,
}

pub fn app(state: AppState) -> Router {
    let limit = state.config.max_body_bytes;
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/v1", get(info))
        .route("/v1/tokenize", post(tokenize))
        .route("/v1/tokenize/batch", post(tokenize_batch))
        .route("/v1/decode", post(decode))
        .layer(DefaultBodyLimit::max(limit))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

async fn authenticate(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let Some(key) = state.config.api_key.as_deref() else {
        return next.run(request).await;
    };
    let expected = format!("Bearer {key}");
    if request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(&expected)
    {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(ApiError {
                error: "unauthorized",
            }),
        )
            .into_response()
    }
}

async fn health() -> &'static str {
    "ok"
}
async fn ready() -> &'static str {
    "ready"
}

async fn info(State(state): State<AppState>) -> Json<ServiceInfo> {
    Json(ServiceInfo {
        status: "ok",
        api_version: API_VERSION,
        crate_version: env!("CARGO_PKG_VERSION"),
        tokenizer: concat!("tiktoken-rs/", env!("TIKTOKEN_RS_VERSION")),
        default_encoding: state.config.default_encoding,
    })
}

async fn tokenize(State(state): State<AppState>, Json(request): Json<TokenizeRequest>) -> Response {
    match tokenize_one(&state, request.input, request.encoding.as_deref()) {
        Ok(value) => Json(value).into_response(),
        Err(value) => bad_request(&value),
    }
}

async fn tokenize_batch(
    State(state): State<AppState>,
    Json(request): Json<BatchTokenizeRequest>,
) -> Response {
    if request.inputs.len() > state.config.max_batch_items {
        return bad_request("batch exceeds MAX_BATCH_ITEMS");
    }
    let selected = request
        .encoding
        .as_deref()
        .unwrap_or(&state.config.default_encoding)
        .to_owned();
    let mut results = Vec::with_capacity(request.inputs.len());
    for input in request.inputs {
        match tokenize_one(&state, input, Some(&selected)) {
            Ok(value) => results.push(value),
            Err(value) => return bad_request(&value),
        }
    }
    Json(BatchTokenizeResponse {
        encoding: selected,
        results,
    })
    .into_response()
}

async fn decode(State(state): State<AppState>, Json(request): Json<DecodeRequest>) -> Response {
    let selected = request
        .encoding
        .as_deref()
        .unwrap_or(&state.config.default_encoding);
    let bpe = match select_encoding(&state, selected) {
        Ok(v) => v,
        Err(e) => return bad_request(&e.to_string()),
    };
    match bpe.decode(request.ids) {
        Ok(text) => Json(DecodeResponse {
            encoding: selected.to_owned(),
            text,
        })
        .into_response(),
        Err(_) => bad_request("token sequence cannot be decoded"),
    }
}

fn tokenize_one(
    state: &AppState,
    input: String,
    selected: Option<&str>,
) -> Result<TokenizeResponse, String> {
    if input.len() > state.config.max_input_bytes {
        return Err("input exceeds MAX_INPUT_BYTES".into());
    }
    let name = selected.unwrap_or(&state.config.default_encoding);
    let bpe = select_encoding(state, name).map_err(|e| e.to_string())?;
    let ids = bpe.encode_with_special_tokens(&input);
    let count = ids.len();
    Ok(TokenizeResponse {
        encoding: name.to_owned(),
        ids,
        count,
    })
}

fn select_encoding(state: &AppState, name: &str) -> anyhow::Result<Arc<CoreBPE>> {
    if name == state.config.default_encoding {
        Ok(state.default_bpe.clone())
    } else {
        Ok(Arc::new(encoding(name)?))
    }
}

fn encoding(name: &str) -> anyhow::Result<CoreBPE> {
    match name {
        "cl100k_base" => tiktoken_rs::cl100k_base(),
        "p50k_base" => tiktoken_rs::p50k_base(),
        "p50k_edit" => tiktoken_rs::p50k_edit(),
        "r50k_base" | "gpt2" => tiktoken_rs::r50k_base(),
        "o200k_base" => tiktoken_rs::o200k_base(),
        _ => anyhow::bail!("unsupported encoding; use cl100k_base, p50k_base, p50k_edit, r50k_base, gpt2, or o200k_base"),
    }.map_err(|e| anyhow::anyhow!(e.to_string()))
}

fn bad_request(message: &str) -> Response {
    let message: &'static str = Box::leak(message.to_owned().into_boxed_str());
    (StatusCode::BAD_REQUEST, Json(ApiError { error: message })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::Request};
    use tower::ServiceExt;

    fn test_state() -> AppState {
        AppState::new(Config {
            host: "127.0.0.1".into(),
            port: 0,
            default_encoding: "cl100k_base".into(),
            api_key: None,
            max_input_bytes: 128,
            max_batch_items: 2,
            max_body_bytes: 1024,
        })
        .unwrap()
    }

    async fn json_request(path: &str, body: &str) -> (StatusCode, serde_json::Value) {
        let response = app(test_state())
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn cl100k_conformance_vector() {
        let (status, body) = json_request("/v1/tokenize", r#"{"input":"hello world"}"#).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ids"], serde_json::json!([15339, 1917]));
    }

    #[tokio::test]
    async fn unicode_round_trips() {
        for text in ["naïve café", "こんにちは🌍", "👨‍👩‍👧‍👦", "مرحبا"]
        {
            let response = tokenize_one(&test_state(), text.into(), None).unwrap();
            let decoded = test_state().default_bpe.decode(response.ids).unwrap();
            assert_eq!(decoded, text);
        }
    }

    #[tokio::test]
    async fn rejects_unknown_encoding_and_oversized_batch() {
        assert_eq!(
            json_request("/v1/tokenize", r#"{"input":"x","encoding":"made-up"}"#)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            json_request("/v1/tokenize/batch", r#"{"inputs":["a","b","c"]}"#)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn auth_is_enforced_when_configured() {
        let mut state = test_state();
        state.config.api_key = Some("secret".into());
        let unauthorized = app(state.clone())
            .oneshot(Request::get("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        let authorized = app(state)
            .oneshot(
                Request::get("/health")
                    .header(AUTHORIZATION, "Bearer secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::OK);
    }
}
