/// Jaguar middleware for dynamic visit scaling
///
/// The Jaguar spirit transforms over the course of the game, starting casual
/// and approachable in the opening (40 visits) and ramping up dramatically
/// in the endgame (400 visits) to become a precision assassin.
///
/// This visit scaling creates the character arc that defines the Jaguar.

/// Get the number of visits for Jaguar based on the current move number
///
/// Scaling pattern:
/// - Moves 0-39:   40 visits    (Opening - casual, approachable)
/// - Moves 40-79:  80 visits    (Midgame - slightly more present)
/// - Moves 80-119: 200 visits   (Late midgame - the shift begins)
/// - Moves 120+:   400 visits   (Endgame - transformation complete)
pub fn get_jaguar_visits(move_number: usize) -> u32 {
    if move_number < 40 {
        40       // Opening — casual, approachable
    } else if move_number < 80 {
        80       // Midgame — slightly more present
    } else if move_number < 120 {
        200      // Late midgame — the shift begins
    } else {
        400      // Endgame — transformation complete
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_jaguar_visit_scaling() {
        // Opening phase
        assert_eq!(get_jaguar_visits(0), 40);
        assert_eq!(get_jaguar_visits(20), 40);
        assert_eq!(get_jaguar_visits(39), 40);

        // Midgame phase
        assert_eq!(get_jaguar_visits(40), 80);
        assert_eq!(get_jaguar_visits(60), 80);
        assert_eq!(get_jaguar_visits(79), 80);

        // Late midgame phase
        assert_eq!(get_jaguar_visits(80), 200);
        assert_eq!(get_jaguar_visits(100), 200);
        assert_eq!(get_jaguar_visits(119), 200);

        // Endgame phase
        assert_eq!(get_jaguar_visits(120), 400);
        assert_eq!(get_jaguar_visits(150), 400);
        assert_eq!(get_jaguar_visits(200), 400);
    }
}
