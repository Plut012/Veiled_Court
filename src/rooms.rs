//! Friend rooms: anonymous two-player games relayed by the server.
//!
//! No accounts and no engine. The server only checks seat, turn order and
//! bounds; both clients apply the shared JS rules (frontend/js/rules.js) to
//! the move list.
//!
//!   POST /room            {size, client_id, color?} → {code}; the creator sits
//!                         as color (black by default), the friend takes the other
//!   GET  /room/:code      the room page (404 page if the room is unknown)
//!   WS   /room/:code/ws?cid=<client_id>

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    Json,
};
use futures::{sink::SinkExt, stream::StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::log;
use crate::state::AppState;

const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789"; // no i/l/o/0/1
const CODE_LEN: usize = 5;
const SIZES: [u64; 3] = [9, 13, 19];
const MAX_ROOMS: usize = 500;
const ROOM_TTL: Duration = Duration::from_secs(24 * 3600); // idle rooms expire after a day
const MAX_MESSAGE: usize = 512; // real messages are ~40 characters
const MAX_SOCKETS: usize = 32; // per room, players + spectators
const MAX_CLIENT_ID: usize = 64;

const NOT_FOUND_PAGE: &str = r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>The Court</title>
<link href="https://fonts.googleapis.com/css2?family=Cormorant+Garamond:ital,wght@0,400;0,600;1,400&display=swap" rel="stylesheet">
<link rel="stylesheet" href="/css/themes.css"><link rel="stylesheet" href="/css/board.css">
<link rel="stylesheet" href="/css/room.css">
</head><body><div id="room-missing" class="room-panel">
<p class="room-line">This room has faded.</p>
<a class="room-link" href="/index.html">return to the court</a>
</div></body></html>"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    Black,
    White,
    Spectator,
}

impl Seat {
    fn as_str(self) -> &'static str {
        match self {
            Seat::Black => "black",
            Seat::White => "white",
            Seat::Spectator => "spectator",
        }
    }
}

struct Conn {
    id: u64,
    seat: Seat,
    tx: mpsc::UnboundedSender<String>,
}

pub struct Room {
    size: u64,
    /// `{"x": int, "y": int}` or `{"pass": true}`; black plays even indices
    moves: Vec<Value>,
    black: Option<String>,
    white: Option<String>,
    conns: Vec<Conn>,
    result: Option<Value>,
    last_activity: Instant,
}

impl Room {
    fn new(size: u64, creator: String, creator_seat: Seat) -> Self {
        let (black, white) = match creator_seat {
            Seat::White => (None, Some(creator)),
            _ => (Some(creator), None),
        };
        Self {
            size,
            moves: Vec::new(),
            black,
            white,
            conns: Vec::new(),
            result: None,
            last_activity: Instant::now(),
        }
    }

    fn turn(&self) -> Seat {
        if self.moves.len() % 2 == 0 {
            Seat::Black
        } else {
            Seat::White
        }
    }

    fn seated_connected(&self) -> (Value, Value) {
        let connected = |seat: Seat| self.conns.iter().any(|c| c.seat == seat);
        (
            json!({"black": self.black.is_some(), "white": self.white.is_some()}),
            json!({"black": connected(Seat::Black), "white": connected(Seat::White)}),
        )
    }

    fn presence(&self) -> Value {
        let (seated, connected) = self.seated_connected();
        json!({"type": "presence", "seated": seated, "connected": connected})
    }

    fn state_for(&self, seat: Seat) -> Value {
        let (seated, connected) = self.seated_connected();
        json!({
            "type": "state",
            "size": self.size,
            "moves": self.moves,
            "you": seat.as_str(),
            "result": self.result,
            "seated": seated,
            "connected": connected,
        })
    }

    /// Send to everyone in the room, dropping connections that have gone away
    fn broadcast(&mut self, msg: &Value) {
        let text = msg.to_string();
        self.conns.retain(|c| c.tx.send(text.clone()).is_ok());
    }

    /// Seat by client id: the creator has their chosen seat, the first other
    /// client takes the empty one, everyone else watches. A reconnect with the
    /// same id gets the same seat.
    fn seat_for(&mut self, cid: &str) -> Seat {
        if cid.is_empty() {
            return Seat::Spectator;
        }
        if self.black.as_deref() == Some(cid) {
            Seat::Black
        } else if self.white.as_deref() == Some(cid) {
            Seat::White
        } else if self.white.is_none() {
            self.white = Some(cid.to_string());
            Seat::White
        } else if self.black.is_none() {
            self.black = Some(cid.to_string());
            Seat::Black
        } else {
            Seat::Spectator
        }
    }

    /// Apply one client message. Returns an error reason for the sender.
    fn handle(&mut self, seat: Seat, raw: &str) -> Result<(), &'static str> {
        if raw.chars().count() > MAX_MESSAGE {
            return Err("too_large");
        }
        let msg: Value = serde_json::from_str(raw).map_err(|_| "bad_json")?;
        let msg = msg.as_object().ok_or("bad_message")?;

        let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "ping" {
            return Ok(());
        }
        if seat == Seat::Spectator {
            return Err("spectator");
        }
        if self.result.is_some() {
            return Err("game_over");
        }

        if kind == "resign" {
            let winner = if seat == Seat::Black { "white" } else { "black" };
            let result = json!({"reason": "resign", "winner": winner});
            self.result = Some(result.clone());
            self.broadcast(&json!({"type": "end", "result": result}));
            return Ok(());
        }

        if kind != "move" && kind != "pass" {
            return Err("bad_message");
        }
        if seat != self.turn() {
            return Err("not_your_turn");
        }
        // Optional move index guards against a resend after reconnect
        if let Some(n) = msg.get("n").filter(|n| !n.is_null()) {
            if n.as_u64() != Some(self.moves.len() as u64) {
                return Err("stale");
            }
        }

        let index = self.moves.len();
        let mut announce = json!({"type": "move", "n": index});
        let stored = if kind == "move" {
            let coord = |key: &str| {
                msg.get(key)
                    .filter(|v| v.is_u64())
                    .and_then(Value::as_u64)
                    .filter(|v| *v < self.size)
            };
            let (x, y) = coord("x").zip(coord("y")).ok_or("out_of_bounds")?;
            announce["x"] = json!(x);
            announce["y"] = json!(y);
            json!({"x": x, "y": y})
        } else {
            announce["pass"] = json!(true);
            json!({"pass": true})
        };

        self.moves.push(stored);
        self.broadcast(&announce);

        let is_pass = |m: &Value| m.get("pass").is_some();
        if index >= 1 && is_pass(&self.moves[index]) && is_pass(&self.moves[index - 1]) {
            let result = json!({"reason": "passes"});
            self.result = Some(result.clone());
            self.broadcast(&json!({"type": "end", "result": result}));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Rooms {
    rooms: HashMap<String, Room>,
    next_conn_id: u64,
}

impl Rooms {
    /// Drop rooms idle for longer than ROOM_TTL with nobody connected
    fn cleanup(&mut self) {
        self.rooms
            .retain(|_, r| !(r.conns.is_empty() && r.last_activity.elapsed() > ROOM_TTL));
    }

    fn new_code(&self) -> String {
        loop {
            let code = random_code();
            if !self.rooms.contains_key(&code) {
                return code;
            }
        }
    }
}

/// A room code drawn uniformly from ALPHABET
fn random_code() -> String {
    // Largest multiple of the alphabet size below 256, so no letter is favoured
    let limit = (256 / ALPHABET.len() * ALPHABET.len()) as u8;
    let mut code = String::with_capacity(CODE_LEN);
    while code.len() < CODE_LEN {
        let bytes = *Uuid::new_v4().as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            // Bytes 6 and 8 of a v4 UUID carry fixed version and variant bits
            if i == 6 || i == 8 || *b >= limit || code.len() == CODE_LEN {
                continue;
            }
            code.push(ALPHABET[*b as usize % ALPHABET.len()] as char);
        }
    }
    code
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

/// POST /room
pub async fn create_room(State(state): State<Arc<AppState>>, body: String) -> Response {
    let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let field = |key: &str| body.as_object().and_then(|o| o.get(key));

    let size = match field("size") {
        None => 19,
        Some(v) => match v.as_u64().filter(|s| SIZES.contains(s)) {
            Some(s) => s,
            None => return error(StatusCode::BAD_REQUEST, "size must be 9, 13 or 19"),
        },
    };
    let client_id = match field("client_id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() && id.chars().count() <= MAX_CLIENT_ID => id.to_string(),
        _ => return error(StatusCode::BAD_REQUEST, "client_id required"),
    };
    let seat = match field("color").map(|c| c.as_str()) {
        None | Some(Some("black")) => Seat::Black,
        Some(Some("white")) => Seat::White,
        _ => return error(StatusCode::BAD_REQUEST, "color must be black or white"),
    };

    let mut rooms = state.rooms.lock().await;
    rooms.cleanup();
    if rooms.rooms.len() >= MAX_ROOMS {
        return error(StatusCode::SERVICE_UNAVAILABLE, "the court is full, try later");
    }
    let code = rooms.new_code();
    rooms.rooms.insert(code.clone(), Room::new(size, client_id, seat));
    log::event(format!("room {} opens · {}×{}", code, size, size));
    Json(json!({"code": code})).into_response()
}

/// GET /room/:code
pub async fn room_page(State(state): State<Arc<AppState>>, Path(code): Path<String>) -> Response {
    let exists = {
        let mut rooms = state.rooms.lock().await;
        rooms.cleanup();
        rooms.rooms.contains_key(&code)
    };
    if !exists {
        return (StatusCode::NOT_FOUND, Html(NOT_FOUND_PAGE)).into_response();
    }
    match tokio::fs::read_to_string("frontend/room.html").await {
        Ok(page) => Html(page).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "room page not found").into_response(),
    }
}

/// WS /room/:code/ws?cid=<client_id>
pub async fn room_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let cid: String = query
        .get("cid")
        .map(|c| c.chars().take(MAX_CLIENT_ID).collect())
        .unwrap_or_default();
    ws.on_upgrade(move |socket| room_socket(socket, state, code, cid))
}

async fn refuse(mut socket: WebSocket, reason: &str, close_code: u16) {
    let msg = json!({"type": "error", "reason": reason}).to_string();
    let _ = socket.send(Message::Text(msg)).await;
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code: close_code,
            reason: "".into(),
        })))
        .await;
}

async fn room_socket(socket: WebSocket, state: Arc<AppState>, code: String, cid: String) {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    // Join: take a seat, receive the state, tell everyone who is here
    let joined = {
        let mut rooms = state.rooms.lock().await;
        rooms.cleanup();
        rooms.next_conn_id += 1;
        let conn_id = rooms.next_conn_id;
        match rooms.rooms.get_mut(&code) {
            None => Err(("not_found", 4404)),
            Some(room) if room.conns.len() >= MAX_SOCKETS => Err(("full", 4429)),
            Some(room) => {
                let seat = room.seat_for(&cid);
                room.last_activity = Instant::now();
                room.conns.push(Conn {
                    id: conn_id,
                    seat,
                    tx: tx.clone(),
                });
                let _ = tx.send(room.state_for(seat).to_string());
                let presence = room.presence();
                room.broadcast(&presence);
                Ok((conn_id, seat))
            }
        }
    };
    let (conn_id, seat) = match joined {
        Ok(joined) => joined,
        Err((reason, close_code)) => return refuse(socket, reason, close_code).await,
    };

    let (mut sink, mut stream) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if sink.send(Message::Text(text)).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        let raw = match msg {
            Message::Text(raw) => raw,
            Message::Close(_) => break,
            _ => continue,
        };
        let mut rooms = state.rooms.lock().await;
        let Some(room) = rooms.rooms.get_mut(&code) else {
            break;
        };
        room.last_activity = Instant::now();
        let was_over = room.result.is_some();
        if let Err(reason) = room.handle(seat, &raw) {
            let _ = tx.send(json!({"type": "error", "reason": reason}).to_string());
        }
        if let (false, Some(result)) = (was_over, &room.result) {
            let how = match result.get("winner").and_then(Value::as_str) {
                Some(winner) => format!("{} wins by resignation", winner),
                None => "both passed".to_string(),
            };
            log::event(format!("room {} · {} · {} moves", code, how, room.moves.len()));
        }
    }

    // Leave
    {
        let mut rooms = state.rooms.lock().await;
        if let Some(room) = rooms.rooms.get_mut(&code) {
            room.conns.retain(|c| c.id != conn_id);
            room.last_activity = Instant::now();
            let presence = room.presence();
            room.broadcast(&presence);
        }
    }
    writer.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room created by "alice" as black, with alice and "bob" connected
    fn room_with_two() -> (
        Room,
        mpsc::UnboundedReceiver<String>,
        mpsc::UnboundedReceiver<String>,
    ) {
        let mut room = Room::new(9, "alice".into(), Seat::Black);
        let (atx, arx) = mpsc::unbounded_channel();
        let (btx, brx) = mpsc::unbounded_channel();
        let a = room.seat_for("alice");
        let b = room.seat_for("bob");
        assert_eq!((a, b), (Seat::Black, Seat::White));
        room.conns.push(Conn { id: 1, seat: a, tx: atx });
        room.conns.push(Conn { id: 2, seat: b, tx: btx });
        (room, arx, brx)
    }

    fn next(rx: &mut mpsc::UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&rx.try_recv().expect("a message")).unwrap()
    }

    #[test]
    fn seats_creator_then_friend_then_spectators() {
        let mut room = Room::new(19, "alice".into(), Seat::White);
        assert_eq!(room.seat_for("alice"), Seat::White);
        assert_eq!(room.seat_for("bob"), Seat::Black);
        assert_eq!(room.seat_for("carol"), Seat::Spectator);
        // A reconnect keeps the seat; no id means watching
        assert_eq!(room.seat_for("bob"), Seat::Black);
        assert_eq!(room.seat_for(""), Seat::Spectator);
    }

    #[test]
    fn moves_alternate_and_reach_both_players() {
        let (mut room, mut arx, mut brx) = room_with_two();
        assert_eq!(room.handle(Seat::White, r#"{"type":"move","x":2,"y":2}"#), Err("not_your_turn"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":2,"y":3,"n":0}"#), Ok(()));
        let expected = json!({"type": "move", "n": 0, "x": 2, "y": 3});
        assert_eq!(next(&mut arx), expected);
        assert_eq!(next(&mut brx), expected);
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":4,"y":4}"#), Err("not_your_turn"));
        assert_eq!(room.handle(Seat::White, r#"{"type":"move","x":4,"y":4}"#), Ok(()));
        assert_eq!(room.moves, vec![json!({"x": 2, "y": 3}), json!({"x": 4, "y": 4})]);
    }

    #[test]
    fn rejects_stale_out_of_bounds_and_malformed_messages() {
        let (mut room, _arx, _brx) = room_with_two();
        // A resend after reconnect carries the old index
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":0,"y":0,"n":3}"#), Err("stale"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":9,"y":0}"#), Err("out_of_bounds"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":-1,"y":0}"#), Err("out_of_bounds"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":1.5,"y":0}"#), Err("out_of_bounds"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":true,"y":0}"#), Err("out_of_bounds"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","y":0}"#), Err("out_of_bounds"));
        assert_eq!(room.handle(Seat::Black, "not json"), Err("bad_json"));
        assert_eq!(room.handle(Seat::Black, "[1,2]"), Err("bad_message"));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"dance"}"#), Err("bad_message"));
        let long = format!(r#"{{"type":"move","pad":"{}"}}"#, "x".repeat(MAX_MESSAGE));
        assert_eq!(room.handle(Seat::Black, &long), Err("too_large"));
        assert!(room.moves.is_empty());
    }

    #[test]
    fn spectators_can_ping_but_not_play() {
        let (mut room, _arx, _brx) = room_with_two();
        assert_eq!(room.handle(Seat::Spectator, r#"{"type":"ping"}"#), Ok(()));
        assert_eq!(room.handle(Seat::Spectator, r#"{"type":"move","x":0,"y":0}"#), Err("spectator"));
        assert_eq!(room.handle(Seat::Spectator, r#"{"type":"resign"}"#), Err("spectator"));
    }

    #[test]
    fn two_passes_end_the_game() {
        let (mut room, mut arx, _brx) = room_with_two();
        assert_eq!(room.handle(Seat::Black, r#"{"type":"pass"}"#), Ok(()));
        assert_eq!(next(&mut arx), json!({"type": "move", "n": 0, "pass": true}));
        assert!(room.result.is_none());
        assert_eq!(room.handle(Seat::White, r#"{"type":"pass"}"#), Ok(()));
        assert_eq!(next(&mut arx), json!({"type": "move", "n": 1, "pass": true}));
        assert_eq!(next(&mut arx), json!({"type": "end", "result": {"reason": "passes"}}));
        assert_eq!(room.handle(Seat::Black, r#"{"type":"move","x":0,"y":0}"#), Err("game_over"));
    }

    #[test]
    fn resign_names_the_other_player_winner_at_any_time() {
        let (mut room, _arx, mut brx) = room_with_two();
        // White resigns on black's turn
        assert_eq!(room.handle(Seat::White, r#"{"type":"resign"}"#), Ok(()));
        assert_eq!(
            next(&mut brx),
            json!({"type": "end", "result": {"reason": "resign", "winner": "black"}})
        );
        assert_eq!(room.handle(Seat::Black, r#"{"type":"resign"}"#), Err("game_over"));
    }

    #[test]
    fn state_and_presence_report_seats_and_connections() {
        let (mut room, _arx, brx) = room_with_two();
        let state = room.state_for(Seat::White);
        assert_eq!(state["type"], "state");
        assert_eq!(state["size"], 9);
        assert_eq!(state["you"], "white");
        assert_eq!(state["result"], Value::Null);
        assert_eq!(state["seated"], json!({"black": true, "white": true}));
        assert_eq!(state["connected"], json!({"black": true, "white": true}));

        // Bob's connection goes away: the next broadcast notices and drops it
        drop(brx);
        let presence = room.presence();
        room.broadcast(&presence);
        assert_eq!(room.presence()["connected"], json!({"black": true, "white": false}));
        assert_eq!(room.presence()["seated"], json!({"black": true, "white": true}));
    }

    #[test]
    fn codes_use_the_unambiguous_alphabet() {
        for _ in 0..200 {
            let code = random_code();
            assert_eq!(code.len(), CODE_LEN);
            assert!(code.bytes().all(|b| ALPHABET.contains(&b)), "{code}");
        }
    }

    #[test]
    fn cleanup_keeps_fresh_and_occupied_rooms() {
        let mut rooms = Rooms::default();
        rooms.rooms.insert("fresh".into(), Room::new(9, "a".into(), Seat::Black));
        let (occupied, _arx, _brx) = room_with_two();
        rooms.rooms.insert("busy".into(), occupied);
        if let Some(long_ago) = Instant::now().checked_sub(ROOM_TTL + Duration::from_secs(1)) {
            let mut stale = Room::new(9, "a".into(), Seat::Black);
            stale.last_activity = long_ago;
            rooms.rooms.insert("stale".into(), stale);
            rooms.rooms.get_mut("busy").unwrap().last_activity = long_ago;
        }
        rooms.cleanup();
        assert!(rooms.rooms.contains_key("fresh"));
        assert!(rooms.rooms.contains_key("busy"));
        assert!(!rooms.rooms.contains_key("stale"));
    }
}
