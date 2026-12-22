//! Interchangeable solvers behind a common trait.

use stataxis_core::t;
use crate::problem::{Problem, Relation, Sense};
use microlp::{ComparisonOp, OptimizationDirection, ResumeOptions, SolutionStatus, SolveOptions, TerminationReason};
use stataxis_core::{Result, RunContext, StatError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SolveStatus {
    Optimal,
    Infeasible,
    Unbounded,
    TimeLimit,
}

impl SolveStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Optimal => t!("Óptimo"),
            Self::Infeasible => t!("Infactible"),
            Self::Unbounded => t!("No acotado"),
            Self::TimeLimit => t!("Límite de tiempo"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Solved {
    pub status: SolveStatus,
    /// Empty when no feasible point is known.
    pub x: Vec<f64>,
    /// Change in the objective per unit of right-hand side (LP only).
    pub duals: Option<Vec<f64>>,
    pub gap: Option<f64>,
    pub elapsed: Duration,
}

impl Solved {
    fn empty(status: SolveStatus, elapsed: Duration) -> Self {
        Self { status, x: vec![], duals: None, gap: None, elapsed }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub time: Duration,
    pub mip_gap: f64,
}

pub trait SolverBackend {
    fn name(&self) -> &'static str;
    fn solve(&self, p: &Problem, limits: Limits, ctx: &RunContext) -> Result<Solved>;
}

/// Pure Rust simplex and branch & bound.
pub struct MicroLp;

impl SolverBackend for MicroLp {
    fn name(&self) -> &'static str {
        "microlp"
    }

    fn solve(&self, p: &Problem, limits: Limits, ctx: &RunContext) -> Result<Solved> {
        // Short slices let the user cancel between them.
        const SLICE: Duration = Duration::from_millis(400);
        let start = Instant::now();
        let mut m = microlp::Problem::new(match p.sense {
            Sense::Maximize => OptimizationDirection::Maximize,
            Sense::Minimize => OptimizationDirection::Minimize,
        });
        let mut vars = Vec::with_capacity(p.variables.len());
        for v in &p.variables {
            let bounds = if v.integer { (v.lower.ceil(), v.upper.floor()) } else { (v.lower, v.upper) };
            if bounds.0 > bounds.1 {
                return Ok(Solved::empty(SolveStatus::Infeasible, start.elapsed()));
            }
            vars.push(if v.integer { m.add_integer_var(v.cost, bounds) } else { m.add_var(v.cost, bounds) });
        }
        let rows: Vec<_> = p
            .rows
            .iter()
            .map(|r| {
                let terms: Vec<_> = r.terms.iter().map(|(j, a)| (vars[*j], *a)).collect();
                let op = match r.relation {
                    Relation::Le => ComparisonOp::Le,
                    Relation::Ge => ComparisonOp::Ge,
                    Relation::Eq => ComparisonOp::Eq,
                };
                m.add_constraint(terms, op, r.rhs)
            })
            .collect();
        let mut options = SolveOptions::default();
        options.time_limit = Some(SLICE.min(limits.time));
        options.mip_gap = limits.mip_gap;
        let mut outcome = m.solve_with(options);
        loop {
            ctx.check()?;
            let current = match outcome {
                Ok(o) => o,
                Err(microlp::Error::Infeasible) => return Ok(Solved::empty(SolveStatus::Infeasible, start.elapsed())),
                Err(microlp::Error::Unbounded) => return Ok(Solved::empty(SolveStatus::Unbounded, start.elapsed())),
                Err(e) => return Err(StatError::Solver(e.to_string())),
            };
            if current.termination_reason() == TerminationReason::TimeLimit {
                let left = limits.time.saturating_sub(start.elapsed());
                if !left.is_zero() {
                    ctx.progress(1.0 - left.as_secs_f64() / limits.time.as_secs_f64(), t!("Explorando soluciones"));
                    let mut r = ResumeOptions::default();
                    r.time_limit = Some(SLICE.min(left));
                    r.mip_gap = Some(limits.mip_gap);
                    outcome = current.resume_with(r);
                    continue;
                }
            }
            let Ok(s) = current.into_solution() else {
                return Ok(Solved::empty(SolveStatus::TimeLimit, start.elapsed()));
            };
            let x = vars
                .iter()
                .zip(&p.variables)
                .map(|(v, spec)| {
                    let x = s.var_value(*v);
                    if spec.integer { x.round() } else { x }
                })
                .collect();
            let proven = s.status() == SolutionStatus::Optimal || s.termination_reason() == TerminationReason::MipGap;
            return Ok(Solved {
                status: if proven { SolveStatus::Optimal } else { SolveStatus::TimeLimit },
                x,
                duals: rows.iter().map(|r| if p.is_integer() { None } else { s.dual(*r) }).collect(),
                gap: s.gap(),
                elapsed: start.elapsed(),
            });
        }
    }
}

/// HiGHS, available when the crate is built with the `highs` feature.
#[cfg(feature = "highs")]
pub struct Highs;

#[cfg(feature = "highs")]
impl SolverBackend for Highs {
    fn name(&self) -> &'static str {
        "highs"
    }

    fn solve(&self, p: &Problem, limits: Limits, ctx: &RunContext) -> Result<Solved> {
        use highs::{HighsModelStatus as S, RowProblem};
        ctx.check()?;
        let start = Instant::now();
        let mut m = RowProblem::default();
        let cols: Vec<_> = p
            .variables
            .iter()
            .map(|v| if v.integer { m.add_integer_column(v.cost, v.lower..=v.upper) } else { m.add_column(v.cost, v.lower..=v.upper) })
            .collect();
        for r in &p.rows {
            let terms: Vec<_> = r.terms.iter().map(|(j, a)| (cols[*j], *a)).collect();
            match r.relation {
                Relation::Le => m.add_row(..=r.rhs, terms),
                Relation::Ge => m.add_row(r.rhs.., terms),
                Relation::Eq => m.add_row(r.rhs..=r.rhs, terms),
            }
        }
        let sense = if p.sense == Sense::Maximize { highs::Sense::Maximise } else { highs::Sense::Minimise };
        fn fail(e: impl std::fmt::Debug) -> StatError {
            StatError::Solver(format!("HiGHS: {e:?}"))
        }
        let mut model = m.try_optimise(sense).map_err(fail)?;
        model.make_quiet();
        model.try_set_option("time_limit", limits.time.as_secs_f64()).map_err(fail)?;
        model.try_set_option("mip_rel_gap", limits.mip_gap).map_err(fail)?;
        let solved = model.try_solve().map_err(fail)?;
        ctx.check()?;
        let status = match solved.status() {
            S::Optimal | S::ModelEmpty => SolveStatus::Optimal,
            S::Infeasible => SolveStatus::Infeasible,
            S::Unbounded | S::UnboundedOrInfeasible => SolveStatus::Unbounded,
            S::ReachedTimeLimit => SolveStatus::TimeLimit,
            other => return Err(StatError::Solver(tf!("HiGHS terminó con estado {}", format!("{:?}", other)))),
        };
        let solution = solved.get_solution();
        let x = solution.columns().to_vec();
        let usable = status == SolveStatus::Optimal || (status == SolveStatus::TimeLimit && p.violation(&x) < 1e-6);
        Ok(Solved {
            status,
            x: if usable { x } else { vec![] },
            duals: (usable && !p.is_integer()).then(|| solution.dual_rows().to_vec()),
            gap: p.is_integer().then(|| solved.mip_gap()),
            elapsed: start.elapsed(),
        })
    }
}

/// Preferred solver of this build.
pub fn default_backend() -> Box<dyn SolverBackend + Send + Sync> {
    #[cfg(feature = "highs")]
    return Box::new(Highs);
    #[cfg(not(feature = "highs"))]
    Box::new(MicroLp)
}
