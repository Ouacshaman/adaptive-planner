mod api;
mod ui;

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::json;

use crate::error::Error;
use crate::planner::Planner;

#[derive(Clone)]
pub struct AppState {
    pub planner: Planner,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(ui::today))
        .route("/today", get(ui::today))
        .route("/upcoming", get(ui::upcoming))
        .route("/tasks", get(ui::tasks).post(ui::create_task))
        .route("/tasks/:id", post(ui::update_task))
        .route("/tasks/:id/delete", post(ui::delete_task))
        .route("/tasks/:id/done", post(ui::done))
        .route("/tasks/:id/skip", post(ui::skip))
        .route("/tasks/:id/snooze", post(ui::snooze))
        .route("/completed", get(ui::completed))
        .route("/hours", get(ui::hours).post(ui::save_hours))
        .route("/plan/generate", post(ui::generate))
        .route("/blocks", post(ui::add_block))
        .route("/blocks/:id/delete", post(ui::delete_block))
        .route("/api/health", get(api::health))
        .route("/api/tasks", get(api::list_tasks).post(api::create_task))
        .route(
            "/api/tasks/:id",
            get(api::get_task)
                .patch(api::update_task)
                .delete(api::delete_task),
        )
        .route("/api/tasks/:id/complete", post(api::complete_task))
        .route("/api/tasks/:id/skip", post(api::skip_task))
        .route("/api/tasks/:id/snooze", post(api::snooze_task))
        .route("/api/overdue", get(api::overdue))
        .route("/api/at-risk", get(api::at_risk))
        .route("/api/plan", get(api::get_plan))
        .route("/api/plan/today", get(api::plan_today))
        .route("/api/plan/week", get(api::plan_week))
        .route("/api/plan/generate", post(api::generate_plan))
        .route(
            "/api/availability",
            get(api::get_availability).put(api::put_availability),
        )
        .route("/api/blocks", get(api::list_blocks).post(api::create_block))
        .route("/api/blocks/:id", axum::routing::delete(api::delete_block))
        .route("/api/history", get(api::history))
        .route(
            "/api/settings",
            get(api::get_settings).put(api::put_settings),
        )
        .route("/static/*path", get(static_file))
        .route("/favicon.ico", get(favicon))
        .fallback(ui::not_found)
        .with_state(state)
}

pub async fn serve(planner: Planner, bind: &str, port: u16) -> Result<(), Error> {
    let app = router(AppState { planner });
    let addr = format!("{bind}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|err| Error::Invalid(format!("could not listen on {addr}: {err}")))?;
    tracing::info!("Adaptive Planner listening on http://{addr}");
    if bind == "0.0.0.0" {
        if let Some(ip) = lan_ip() {
            tracing::info!("On this network, try http://{ip}:{port}");
        }
        tracing::info!("Bound to every interface. There is no login; use a trusted network.");
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|err| Error::Invalid(format!("server stopped: {err}")))?;
    Ok(())
}

fn lan_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

pub struct Html(pub String);

impl IntoResponse for Html {
    fn into_response(self) -> Response {
        (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            self.0,
        )
            .into_response()
    }
}

pub fn json_err(err: Error) -> Response {
    if err.status().is_server_error() {
        tracing::error!(error = %err, detail = ?err, "request failed");
    }
    (
        err.status(),
        axum::Json(json!({ "error": err.to_string() })),
    )
        .into_response()
}

fn static_bytes(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "css/app.css" => Some((
            "text/css; charset=utf-8",
            include_bytes!("../../static/css/app.css"),
        )),
        "js/app.js" => Some((
            "application/javascript; charset=utf-8",
            include_bytes!("../../static/js/app.js"),
        )),
        "js/htmx.min.js" => Some((
            "application/javascript",
            include_bytes!("../../static/js/htmx.min.js"),
        )),
        "manifest.webmanifest" => Some((
            "application/manifest+json",
            include_bytes!("../../static/manifest.webmanifest"),
        )),
        "favicon.svg" => Some(("image/svg+xml", include_bytes!("../../static/favicon.svg"))),
        "icon-180.png" => Some(("image/png", include_bytes!("../../static/icon-180.png"))),
        _ => None,
    }
}

async fn static_file(axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    match static_bytes(path.trim_start_matches('/')) {
        Some((mime, bytes)) => Response::builder()
            .status(StatusCode::OK)
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static(mime.split(';').next().unwrap_or(mime)),
            )
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn favicon() -> Response {
    static_file(axum::extract::Path("favicon.svg".into())).await
}
