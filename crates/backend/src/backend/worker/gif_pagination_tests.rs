
use super::gif_next_offset;
#[test]
fn pages_use_raw_counts_and_stop_at_the_end_or_api_limit() {
    assert_eq!(gif_next_offset("cats", 24, 24, Some(60)), Some(48));
    assert_eq!(gif_next_offset("cats", 48, 12, Some(60)), None);
    assert_eq!(gif_next_offset("cats", 24, 0, Some(60)), None);
    assert_eq!(gif_next_offset("cats", 0, 24, None), Some(24));
    assert_eq!(gif_next_offset("cats", 24, 8, None), None);
    assert_eq!(gif_next_offset("", 480, 24, Some(1000)), None);
    assert_eq!(gif_next_offset("cats", 4992, 24, Some(10000)), None);
}
