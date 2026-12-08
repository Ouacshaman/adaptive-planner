/// Blend a new actual duration into the running estimate.
///
/// 35% of the new value, 65% of the previous estimate, rounded to the nearest
/// minute and kept inside 5..=720 so one odd session cannot wreck the estimate.
pub fn learn_duration(previous: i32, actual: i32) -> i32 {
    let previous = previous.clamp(1, 1440);
    let actual = actual.clamp(1, 1440);
    let blended = 65 * previous + 35 * actual;
    let rounded = (blended + 50) / 100;
    rounded.clamp(5, 720)
}

#[cfg(test)]
mod tests {
    use super::learn_duration;

    #[test]
    fn estimate_moves_toward_a_shorter_actual() {
        assert_eq!(learn_duration(60, 30), 50);
        assert_eq!(learn_duration(50, 30), 43);
        assert_eq!(learn_duration(43, 30), 38);
    }

    #[test]
    fn estimate_does_not_collapse_from_one_tiny_session() {
        assert_eq!(learn_duration(60, 1), 39);
        assert!(learn_duration(60, 1) >= 5);
    }
}
