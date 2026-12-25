//! Survival models with covariates: Cox regression and accelerated failure
//! time regression.

pub mod aft;
pub mod aft_analysis;
pub mod cox;
pub mod cox_analysis;
pub mod design;

use stataxis_core::{t, tf, Result, StatError, Table};

/// Rows with an event, those without it and those that do not say.
pub(crate) fn events(table: &Table, status: Option<&String>, failed: Option<&String>) -> Result<Vec<Option<bool>>> {
    let Some(s) = status.filter(|s| !s.is_empty()) else {
        return Ok(vec![Some(true); table.n_rows()]);
    };
    let f = table.factor(s)?;
    let value = failed.filter(|v| !v.is_empty()).ok_or_else(|| StatError::invalid(tf!("Indica qué valor de «{}» significa que hubo evento.", s)))?;
    let at = f.levels.iter().position(|l| l == value).ok_or_else(|| StatError::invalid(tf!("«{}» no aparece en «{}».", value, s)))?;
    Ok(f.codes.iter().map(|c| c.map(|c| c == at)).collect())
}

pub(crate) fn check_confidence(c: f64) -> Result<()> {
    if (0.5..1.0).contains(&c) { Ok(()) } else { Err(StatError::invalid(t!("La confianza debe estar entre 0,5 y 1."))) }
}
