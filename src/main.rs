use anyhow::Context;
use axum::{extract, response::IntoResponse, routing};
use tokio::signal;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};

use tracing::{error, info, info_span, level_filters::LevelFilter};
use tracing_subscriber::prelude::*;

fn init() -> anyhow::Result<()> {
    use std::io::IsTerminal;
    let is_tty = std::io::stdout().is_terminal();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .with(tracing_subscriber::fmt::layer().with_ansi(is_tty))
        .try_init()?;

    Ok(())
}

async fn hi() -> impl IntoResponse {
    "hello"
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init()?;

    let dburl = std::env::var("DATABASE_URL").ok();
    let pool = sqlx::postgres::PgPool::connect(dburl.as_deref().unwrap_or("localhost:5432"))
        .await
        .context("Failed to connect to database")?;

    sqlx::migrate!()
        .run(&pool)
        .await
        .context("Failed to apply migrations")?;

    let addr: std::net::SocketAddr = std::env::var("ADDRESS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or_else(|| "[::1]:8080".parse().unwrap());

    let cors = CorsLayer::new().allow_methods(Any).allow_origin(Any);

    let app = axum::Router::new()
        .route("/", routing::get(hi))
        .layer(cors)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &axum::http::Request<_>| {
                    // Log the matched route's path (with placeholders not filled in).
                    // Use request.uri() or OriginalUri if you want the real path.
                    let matched_path = request
                        .extensions()
                        .get::<extract::MatchedPath>()
                        .map(extract::MatchedPath::as_str);

                    info_span!(
                        "http_request",
                        method = ?request.method(),
                        matched_path,
                    )
                })
                .on_response(|response: &axum::response::Response, latency, _span: &_| {
                    let status = response.status();
                    if status.is_success() || status.is_redirection() || status.is_informational() {
                        tracing::info!(?latency, ?status, "Request complete");
                    } else {
                        tracing::warn!(?latency, ?status, "Request complete");
                    }
                })
                .on_failure(|error, latency, _span: &_| {
                    error!(?latency, ?error, "Error");
                }),
        );

    info!("listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .unwrap();

    Ok(())
}
