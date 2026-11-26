pub mod account;
pub mod admin;
pub mod auth;
pub mod comments;
pub mod pages;
pub mod subtitles;
pub mod upload;

use axum::Router;

use crate::AppState;

pub fn build_router() -> Router<AppState> {
    Router::new()
        .merge(pages::router())
        .merge(auth::router())
        .merge(upload::router())
        .merge(account::router())
        .merge(comments::router())
        .merge(admin::router())
        .merge(subtitles::router())
}
