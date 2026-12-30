use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use crate::game::{Color, Position};

pub mod analysis;
pub mod jaguar;
pub mod crow;

fn color_name(color: Color) -> &'static str {
    match color {
        Color::Black => "black",
        Color::White => "white",
    }
}

/// Whether a line of KataGo's stderr reports a problem (as opposed to startup narration)
fn is_problem(line: &str) -> bool {
    let lower = line.to_lowercase();
    ["warning", "error", "terminate", "what()", "exception", "failed"]
        .iter()
        .any(|word| lower.contains(word))
}

/// What the engine did on its turn
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotMove {
    Play(Position),
    Pass,
    Resign,
}

/// The result of a game scored after both players passed
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinalScore {
    /// None for a drawn game
    pub winner: Option<Color>,
    pub margin: f64,
}

impl FinalScore {
    /// Parse a GTP final_score answer: "B+3.5", "W+12", or "0" for a draw
    pub fn parse(response: &str) -> Option<Self> {
        let response = response.trim();
        if response == "0" || response.eq_ignore_ascii_case("draw") {
            return Some(Self { winner: None, margin: 0.0 });
        }
        let (side, margin) = response.split_once('+')?;
        let winner = match side.to_ascii_uppercase().as_str() {
            "B" => Color::Black,
            "W" => Color::White,
            _ => return None,
        };
        let margin: f64 = margin.parse().ok()?;
        (margin.is_finite() && margin >= 0.0).then_some(Self { winner: Some(winner), margin })
    }
}

/// KataGo process for GTP (Go Text Protocol) mode
pub struct KataGoProcess {
    process: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl KataGoProcess {
    /// Spawn a new KataGo process in GTP mode with the specified config file
    pub fn spawn(config_path: &str) -> Result<Self, String> {
        let binary_path = PathBuf::from(
            std::env::var("KATAGO_BINARY").unwrap_or_else(|_| "assets/katago/katago".to_string()),
        );
        let model_path = PathBuf::from(
            std::env::var("KATAGO_MODEL").unwrap_or_else(|_| "assets/katago/model.bin.gz".to_string()),
        );

        // Verify binary exists
        if !binary_path.exists() {
            return Err(format!(
                "KataGo binary not found at {:?}",
                binary_path
            ));
        }

        // Verify model exists
        if !model_path.exists() {
            return Err(format!(
                "KataGo model not found at {:?}",
                model_path
            ));
        }

        // Verify config exists
        let config_path = PathBuf::from(config_path);
        if !config_path.exists() {
            return Err(format!(
                "KataGo config not found at {:?}",
                config_path
            ));
        }

        let human_model_path = std::env::var("KATAGO_HUMAN_MODEL").ok().map(PathBuf::from);

        let mut cmd = Command::new(&binary_path);
        cmd.arg("gtp")
            .arg("-model")
            .arg(&model_path)
            .arg("-config")
            .arg(&config_path);

        if let Some(ref hm) = human_model_path {
            if hm.exists() {
                cmd.arg("-human-model").arg(hm);
            }
        }

        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to spawn KataGo process: {}", e))?;

        let stdin = child
            .stdin
            .take()
            .ok_or("Failed to open KataGo stdin")?;

        let stdout = child
            .stdout
            .take()
            .ok_or("Failed to open KataGo stdout")?;

        let stderr = child
            .stderr
            .take()
            .ok_or("Failed to open KataGo stderr")?;

        // KataGo narrates its startup on stderr. Keep the court's log to what
        // matters: pass on only the lines that report a problem.
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                match line {
                    Ok(l) if is_problem(&l) => crate::log::trouble(format!("katago: {}", l.trim())),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            process: child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    /// Send a GTP command and receive the response
    fn send_command(&mut self, command: &str) -> Result<String, String> {
        // Send command
        writeln!(self.stdin, "{}", command)
            .map_err(|e| format!("Failed to write to KataGo: {}", e))?;

        self.stdin.flush()
            .map_err(|e| format!("Failed to flush KataGo stdin: {}", e))?;

        // Read response lines until we get "=" or "?" (success/failure indicator)
        let mut response_lines = Vec::new();
        let mut first_line = String::new();

        self.stdout.read_line(&mut first_line)
            .map_err(|e| format!("Failed to read from KataGo: {}", e))?;

        if first_line.is_empty() {
            // Check if process exited
            let status = self.process.try_wait().ok().flatten();
            let msg = match status {
                Some(s) => format!("KataGo process exited with {}", s),
                None => "KataGo process closed unexpectedly".to_string(),
            };
            return Err(format!("{} (command was: {})", msg, command));
        }

        // Check for success (=) or failure (?)
        if first_line.starts_with('?') {
            return Err(format!("KataGo command failed: {}", first_line));
        }

        if !first_line.starts_with('=') {
            return Err(format!("Unexpected KataGo response: {}", first_line));
        }

        // The first line after '=' contains the actual response
        let response_content = first_line[1..].trim().to_string();

        // Read until we get an empty line (GTP protocol)
        loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line)
                .map_err(|e| format!("Failed to read from KataGo: {}", e))?;

            if line.trim().is_empty() {
                break;
            }
            response_lines.push(line.trim().to_string());
        }

        Ok(response_content)
    }

    /// Set the board size
    pub fn set_boardsize(&mut self, size: usize) -> Result<(), String> {
        self.send_command(&format!("boardsize {}", size))?;
        Ok(())
    }

    /// Clear the board
    pub fn clear_board(&mut self) -> Result<(), String> {
        self.send_command("clear_board")?;
        Ok(())
    }

    /// Play a move on the board
    pub fn play(&mut self, color: Color, position: Position, board_size: usize) -> Result<(), String> {
        let gtp_coord = Self::position_to_gtp(position, board_size);
        self.send_command(&format!("play {} {}", color_name(color), gtp_coord))?;
        Ok(())
    }

    /// Tell KataGo that a player passed
    pub fn play_pass(&mut self, color: Color) -> Result<(), String> {
        self.send_command(&format!("play {} pass", color_name(color)))?;
        Ok(())
    }

    /// Generate a move for the specified color
    pub fn genmove(&mut self, color: Color, board_size: usize) -> Result<BotMove, String> {
        let response = self.send_command(&format!("genmove {}", color_name(color)))?;
        match response.to_lowercase().as_str() {
            "pass" => Ok(BotMove::Pass),
            "resign" => Ok(BotMove::Resign),
            _ => Self::parse_gtp_move(&response, board_size).map(BotMove::Play),
        }
    }

    /// Generate a move for the specified color with a custom visit count
    pub fn genmove_with_visits(&mut self, color: Color, visits: u32, board_size: usize) -> Result<BotMove, String> {
        // First, set the visit count using kata-set-param
        self.send_command(&format!("kata-set-param maxVisits {}", visits))?;

        // Then generate the move
        self.genmove(color, board_size)
    }

    /// Score the finished game. KataGo judges which stones are dead, so the
    /// players do not have to capture everything before passing.
    pub fn final_score(&mut self) -> Result<FinalScore, String> {
        let response = self.send_command("final_score")?;
        FinalScore::parse(&response).ok_or_else(|| format!("Unreadable final score: {}", response))
    }

    /// Convert position to GTP coordinate (e.g., (3, 3) -> "D16" for 19x19 board)
    pub fn position_to_gtp(pos: Position, board_size: usize) -> String {
        // GTP uses letters A-T (skipping I) for columns, numbers 1-19 for rows
        // x=0 -> A, x=1 -> B, ..., x=7 -> H, x=8 -> J (skip I), ...
        // y=0 -> bottom row (19 for 19x19), y=18 -> top row (1)

        let col_char = if pos.x < 8 {
            (b'A' + pos.x as u8) as char
        } else {
            (b'A' + pos.x as u8 + 1) as char // Skip 'I'
        };

        let row_num = board_size - pos.y;

        format!("{}{}", col_char, row_num)
    }

    /// Parse GTP coordinate to Position (e.g., "D16" -> (3, 3) for 19x19 board)
    pub fn parse_gtp_move(gtp: &str, board_size: usize) -> Result<Position, String> {
        if gtp.to_lowercase() == "pass" {
            return Err("Pass move".to_string());
        }

        let gtp = gtp.to_uppercase();
        let mut chars = gtp.chars();

        let col_char = chars.next().ok_or("Invalid GTP coordinate")?;
        let row_str: String = chars.collect();
        let row_num: usize = row_str.parse().map_err(|_| "Invalid row number")?;

        // Convert column letter to x coordinate
        let x = if col_char < 'I' {
            (col_char as u8 - b'A') as usize
        } else {
            (col_char as u8 - b'A' - 1) as usize // Account for skipped 'I'
        };

        // Convert row number to y coordinate
        let y = board_size - row_num;

        if x >= board_size || y >= board_size {
            return Err(format!("GTP coordinate out of bounds: {}", gtp));
        }

        Ok(Position::new(x, y))
    }
}

impl Drop for KataGoProcess {
    fn drop(&mut self) {
        // Clean up: kill the KataGo process
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gtp_conversion() {
        // Test position to GTP
        assert_eq!(KataGoProcess::position_to_gtp(Position::new(0, 0), 19), "A19");
        assert_eq!(KataGoProcess::position_to_gtp(Position::new(3, 3), 19), "D16");
        assert_eq!(KataGoProcess::position_to_gtp(Position::new(8, 8), 19), "J11"); // Skip I
        assert_eq!(KataGoProcess::position_to_gtp(Position::new(18, 18), 19), "T1");

        // Test GTP to position
        assert_eq!(KataGoProcess::parse_gtp_move("A19", 19).unwrap(), Position::new(0, 0));
        assert_eq!(KataGoProcess::parse_gtp_move("D16", 19).unwrap(), Position::new(3, 3));
        assert_eq!(KataGoProcess::parse_gtp_move("Q4", 19).unwrap(), Position::new(15, 15));

        // Test pass
        assert!(KataGoProcess::parse_gtp_move("pass", 19).is_err());
    }

    #[test]
    fn test_only_problems_reach_the_log() {
        assert!(!is_problem("KataGo v1.16.4"));
        assert!(!is_problem("Loaded model nets/kata1-b18c384nbt.bin.gz"));
        assert!(!is_problem("GTP ready, beginning main protocol loop"));
        assert!(is_problem("WARNING: Config had unused keys!"));
        assert!(is_problem("terminate called after throwing an instance of 'IOError'"));
        assert!(is_problem("  what():  Key 'winLossUtilityFactor' must be in the range 0 to 1"));
    }

    #[test]
    fn test_final_score_parsing() {
        assert_eq!(FinalScore::parse("B+3.5"), Some(FinalScore { winner: Some(Color::Black), margin: 3.5 }));
        assert_eq!(FinalScore::parse("W+12"), Some(FinalScore { winner: Some(Color::White), margin: 12.0 }));
        assert_eq!(FinalScore::parse(" w+0.5 "), Some(FinalScore { winner: Some(Color::White), margin: 0.5 }));
        assert_eq!(FinalScore::parse("0"), Some(FinalScore { winner: None, margin: 0.0 }));
        assert_eq!(FinalScore::parse("B+R"), None);
        assert_eq!(FinalScore::parse("X+3"), None);
        assert_eq!(FinalScore::parse("B+-2"), None);
        assert_eq!(FinalScore::parse(""), None);
    }

    #[test]
    #[ignore] // Run with --ignored to test actual KataGo communication
    fn test_katago_gtp_spawn() {
        let mut process = KataGoProcess::spawn("configs/dragon.cfg").expect("Failed to spawn KataGo");

        // Test basic commands
        process.set_boardsize(19).expect("Failed to set board size");
        process.clear_board().expect("Failed to clear board");

        // Test playing a move
        process.play(Color::Black, Position::new(3, 3), 19).expect("Failed to play move");

        // Test generating a move
        let bot_move = process.genmove(Color::White, 19);
        assert!(bot_move.is_ok(), "Failed to generate move: {:?}", bot_move.err());
    }
}
