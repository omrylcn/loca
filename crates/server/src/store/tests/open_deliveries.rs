//! Ending a condition touches what is open of it and nothing else, and never reads the table of deliveries for it.
use super::super::attention::{end_condition, end_room_deliveries, statements};
use super::*;
use rusqlite::params;

const AT: u64 = 9_000;

/// One attention of `room` and its delivery, answered at `ended` already.
fn row(c: &Connection, room: &str, id: &str, ended: Option<u64>) {
    c.execute(
        "INSERT INTO attentions (id, room, signal, created_at, resolved_at)
         VALUES (?1, ?2, '{}', 1, ?3)",
        params![id, room, ended],
    )
    .unwrap();
    c.execute(
        "INSERT INTO care_outbox
         (id, attention_id, delivery_room, owner, signal, created_at, acked_at)
         VALUES ('d:' || ?1, ?1, ?2, 'ada', '{}', 1, ?3)",
        params![id, room, ended],
    )
    .unwrap();
}

/// When the attention `id` ended, and its delivery.
fn ended(c: &Connection, id: &str) -> (Option<u64>, Option<u64>) {
    let of = |table: &str, column: &str, key: &str| {
        c.query_row(
            &format!("SELECT {column} FROM {table} WHERE {key} = ?1"),
            [id],
            |r| r.get(0),
        )
        .unwrap()
    };
    (
        of("attentions", "resolved_at", "id"),
        of("care_outbox", "acked_at", "attention_id"),
    )
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("a.db").to_str()).unwrap();
    (dir, store)
}

#[test]
fn a_condition_ends_with_its_repetitions_and_nothing_beside_it() {
    let (_dir, store) = store();
    let c = store.conn().unwrap();
    let mine = "attention:kitchen:silence";
    let gone = [mine.to_string(), format!("{mine}:"), format!("{mine}:7:ş")];
    let stay = [
        "attention:kitchen:silence2".to_string(),
        "attention:kitchen:silenc".to_string(),
        format!("{mine};"),
        format!("{mine} :1"),
        "attention:hall:silence:7".to_string(),
        "attention:kitchen:SILENCE:7".to_string(),
    ];
    for id in gone.iter().chain(&stay) {
        row(&c, "kitchen", id, None);
    }
    row(&c, "kitchen", &format!("{mine}:3"), Some(5));
    end_condition(&c, mine, AT).unwrap();
    for id in &gone {
        assert_eq!(ended(&c, id), (Some(AT), Some(AT)), "{id}");
    }
    for id in &stay {
        assert_eq!(ended(&c, id), (None, None), "{id}");
    }
    let before = ended(&c, &format!("{mine}:3"));
    assert_eq!(
        before,
        (Some(5), Some(5)),
        "an answered one was ended again"
    );
}

#[test]
fn a_paused_loca_acknowledges_its_own_deliveries_only() {
    let (_dir, store) = store();
    let c = store.conn().unwrap();
    row(&c, "kitchen", "attention:kitchen:goal:1", None);
    row(&c, "hall", "attention:hall:goal:1", None);
    end_room_deliveries(&c, "kitchen", AT).unwrap();
    assert_eq!(ended(&c, "attention:kitchen:goal:1"), (None, Some(AT)));
    assert_eq!(ended(&c, "attention:hall:goal:1"), (None, None));
}

/// Every message ends a condition: a read of the whole table there holds
/// the Building for as long as the disk takes for it.
#[test]
fn no_statement_that_ends_deliveries_reads_a_whole_table() {
    let (_dir, store) = store();
    let c = store.conn().unwrap();
    for statement in statements() {
        let mut explain = c
            .prepare(&format!("EXPLAIN QUERY PLAN {statement}"))
            .unwrap();
        let asked = ["a", "1"].into_iter().take(explain.parameter_count());
        let plan: Vec<String> = explain
            .query_map(rusqlite::params_from_iter(asked), |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for step in &plan {
            assert!(
                !step.starts_with("SCAN") || step.contains("COVERING INDEX"),
                "{statement}\nreads a whole table: {plan:?}"
            );
        }
    }
}
