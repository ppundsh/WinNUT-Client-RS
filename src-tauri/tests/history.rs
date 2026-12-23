//! The history database of earlier versions still works. `fixtures/history-v0.1.11.db` was written
//! by the code and the SQLite (rusqlite 0.32.1) of v0.1.11. Three of its entries lie in the year
//! 2100, so that they stay within every time range; one is from 2020.
use std::path::Path;
use tempfile::TempDir;
use ups_client_lib::db::{HistoryEntry, NutDB};

const Y2100: u64 = 4_102_444_800;

fn old_database() -> (TempDir, NutDB) {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/history-v0.1.11.db");
    std::fs::copy(fixture, dir.path().join("history.db")).unwrap();
    let db = NutDB::new(dir.path());
    db.init().unwrap();
    (dir, db)
}

/// More than the time since 2020, less than the time since 1970.
const ALL_HOURS: u64 = 40 * 365 * 24;

#[test]
fn an_old_database_is_read() {
    let (_dir, db) = old_database();
    let all = db.get_history(ALL_HOURS).unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].timestamp, 1_600_000_000);

    let recent = db.get_history(1).unwrap();
    assert_eq!(recent.iter().map(|e| e.timestamp).collect::<Vec<_>>(), [Y2100, Y2100 + 60, Y2100 + 120]);
    assert_eq!(recent[0].id, Some(2));
    assert_eq!(recent[0].input_voltage, Some(229.5));
    assert_eq!(recent[1].status, "OL CHRG");
    assert_eq!(recent[2].input_voltage, None);
    assert_eq!(recent[2].load_percent, Some(25.5));
    assert_eq!(recent[2].battery_charge, Some(80.0));
}

#[test]
fn an_old_database_takes_new_entries() {
    let (dir, db) = old_database();
    db.insert_entry(&HistoryEntry {
        id: None,
        timestamp: Y2100 + 180,
        input_voltage: Some(231.25),
        output_voltage: None,
        load_percent: Some(10.0),
        battery_charge: Some(79.0),
        status: "OL".into(),
    })
    .unwrap();
    let recent = NutDB::new(dir.path()).get_history(1).unwrap();
    assert_eq!(recent.len(), 4);
    assert_eq!(recent[3].id, Some(5));
    assert_eq!(recent[3].input_voltage, Some(231.25));
    assert_eq!(recent[3].output_voltage, None);
}

#[test]
fn statistics_and_cleaning_work_on_an_old_database() {
    let (_dir, db) = old_database();
    let stats = db.get_history_stats(1).unwrap();
    assert_eq!((stats.data_points, stats.outages), (3, 1));
    assert_eq!((stats.min_input_voltage, stats.max_input_voltage, stats.avg_input_voltage), (229.5, 230.5, 230.0));
    assert_eq!((stats.min_battery, stats.avg_battery), (80.0, 93.0));

    // One normal entry per five minutes stays, and every outage.
    assert_eq!(db.cleanup_history().unwrap(), 1);
    db.prune_old_data(30).unwrap();
    let left = db.get_history(ALL_HOURS).unwrap();
    assert_eq!(left.iter().map(|e| e.timestamp).collect::<Vec<_>>(), [Y2100, Y2100 + 120]);
}
