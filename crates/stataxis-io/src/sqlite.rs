//! Read-only access to SQLite databases.

use stataxis_core::{t, tf};
use crate::polars_err;
use polars::prelude::*;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use stataxis_core::{Result, StatError};

fn open(path: &str) -> Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| StatError::io(path, e))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn tables(path: &str) -> Result<Vec<String>> {
    let c = open(path)?;
    let mut s = c
        .prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .map_err(|e| StatError::io(path, e))?;
    let names = s
        .query_map([], |r| r.get::<_, String>(0))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|e| StatError::io(path, e))?;
    Ok(names)
}

enum Builder {
    Empty(usize),
    Int(Vec<Option<i64>>),
    Real(Vec<Option<f64>>),
    Text(Vec<Option<String>>),
}

impl Builder {
    fn push(&mut self, v: ValueRef<'_>) {
        let text = |v: ValueRef<'_>| match v {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(i.to_string()),
            ValueRef::Real(f) => Some(f.to_string()),
            ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
            ValueRef::Blob(b) => Some(tf!("<binario de {} bytes>", b.len())),
        };
        match (&mut *self, v) {
            (Self::Empty(n), ValueRef::Null) => *n += 1,
            (Self::Empty(n), v) => {
                let n = *n;
                *self = match v {
                    ValueRef::Integer(i) => {
                        let mut c = vec![None; n];
                        c.push(Some(i));
                        Self::Int(c)
                    }
                    ValueRef::Real(f) => {
                        let mut c = vec![None; n];
                        c.push(Some(f));
                        Self::Real(c)
                    }
                    v => {
                        let mut c = vec![None; n];
                        c.push(text(v));
                        Self::Text(c)
                    }
                };
            }
            (Self::Int(c), ValueRef::Integer(i)) => c.push(Some(i)),
            (Self::Int(c), ValueRef::Null) => c.push(None),
            (Self::Int(c), ValueRef::Real(f)) => {
                let mut r: Vec<Option<f64>> = c.iter().map(|v| v.map(|v| v as f64)).collect();
                r.push(Some(f));
                *self = Self::Real(r);
            }
            (Self::Real(c), ValueRef::Real(f)) => c.push(Some(f)),
            (Self::Real(c), ValueRef::Integer(i)) => c.push(Some(i as f64)),
            (Self::Real(c), ValueRef::Null) => c.push(None),
            (Self::Text(c), v) => c.push(text(v)),
            (Self::Int(c), v) => {
                let mut t: Vec<Option<String>> = c.iter().map(|v| v.map(|v| v.to_string())).collect();
                t.push(text(v));
                *self = Self::Text(t);
            }
            (Self::Real(c), v) => {
                let mut t: Vec<Option<String>> = c.iter().map(|v| v.map(|v| v.to_string())).collect();
                t.push(text(v));
                *self = Self::Text(t);
            }
        }
    }

    fn finish(self, name: &str) -> Series {
        let name: PlSmallStr = name.into();
        match self {
            Self::Empty(n) => Series::new(name, vec![None::<&str>; n]),
            Self::Int(v) => Series::new(name, v),
            Self::Real(v) => Series::new(name, v),
            Self::Text(v) => Series::new(name, v),
        }
    }
}

/// Reads a table or the result of a single `SELECT`. The connection is opened
/// read-only and the statement is verified to be a query.
pub fn load(path: &str, table: Option<&str>, query: Option<&str>) -> Result<DataFrame> {
    let conn = open(path)?;
    let sql = match (table, query.map(str::trim).filter(|q| !q.is_empty())) {
        (_, Some(q)) => {
            let first = q.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
            if first != "SELECT" && first != "WITH" {
                return Err(StatError::PermissionDenied(t!("solo se admiten consultas SELECT de lectura.").into()));
            }
            q.to_string()
        }
        (Some(t), None) => format!("SELECT * FROM {}", quote(t)),
        (None, None) => return Err(StatError::invalid(t!("Elige una tabla o escribe una consulta SELECT."))),
    };
    let sql_err = |e: rusqlite::Error| StatError::Parse(format!("SQLite: {e}"));
    // `prepare` rejects text holding more than one statement.
    let mut stmt = conn.prepare(&sql).map_err(sql_err)?;
    if !stmt.readonly() {
        return Err(StatError::PermissionDenied(t!("la consulta modificaría la base de datos.").into()));
    }
    let mut names: Vec<String> = Vec::new();
    for n in stmt.column_names() {
        let mut name = n.to_string();
        let mut k = 2;
        while names.contains(&name) {
            name = format!("{n}_{k}");
            k += 1;
        }
        names.push(name);
    }
    let mut builders: Vec<Builder> = names.iter().map(|_| Builder::Empty(0)).collect();
    let mut rows = stmt.query([]).map_err(sql_err)?;
    let mut n = 0;
    while let Some(row) = rows.next().map_err(sql_err)? {
        for (i, b) in builders.iter_mut().enumerate() {
            b.push(row.get_ref(i).map_err(sql_err)?);
        }
        n += 1;
    }
    let columns = names.iter().zip(builders).map(|(name, b)| b.finish(name).into()).collect();
    DataFrame::new(n, columns).map_err(polars_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{get, to_f64};

    #[test]
    fn select_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db").display().to_string();
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE \"mis datos\"(id INTEGER, x, s TEXT); INSERT INTO \"mis datos\" VALUES (1, NULL, 'a'), (2, 3, 'b'), (3, 4.5, NULL);")
            .unwrap();
        drop(c);
        assert_eq!(tables(&path).unwrap(), ["mis datos"]);
        let df = load(&path, Some("mis datos"), None).unwrap();
        assert_eq!(df.shape(), (3, 3));
        let x = to_f64(get(&df, "x").unwrap()).unwrap();
        assert!(x[0].is_nan() && x[1..] == [3.0, 4.5]);
        let q = load(&path, None, Some("WITH a AS (SELECT * FROM \"mis datos\") SELECT count(*) AS n FROM a")).unwrap();
        assert_eq!(to_f64(get(&q, "n").unwrap()).unwrap(), [3.0]);
        for bad in [
            "DELETE FROM \"mis datos\"",
            "DROP TABLE \"mis datos\"",
            "ATTACH 'x.db' AS y",
            "PRAGMA journal_mode = DELETE",
            "SELECT 1; DELETE FROM \"mis datos\"",
            "WITH a AS (SELECT 1) DELETE FROM \"mis datos\"",
        ] {
            assert!(load(&path, None, Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(load(&path, Some("mis datos"), None).unwrap().height(), 3);
    }
}
