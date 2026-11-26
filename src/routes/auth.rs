use askama::Template;
use axum::extract::State;
use axum::response::{Html, IntoResponse, Redirect};
use axum::routing::{get, post};
use axum::{Form, Router};
use axum_extra::extract::cookie::CookieJar;

use crate::auth::{self, OptionalUser};
use crate::error::{render, AppResult};
use crate::models::{LoginForm, RegisterForm, User};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/register", get(register_form).post(register_submit))
        .route("/login", get(login_form).post(login_submit))
        .route("/logout", post(logout))
}

#[derive(Template)]
#[template(path = "register.html")]
struct RegisterTemplate {
    current_user: Option<User>,
    error: Option<String>,
}

async fn register_form(OptionalUser(current_user): OptionalUser) -> AppResult<Html<String>> {
    render(RegisterTemplate {
        current_user,
        error: None,
    })
}

async fn register_submit(
    State(state): State<AppState>,
    Form(form): Form<RegisterForm>,
) -> AppResult<impl IntoResponse> {
    let username = form.username.trim().to_string();
    let email = form.email.trim().to_lowercase();

    if username.len() < 3 || form.password.len() < 8 {
        return Ok(render(RegisterTemplate {
            current_user: None,
            error: Some(
                "Username must be at least 3 characters and password at least 8.".to_string(),
            ),
        })?
        .into_response());
    }

    let password_hash = auth::hash_password(&form.password)
        .map_err(|e| crate::error::AppError::Other(e))?;

    let result = sqlx::query_as::<_, User>(
        "INSERT INTO users (username, email, password_hash) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(&username)
    .bind(&email)
    .bind(&password_hash)
    .fetch_one(&state.db)
    .await;

    let user = match result {
        Ok(u) => u,
        Err(_) => {
            return Ok(render(RegisterTemplate {
                current_user: None,
                error: Some("That username or email is already taken.".to_string()),
            })?
            .into_response());
        }
    };

    let cookie = auth::session_cookie(user.id, &state.cfg.jwt_secret)
        .map_err(crate::error::AppError::Other)?;
    let jar = CookieJar::new().add(cookie);
    Ok((jar, Redirect::to("/")).into_response())
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    current_user: Option<User>,
    error: Option<String>,
}

async fn login_form(OptionalUser(current_user): OptionalUser) -> AppResult<Html<String>> {
    render(LoginTemplate {
        current_user,
        error: None,
    })
}

async fn login_submit(
    State(state): State<AppState>,
    Form(form): Form<LoginForm>,
) -> AppResult<impl IntoResponse> {
    let email = form.email.trim().to_lowercase();

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
        .bind(&email)
        .fetch_optional(&state.db)
        .await?;

    let invalid = || async {
        render(LoginTemplate {
            current_user: None,
            error: Some("Incorrect email or password.".to_string()),
        })
    };

    let Some(user) = user else {
        return Ok(invalid().await?.into_response());
    };

    if user.is_banned || !auth::verify_password(&form.password, &user.password_hash) {
        return Ok(invalid().await?.into_response());
    }

    let cookie = auth::session_cookie(user.id, &state.cfg.jwt_secret)
        .map_err(crate::error::AppError::Other)?;
    let jar = CookieJar::new().add(cookie);
    Ok((jar, Redirect::to("/")).into_response())
}

async fn logout() -> impl IntoResponse {
    let jar = CookieJar::new().add(auth::logout_cookie());
    (jar, Redirect::to("/"))
}
