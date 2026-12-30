use axum::{
    extract::{ws::{WebSocket, WebSocketUpgrade, Message}, State},
    response::Response,
};
use futures::{sink::SinkExt, stream::StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

use crate::game::{Color, Position, Game};
use crate::katago::{jaguar, BotMove, KataGoProcess};
use crate::log;
use crate::spirits::Spirit;
use crate::state::{AppState, PendingReview, SessionData, SessionId};

/// Messages sent from client to server
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "PascalCase")]
enum ClientMessage {
    InitGame {
        spirit: Option<String>,
        board_size: Option<usize>,
        player_color: Option<String>,
    },
    ResumeGame {
        session_id: String,
    },
    Move {
        coord: String, // e.g. "D4"
    },
    Pass,
    Resign,
    RequestReview,
}

/// Messages sent from server to client
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "PascalCase")]
enum ServerMessage {
    GameStarted {
        session_id: String,
        board_size: usize,
        board: Option<Vec<Vec<Option<String>>>>,
        last_move: Option<String>,
        move_number: usize,
    },
    BoardUpdate {
        board: Vec<Vec<Option<String>>>, // "black", "white", or null
        last_move: Option<String>,
        move_number: usize,
    },
    BotThinking,
    KoActive {
        threats: Vec<String>, // Crow only - placeholder for now
    },
    GameOver {
        /// "Black" or "White"; null when the game is drawn or could not be scored
        winner: Option<String>,
        /// "passes" or "resign"
        reason: &'static str,
        /// Points the winner won by, when the game was scored
        margin: Option<f64>,
    },
    ReviewReady {
        analysis: Vec<crate::katago::analysis::PositionAnalysis>,
        boards: Vec<Vec<Vec<Option<String>>>>,
        board_size: usize,
    },
    Error {
        message: String,
    },
}

/// WebSocket connection handler
pub async fn handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(|socket| handle_socket(socket, state))
}

/// Handle individual WebSocket connection
async fn handle_socket(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(text) = msg {
            let responses = handle_message(&state, &text, &mut sender).await;

            for response in responses {
                if let ServerMessage::Error { message } = &response {
                    log::trouble(message);
                }
                let response_json = serde_json::to_string(&response).unwrap();
                if sender.send(Message::Text(response_json)).await.is_err() {
                    return;
                }
            }
        }
    }
}

type Sender = futures::stream::SplitSink<WebSocket, Message>;

/// What the human did on their turn
#[derive(Clone, Copy)]
enum HumanTurn {
    Play(Position),
    Pass,
}

/// Handle incoming message from client
async fn handle_message(state: &Arc<AppState>, text: &str, sender: &mut Sender) -> Vec<ServerMessage> {
    let client_msg: ClientMessage = match serde_json::from_str(text) {
        Ok(msg) => msg,
        Err(e) => {
            return vec![ServerMessage::Error {
                message: format!("Invalid message: {}", e),
            }];
        }
    };

    match client_msg {
        ClientMessage::InitGame {
            spirit,
            board_size,
            player_color,
        } => {
            let spirit = spirit.unwrap_or_else(|| "dragon".to_string());
            let board_size = board_size.unwrap_or(19);
            let player_color = player_color.unwrap_or_else(|| "black".to_string());
            vec![handle_init_game(state, spirit, board_size, player_color).await]
        }

        ClientMessage::ResumeGame { session_id } => {
            vec![handle_resume_game(state, session_id).await]
        }

        ClientMessage::Move { coord } => {
            let Some(session_id) = active_session(state).await else {
                return vec![no_session()];
            };
            let board_size = {
                let sessions = state.sessions.lock().await;
                match sessions.get(&session_id) {
                    Some(s) => s.board_size,
                    None => return vec![no_session()],
                }
            };
            match KataGoProcess::parse_gtp_move(&coord, board_size) {
                Ok(position) => handle_turn(state, &session_id, HumanTurn::Play(position), sender).await,
                Err(e) => vec![ServerMessage::Error {
                    message: format!("Invalid coordinate: {}", e),
                }],
            }
        }

        ClientMessage::Pass => {
            let Some(session_id) = active_session(state).await else {
                return vec![no_session()];
            };
            handle_turn(state, &session_id, HumanTurn::Pass, sender).await
        }

        ClientMessage::Resign => handle_resign(state).await,

        ClientMessage::RequestReview => handle_request_review(state).await,
    }
}

/// The one bot game in progress, if any
async fn active_session(state: &Arc<AppState>) -> Option<SessionId> {
    state.sessions.lock().await.keys().next().cloned()
}

fn no_session() -> ServerMessage {
    ServerMessage::Error {
        message: "No active game session".to_string(),
    }
}

fn color_word(color: Color) -> &'static str {
    match color {
        Color::Black => "Black",
        Color::White => "White",
    }
}

fn color_letter(color: Color) -> &'static str {
    match color {
        Color::Black => "B",
        Color::White => "W",
    }
}

/// Handle InitGame message
async fn handle_init_game(
    state: &Arc<AppState>,
    spirit_str: String,
    board_size: usize,
    player_color_str: String,
) -> ServerMessage {
    let spirit = match Spirit::from_string(&spirit_str) {
        Some(s) => s,
        None => {
            return ServerMessage::Error {
                message: format!("Invalid spirit: {}", spirit_str),
            };
        }
    };

    let player_color = match player_color_str.to_lowercase().as_str() {
        "black" => Color::Black,
        "white" => Color::White,
        _ => {
            return ServerMessage::Error {
                message: format!("Invalid color: {}", player_color_str),
            };
        }
    };

    if board_size != 9 && board_size != 13 && board_size != 19 {
        return ServerMessage::Error {
            message: "Board size must be 9, 13, or 19".to_string(),
        };
    }

    // Spawn KataGo with spirit config. Spawning and the first commands block
    // until the nets are loaded, so keep them off the async worker threads.
    let config_path = spirit.config_file();
    let setup = tokio::task::block_in_place(|| {
        let mut process = KataGoProcess::spawn(&config_path)
            .map_err(|e| format!("Failed to spawn KataGo: {}", e))?;
        process.set_boardsize(board_size)
            .map_err(|e| format!("Failed to set board size: {}", e))?;
        process.clear_board()
            .map_err(|e| format!("Failed to clear board: {}", e))?;
        Ok::<_, String>(process)
    });
    let katago_process = match setup {
        Ok(process) => process,
        Err(message) => return ServerMessage::Error { message },
    };

    let session_id = Uuid::new_v4().to_string();
    let session_data = SessionData {
        game_state: Game::with_size(board_size),
        katago_process,
        spirit,
        board_size,
        move_number: 0,
        player_color,
        last_move: None,
        move_history: Vec::new(),
    };

    // Enforce single game — tear down any existing sessions and pending review
    let mut sessions = state.sessions.lock().await;
    sessions.clear();
    sessions.insert(session_id.clone(), session_data);
    drop(sessions);

    let mut pending = state.pending_review.lock().await;
    *pending = None;
    drop(pending);

    log::event(format!(
        "{} takes the board · {}×{} · you play {}",
        spirit.name(),
        board_size,
        board_size,
        color_word(player_color).to_lowercase()
    ));

    // The spirit plays first when the player is white
    if player_color == Color::White {
        if let Err(e) = make_bot_move(state, &session_id).await {
            return ServerMessage::Error {
                message: format!("Bot failed to make opening move: {}", e),
            };
        }
    }

    let (board, last_move, move_number) = {
        let sessions = state.sessions.lock().await;
        match sessions.get(&session_id) {
            Some(session) => (
                Some(board_to_strings(&session.game_state)),
                session.last_move.clone(),
                session.move_number,
            ),
            None => (None, None, 0),
        }
    };

    ServerMessage::GameStarted {
        session_id,
        board_size,
        board,
        last_move,
        move_number,
    }
}

/// The human's turn, then the spirit's answer.
/// Two passes in a row, by either side first, end the game.
async fn handle_turn(
    state: &Arc<AppState>,
    session_id: &SessionId,
    turn: HumanTurn,
    sender: &mut Sender,
) -> Vec<ServerMessage> {
    let spirit_passed_before = match make_human_turn(state, session_id, turn).await {
        Ok(previous_was_pass) => previous_was_pass,
        Err(e) => {
            return vec![ServerMessage::Error {
                message: format!("Invalid move: {}", e),
            }];
        }
    };
    let human_passed = matches!(turn, HumanTurn::Pass);

    // The spirit passed, and now so has the player
    if human_passed && spirit_passed_before {
        return vec![finish_by_passes(state, session_id).await];
    }

    // Show the human's turn at once, then that the spirit is thinking
    let human_update = get_board_update(state, session_id).await;
    let _ = sender
        .send(Message::Text(serde_json::to_string(&human_update).unwrap()))
        .await;
    let _ = sender
        .send(Message::Text(serde_json::to_string(&ServerMessage::BotThinking).unwrap()))
        .await;

    match make_bot_move(state, session_id).await {
        Ok(BotMove::Play(_)) => vec![get_board_update(state, session_id).await],
        Ok(BotMove::Pass) => {
            let update = get_board_update(state, session_id).await;
            if human_passed {
                vec![update, finish_by_passes(state, session_id).await]
            } else {
                vec![update]
            }
        }
        Ok(BotMove::Resign) => vec![finish_by_spirit_resigning(state, session_id).await],
        Err(e) => vec![ServerMessage::Error {
            message: format!("Bot failed to respond: {}", e),
        }],
    }
}

/// Apply the human's move or pass. Returns whether the move before it was a pass.
async fn make_human_turn(
    state: &Arc<AppState>,
    session_id: &SessionId,
    turn: HumanTurn,
) -> Result<bool, String> {
    let mut sessions = state.sessions.lock().await;
    let session = sessions.get_mut(session_id).ok_or("Session not found")?;
    let color = session.player_color;

    if session.game_state.get_turn() != color {
        return Err("Not your turn".to_string());
    }
    let previous_was_pass = session.last_move.as_deref() == Some("pass");

    let coord = match turn {
        HumanTurn::Play(position) => {
            session.game_state.place_stone(position, color)?;
            session.katago_process.play(color, position, session.board_size)?;
            KataGoProcess::position_to_gtp(position, session.board_size)
        }
        HumanTurn::Pass => {
            session.game_state.pass();
            session.katago_process.play_pass(color)?;
            "pass".to_string()
        }
    };

    session.move_history.push((color_letter(color).to_string(), coord.clone()));
    session.move_number += 1;
    log::game_move(session.move_number, "you", &coord, None);
    session.last_move = Some(coord);

    Ok(previous_was_pass)
}

/// Let the spirit take its turn, taking at least its minimum thinking time.
/// The pause happens after the session lock is released.
async fn make_bot_move(state: &Arc<AppState>, session_id: &SessionId) -> Result<BotMove, String> {
    let started = std::time::Instant::now();
    let (bot_move, spirit) = play_bot_move(state, session_id).await?;
    let remaining = spirit.min_think_time().saturating_sub(started.elapsed());
    tokio::time::sleep(remaining).await;
    Ok(bot_move)
}

/// Ask KataGo for the spirit's move and apply it
async fn play_bot_move(
    state: &Arc<AppState>,
    session_id: &SessionId,
) -> Result<(BotMove, Spirit), String> {
    let started = std::time::Instant::now();
    let mut sessions = state.sessions.lock().await;
    let session = sessions.get_mut(session_id).ok_or("Session not found")?;

    let bot_color = session.player_color.opposite();
    let board_size = session.board_size;

    // genmove blocks on KataGo's stdout, so keep it off the async worker threads
    let bot_move = tokio::task::block_in_place(|| match session.spirit {
        Spirit::Jaguar => {
            // Jaguar searches harder as the game goes on
            let visits = jaguar::get_jaguar_visits(session.move_number);
            session.katago_process.genmove_with_visits(bot_color, visits, board_size)
        }
        _ => session.katago_process.genmove(bot_color, board_size),
    })?;

    let coord = match bot_move {
        BotMove::Play(position) => {
            session.game_state.place_stone(position, bot_color)?;
            KataGoProcess::position_to_gtp(position, board_size)
        }
        BotMove::Pass => {
            session.game_state.pass();
            "pass".to_string()
        }
        // A resignation is not a move: nothing is recorded
        BotMove::Resign => return Ok((bot_move, session.spirit)),
    };

    session.move_history.push((color_letter(bot_color).to_string(), coord.clone()));
    session.move_number += 1;
    log::game_move(
        session.move_number,
        session.spirit.name(),
        &coord,
        Some(started.elapsed().as_secs_f64()),
    );
    session.last_move = Some(coord);

    Ok((bot_move, session.spirit))
}

/// Close a finished game: keep its moves for a review and drop the session
async fn close_session(state: &Arc<AppState>, session: &SessionData) {
    if !session.move_history.is_empty() {
        let mut pending = state.pending_review.lock().await;
        *pending = Some(PendingReview {
            move_history: session.move_history.clone(),
            board_size: session.board_size,
        });
    }
}

/// Both players passed: KataGo scores the board and the game is over
async fn finish_by_passes(state: &Arc<AppState>, session_id: &SessionId) -> ServerMessage {
    let Some(mut session) = state.sessions.lock().await.remove(session_id) else {
        return no_session();
    };

    let score = tokio::task::block_in_place(|| session.katago_process.final_score());
    close_session(state, &session).await;

    let moves = session.move_number;
    match score {
        Ok(score) => {
            let winner = score.winner.map(|c| color_word(c).to_string());
            match &winner {
                Some(w) => log::event(format!(
                    "both passed · {} wins by {} · {} moves",
                    w, score.margin, moves
                )),
                None => log::event(format!("both passed · a drawn game · {} moves", moves)),
            }
            ServerMessage::GameOver {
                winner,
                reason: "passes",
                margin: Some(score.margin),
            }
        }
        Err(e) => {
            log::trouble(format!("both passed, but the game could not be scored: {}", e));
            ServerMessage::GameOver {
                winner: None,
                reason: "passes",
                margin: None,
            }
        }
    }
}

/// The spirit resigned: the player wins
async fn finish_by_spirit_resigning(state: &Arc<AppState>, session_id: &SessionId) -> ServerMessage {
    let Some(session) = state.sessions.lock().await.remove(session_id) else {
        return no_session();
    };
    close_session(state, &session).await;
    log::event(format!(
        "{} resigns · you win · {} moves",
        session.spirit.name(),
        session.move_number
    ));
    ServerMessage::GameOver {
        winner: Some(color_word(session.player_color).to_string()),
        reason: "resign",
        margin: None,
    }
}

/// Handle Resign — the player forfeits, move history preserved for review
async fn handle_resign(state: &Arc<AppState>) -> Vec<ServerMessage> {
    let Some(session_id) = active_session(state).await else {
        return vec![no_session()];
    };
    let Some(session) = state.sessions.lock().await.remove(&session_id) else {
        return vec![no_session()];
    };
    close_session(state, &session).await;
    log::event(format!(
        "you resigned · {} wins · {} moves",
        session.spirit.name(),
        session.move_number
    ));
    vec![ServerMessage::GameOver {
        winner: Some(color_word(session.player_color.opposite()).to_string()),
        reason: "resign",
        margin: None,
    }]
}

/// Handle RequestReview — run KataGo analysis on the completed game
async fn handle_request_review(state: &Arc<AppState>) -> Vec<ServerMessage> {
    let pending = {
        let mut pending = state.pending_review.lock().await;
        pending.take()
    };

    let pending = match pending {
        Some(p) => p,
        None => {
            return vec![ServerMessage::Error {
                message: "No game available for review".to_string(),
            }];
        }
    };

    let move_history = pending.move_history;
    let board_size = pending.board_size;

    log::event(format!("review · reading {} positions…", move_history.len() + 1));
    let started = std::time::Instant::now();

    // Replay moves to generate board snapshots
    let boards = replay_boards(&move_history, board_size);

    // Run KataGo analysis on a blocking thread
    let moves_clone = move_history.clone();
    let config_path = format!("{}/analysis.cfg", crate::spirits::config_dir());
    let analysis_result = tokio::task::spawn_blocking(move || {
        let mut engine = crate::katago::analysis::KataGoAnalysis::spawn(&config_path)?;
        engine.analyze_game(&moves_clone, board_size)
    })
    .await;

    match analysis_result {
        Ok(Ok(analysis)) => {
            log::event(format!("review ready · {:.1}s", started.elapsed().as_secs_f64()));
            vec![ServerMessage::ReviewReady {
                analysis,
                boards,
                board_size,
            }]
        }
        Ok(Err(e)) => vec![ServerMessage::Error {
            message: format!("Analysis failed: {}", e),
        }],
        Err(e) => vec![ServerMessage::Error {
            message: format!("Analysis task panicked: {}", e),
        }],
    }
}

/// Replay move history through the game engine to produce board snapshots
fn replay_boards(
    move_history: &[(String, String)],
    board_size: usize,
) -> Vec<Vec<Vec<Option<String>>>> {
    let mut game = Game::with_size(board_size);
    let mut boards = Vec::with_capacity(move_history.len() + 1);

    // Snapshot the empty board
    boards.push(board_to_strings(&game));

    for (color_str, gtp_coord) in move_history {
        let color = if color_str == "B" {
            Color::Black
        } else {
            Color::White
        };

        if gtp_coord.to_lowercase() == "pass" {
            game.pass();
        } else if let Ok(pos) = KataGoProcess::parse_gtp_move(gtp_coord, board_size) {
            let _ = game.place_stone(pos, color);
        }

        boards.push(board_to_strings(&game));
    }

    boards
}

/// Handle ResumeGame message — client reconnecting to an existing session
async fn handle_resume_game(state: &Arc<AppState>, session_id: String) -> ServerMessage {
    let sessions = state.sessions.lock().await;
    match sessions.get(&session_id) {
        Some(session) => ServerMessage::BoardUpdate {
            board: board_to_strings(&session.game_state),
            last_move: session.last_move.clone(),
            move_number: session.move_number,
        },
        None => ServerMessage::Error {
            message: "Session expired".to_string(),
        },
    }
}

/// Convert game board to string representation
fn board_to_strings(game: &Game) -> Vec<Vec<Option<String>>> {
    game.get_board()
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    cell.map(|color| match color {
                        Color::Black => "black".to_string(),
                        Color::White => "white".to_string(),
                    })
                })
                .collect()
        })
        .collect()
}

/// Get current board update for a session
async fn get_board_update(state: &Arc<AppState>, session_id: &SessionId) -> ServerMessage {
    let sessions = state.sessions.lock().await;
    match sessions.get(session_id) {
        Some(session) => ServerMessage::BoardUpdate {
            board: board_to_strings(&session.game_state),
            last_move: session.last_move.clone(),
            move_number: session.move_number,
        },
        None => ServerMessage::Error {
            message: "Session not found".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_over_message_shapes() {
        let scored = ServerMessage::GameOver {
            winner: Some("White".to_string()),
            reason: "passes",
            margin: Some(12.5),
        };
        assert_eq!(
            serde_json::to_value(&scored).unwrap(),
            serde_json::json!({"type": "GameOver", "winner": "White", "reason": "passes", "margin": 12.5})
        );
        let resigned = ServerMessage::GameOver {
            winner: Some("Black".to_string()),
            reason: "resign",
            margin: None,
        };
        assert_eq!(
            serde_json::to_value(&resigned).unwrap(),
            serde_json::json!({"type": "GameOver", "winner": "Black", "reason": "resign", "margin": null})
        );
    }

    #[test]
    fn replay_keeps_a_snapshot_for_each_pass() {
        let history = vec![
            ("B".to_string(), "D4".to_string()),
            ("W".to_string(), "pass".to_string()),
            ("B".to_string(), "pass".to_string()),
        ];
        let boards = replay_boards(&history, 9);
        assert_eq!(boards.len(), 4);
        assert_eq!(boards[1], boards[3]);
        assert_eq!(boards[1][5][3], Some("black".to_string()));
    }
}
