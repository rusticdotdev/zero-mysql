#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

use zero_mysql::Opts;
use zero_mysql::error::Error;
use zero_mysql::r#macro::FromRow;
use zero_mysql::raw::{FromRawValue, FromRow};
use zero_mysql::sync::Conn;

include!("common/check.rs");
include!("common/check_eq.rs");
include!("common/check_err.rs");

fn get_conn() -> Result<Conn, Error> {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "mysql://test:1234@localhost:3306/test?tls_mode=insecure".to_string());
    Conn::new(Opts::try_from(url.as_str())?)
}

// ─── Drop Tracking ───────────────────────────────────────────────────────────

struct Counter {
    constructed: AtomicUsize,
    dropped: AtomicUsize,
}

static COUNTERS: [Counter; 6] = [const {
    Counter {
        constructed: AtomicUsize::new(0),
        dropped: AtomicUsize::new(0),
    }
}; 6];

fn counts(id: usize) -> (usize, usize) {
    (
        COUNTERS[id].constructed.load(Ordering::SeqCst),
        COUNTERS[id].dropped.load(Ordering::SeqCst),
    )
}

#[derive(Debug)]
struct Tracked<const ID: usize>(String);

impl<const ID: usize> Drop for Tracked<ID> {
    fn drop(&mut self) {
        COUNTERS[ID].dropped.fetch_add(1, Ordering::SeqCst);
    }
}

impl<'buf, const ID: usize> FromRawValue<'buf> for Tracked<ID> {
    fn from_str(bytes: &'buf [u8]) -> Result<Self, Error> {
        let value = String::from_str(bytes)?;
        COUNTERS[ID].constructed.fetch_add(1, Ordering::SeqCst);
        Ok(Self(value))
    }
}

#[derive(Debug, FromRow)]
struct Pair<const ID: usize> {
    a: Tracked<ID>,
    b: Tracked<ID>,
}

#[derive(Debug, FromRow)]
struct PairThenInt<const ID: usize> {
    a: Tracked<ID>,
    b: Tracked<ID>,
    n: i64,
}

#[derive(Debug, FromRow)]
#[from_row(strict)]
struct StrictPair<const ID: usize> {
    a: Tracked<ID>,
    b: Tracked<ID>,
}

// ─── Scenarios ───────────────────────────────────────────────────────────────

fn check_failed_row<const ID: usize, T: for<'buf> FromRow<'buf>>(
    sql: &str,
    expected_error: &str,
    decoded: usize,
) -> Result<(), Error> {
    let mut conn = get_conn()?;
    let mut stmt = conn.prepare(sql)?;

    let before = counts(ID);
    let err = check_err!(conn.exec_collect::<T, _>(&mut stmt, ()));
    check!(err.to_string().contains(expected_error), "{sql}: {err}");
    check_eq!(counts(ID), (before.0 + decoded, before.1 + decoded));

    Ok(())
}

#[test]
fn ok_path_drops_each_field_once() -> Result<(), Error> {
    let mut conn = get_conn()?;
    let mut stmt = conn.prepare("SELECT 'x' AS a, 'y' AS b UNION ALL SELECT 'p', 'q'")?;

    let rows: Vec<Pair<0>> = conn.exec_collect(&mut stmt, ())?;
    check_eq!(rows.len(), 2);
    check_eq!(rows[0].a.0, "x");
    check_eq!(rows[1].b.0, "q");
    check_eq!(counts(0), (4, 0));

    drop(rows);
    check_eq!(counts(0), (4, 4));

    Ok(())
}

#[test]
fn later_column_null() -> Result<(), Error> {
    check_failed_row::<1, Pair<1>>("SELECT 'x' AS a, NULL AS b", "MySQL type NULL", 1)
}

#[test]
fn later_column_type_mismatch() -> Result<(), Error> {
    check_failed_row::<2, PairThenInt<2>>(
        "SELECT 'x' AS a, 'y' AS b, 'abc' AS n",
        "Cannot decode MySQL type",
        2,
    )
}

#[test]
fn missing_column() -> Result<(), Error> {
    check_failed_row::<3, Pair<3>>("SELECT 'x' AS a", "missing column: b", 1)?;
    check_failed_row::<3, Pair<3>>("SELECT 'y' AS b", "missing column: a", 1)
}

#[test]
fn strict_unknown_column() -> Result<(), Error> {
    check_failed_row::<4, StrictPair<4>>(
        "SELECT 'x' AS a, 'y' AS b, 1 AS extra",
        "unknown column: extra",
        2,
    )
}

#[test]
fn duplicate_column() -> Result<(), Error> {
    check_failed_row::<5, Pair<5>>(
        "SELECT 'x' AS a, 'y' AS b, 'z' AS a",
        "duplicate column: a",
        2,
    )
}
