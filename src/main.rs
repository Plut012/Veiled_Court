use axum::{
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Router,
};
use std::{net::SocketAddr, sync::Arc};
use tower_http::services::ServeDir;

mod game;
mod katago;
mod rooms;
mod spirits;
mod state;
mod ws;

use state::AppState;

async fn health() -> &'static str {
    "ok"
}

/// The veil: "touch to enter", then on to the selection screen
async fn entrance() -> Response {
    match tokio::fs::read_to_string("frontend/entrance.html").await {
        Ok(page) => Html(page).into_response(),
        Err(_) => Html("<h1>Veiled Court</h1><p>Frontend not found</p>").into_response(),
    }
}

#[tokio::main]
async fn main() {
    println!("Veiled Court — starting server...");

    let state = Arc::new(AppState::new());

    let app = Router::new()
        .route("/", get(entrance))
        .route("/ws", get(ws::handler))
        .route("/health", get(health))
        .route("/room", post(rooms::create_room))
        .route("/room/:code", get(rooms::room_page))
        .route("/room/:code/ws", get(rooms::room_ws))
        .fallback_service(ServeDir::new("frontend"))
        .with_state(state);

    // Bind dual-stack ([::] accepts IPv4 too on Linux) so localhost works over
    // both v4 and v6 — rootless podman's pasta forwards ::1 into the container.
    // Fall back to IPv4 alone on hosts without IPv6.
    let dual_stack: SocketAddr = "[::]:3000".parse().unwrap();
    let ipv4_only: SocketAddr = "0.0.0.0:3000".parse().unwrap();
    let listener = match tokio::net::TcpListener::bind(dual_stack).await {
        Ok(listener) => listener,
        Err(_) => tokio::net::TcpListener::bind(ipv4_only)
            .await
            .expect("could not bind port 3000"),
    };
    println!("Server running on http://localhost:3000");

    axum::serve(listener, app).await.unwrap();
}
