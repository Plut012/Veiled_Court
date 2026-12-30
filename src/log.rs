//! The court's log: a few plain lines a person can follow while it runs.
//!
//!   ◦ Garuda takes the board · 19×19 · you play black
//!       1  you      Q16
//!       2  Garuda   D4       4.2s
//!   ◦ both passed · White wins by 12.5 · 214 moves

/// Something happened
pub fn event(message: impl AsRef<str>) {
    println!("  ◦ {}", message.as_ref());
}

/// Something went wrong
pub fn trouble(message: impl AsRef<str>) {
    println!("  ✗ {}", message.as_ref());
}

/// One move of a bot game. `seconds` is how long the spirit took.
pub fn game_move(number: usize, who: &str, what: &str, seconds: Option<f64>) {
    println!("{}", move_line(number, who, what, seconds));
}

fn move_line(number: usize, who: &str, what: &str, seconds: Option<f64>) -> String {
    let line = format!("    {:>3}  {:<8} {:<5}", number, who, what);
    match seconds {
        Some(s) => format!("{}   {:.1}s", line, s),
        None => line.trim_end().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_lines_align() {
        assert_eq!(move_line(1, "you", "Q16", None), "      1  you      Q16");
        assert_eq!(move_line(2, "Garuda", "D4", Some(4.23)), "      2  Garuda   D4      4.2s");
        assert_eq!(move_line(120, "Morrígan", "pass", Some(3.0)), "    120  Morrígan pass    3.0s");
    }
}
