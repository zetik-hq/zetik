//! Integration tests for thermal printhead odometer accumulation and wear alerts.

use zetik_spool::{HeadOdometer, SpoolError, WearAlertLevel, WearThresholds};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn odometer_types_are_send_and_sync() {
    assert_send_sync::<HeadOdometer>();
    assert_send_sync::<WearAlertLevel>();
    assert_send_sync::<WearThresholds>();
    assert_send_sync::<SpoolError>();
}

#[test]
fn accumulates_height_plus_gap_in_integer_micrometers_without_rounding_drift() {
    // 100 km head limit (100_000_000 mm).
    let mut odo =
        HeadOdometer::new(100_000_000, WearThresholds::DEFAULT).expect("valid odometer config");

    // 10,000 labels of 100.333 mm height + 2.667 mm gap = exact 103.000 mm per label.
    // Naive per-label mm truncation would lose 0.333 + 0.667 = 1.000 mm per label (10,000 mm drift).
    for _ in 0..10_000 {
        let alert = odo
            .record_label(100_333, 2_667)
            .expect("valid label dimensions");
        assert!(alert.is_none());
    }

    assert_eq!(odo.total_um(), 1_030_000_000);
    assert_eq!(odo.head_odometer_mm(), 1_030_000);
    assert_eq!(odo.wear_level(), WearAlertLevel::Normal);
}

#[test]
fn emits_amber_at_80_percent_and_red_at_95_percent() {
    // 1,000 mm head limit -> Amber at 800 mm (800_000 um), Red at 950 mm (950_000 um).
    let mut odo = HeadOdometer::new(1_000, WearThresholds::DEFAULT).expect("valid odometer config");

    // 79 labels of 9_000 um + 1_000 um = 790_000 um (79%) -> Normal.
    for _ in 0..79 {
        assert_eq!(odo.record_label(9_000, 1_000).expect("ok"), None);
    }
    assert_eq!(odo.wear_level(), WearAlertLevel::Normal);

    // 80th label crosses 80% -> emits Amber once.
    assert_eq!(
        odo.record_label(9_000, 1_000).expect("ok"),
        Some(WearAlertLevel::Amber)
    );
    assert_eq!(odo.wear_level(), WearAlertLevel::Amber);

    // Subsequent labels between 80% and 94% do not re-emit Amber.
    for _ in 0..14 {
        assert_eq!(odo.record_label(9_000, 1_000).expect("ok"), None);
    }
    assert_eq!(odo.head_odometer_mm(), 940);
    assert_eq!(odo.wear_level(), WearAlertLevel::Amber);

    // 95th label crosses 95% -> emits Red once.
    assert_eq!(
        odo.record_label(9_000, 1_000).expect("ok"),
        Some(WearAlertLevel::Red)
    );
    assert_eq!(odo.wear_level(), WearAlertLevel::Red);

    // Further labels stay Red without spamming duplicate alerts.
    assert_eq!(odo.record_label(9_000, 1_000).expect("ok"), None);
    assert_eq!(odo.head_odometer_mm(), 960);
    assert_eq!(odo.wear_level(), WearAlertLevel::Red);
}

#[test]
fn rejects_invalid_thresholds_and_negative_dimensions() {
    assert!(WearThresholds::new(95, 80).is_err());
    assert!(WearThresholds::new(0, 95).is_err());
    assert!(WearThresholds::new(80, 101).is_err());
    assert!(HeadOdometer::new(0, WearThresholds::DEFAULT).is_err());
    assert!(HeadOdometer::new(-100, WearThresholds::DEFAULT).is_err());

    let mut odo = HeadOdometer::new(1_000, WearThresholds::DEFAULT).expect("valid");
    assert!(odo.record_label(-1, 3_000).is_err());
    assert!(odo.record_label(100_000, -1).is_err());
    assert_eq!(odo.total_um(), 0);
}
