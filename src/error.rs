use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorTemplate<'a> {
    status: u16,
    message: &'a str,
    current_user: Option<crate::models::User>,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            AppError::NotFound => (StatusCode::NOT_FOUND, "Page not found".to_string()),
            AppError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "You need to be signed in to do that".to_string(),
            ),
            AppError::Forbidden => (
                StatusCode::FORBIDDEN,
                "You don't have permission to do that".to_string(),
            ),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
            AppError::Database(e) => {
                tracing::error!("database error: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong".to_string(),
                )
            }
            AppError::Other(e) => {
                tracing::error!("error: {e:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Something went wrong".to_string(),
                )
            }
        };

        let tpl = ErrorTemplate {
            status: status.as_u16(),
            message: &message,
            current_user: None,
        };
        match tpl.render() {
            Ok(html) => (status, Html(html)).into_response(),
            Err(_) => (status, message).into_response(),
        }
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// Render an askama template into an axum HTML response.
pub fn render<T: Template>(tpl: T) -> AppResult<Html<String>> {
    tpl.render()
        .map(Html)
        .map_err(|e| AppError::Other(anyhow::anyhow!("template render error: {e}")))
}
