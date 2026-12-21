//! Declarative data sources and reversible transformation steps.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DataSource {
    /// CSV o TSV; sin `delimiter` se detecta junto con la codificación.
    Csv {
        path: String,
        #[serde(default)]
        delimiter: Option<char>,
        #[serde(default = "default_true")]
        has_header: bool,
    },
    /// Archivo Parquet.
    Parquet {
        path: String,
    },
    /// Hoja de Excel; sin `sheet` se usa la primera.
    Excel {
        path: String,
        #[serde(default)]
        sheet: Option<String>,
        /// Rango opcional, por ejemplo `B2:F200`.
        #[serde(default)]
        range: Option<String>,
    },
    /// Tabla o consulta SELECT de una base SQLite, en modo de solo lectura.
    Sqlite {
        path: String,
        #[serde(default)]
        table: Option<String>,
        #[serde(default)]
        query: Option<String>,
    },
    /// Conjunto sintético: ventas_retail, ensayo_clinico_ab, demanda_estacional,
    /// dcf_proyecto_industrial o activos_cartera.
    Sample {
        name: String,
        #[serde(default)]
        seed: Option<u64>,
    },
    /// Cruce de dos conjuntos ya cargados, por identificador.
    Join {
        left: String,
        right: String,
        spec: JoinSpec,
    },
}

fn default_true() -> bool {
    true
}

impl DataSource {
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Csv { path, .. }
            | Self::Parquet { path }
            | Self::Excel { path, .. }
            | Self::Sqlite { path, .. } => Some(path),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JoinKind {
    Inner,
    Left,
    Outer,
    Anti,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JoinSpec {
    pub kind: JoinKind,
    pub left_on: Vec<String>,
    pub right_on: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    IsNull,
    NotNull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImputeMethod {
    Mean,
    Median,
    Mode,
    Constant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MathFunction {
    Log,
    Sqrt,
    Zscore,
    Minmax,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TargetType {
    Number,
    Integer,
    Text,
    Date,
}

/// Paso de una receta de transformaciones; el archivo original no se modifica.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TransformStep {
    Filter {
        column: String,
        cmp: Comparison,
        #[serde(default)]
        value: serde_json::Value,
    },
    Impute {
        column: String,
        method: ImputeMethod,
        #[serde(default)]
        value: serde_json::Value,
    },
    Math {
        column: String,
        function: MathFunction,
        /// Columna de salida; vacía para sustituir la original.
        #[serde(default)]
        output: Option<String>,
    },
    Cast {
        column: String,
        to: TargetType,
    },
    /// Columna calculada, por ejemplo `ingresos - costes`.
    Derive {
        name: String,
        expression: String,
    },
    Dedupe {
        #[serde(default)]
        columns: Vec<String>,
    },
    Sort {
        column: String,
        #[serde(default)]
        descending: bool,
    },
    Rename {
        from: String,
        to: String,
    },
    Drop {
        columns: Vec<String>,
    },
}

impl TransformStep {
    /// One-line description for the recipe panel.
    pub fn describe(&self) -> String {
        fn plain(v: &serde_json::Value) -> String {
            v.as_str().map_or_else(|| v.to_string(), str::to_string)
        }
        match self {
            Self::Filter { column, cmp, value } => {
                let v = plain(value);
                match cmp {
                    Comparison::Eq => format!("Filtrar: {column} = {v}"),
                    Comparison::Ne => format!("Filtrar: {column} ≠ {v}"),
                    Comparison::Lt => format!("Filtrar: {column} < {v}"),
                    Comparison::Le => format!("Filtrar: {column} ≤ {v}"),
                    Comparison::Gt => format!("Filtrar: {column} > {v}"),
                    Comparison::Ge => format!("Filtrar: {column} ≥ {v}"),
                    Comparison::Contains => format!("Filtrar: {column} contiene «{v}»"),
                    Comparison::IsNull => format!("Filtrar: {column} ausente"),
                    Comparison::NotNull => format!("Filtrar: {column} con valor"),
                }
            }
            Self::Impute { column, method, value } => match method {
                ImputeMethod::Mean => format!("Imputar {column} con la media"),
                ImputeMethod::Median => format!("Imputar {column} con la mediana"),
                ImputeMethod::Mode => format!("Imputar {column} con la moda"),
                ImputeMethod::Constant => format!("Imputar {column} con {}", plain(value)),
            },
            Self::Math { column, function, output } => {
                let f = match function {
                    MathFunction::Log => "log",
                    MathFunction::Sqrt => "raíz cuadrada",
                    MathFunction::Zscore => "estandarización z",
                    MathFunction::Minmax => "escala min-max",
                };
                format!("Transformar {column}: {f} → {}", output.as_ref().unwrap_or(column))
            }
            Self::Cast { column, to } => {
                let t = match to {
                    TargetType::Number => "número",
                    TargetType::Integer => "entero",
                    TargetType::Text => "texto",
                    TargetType::Date => "fecha",
                };
                format!("Convertir {column} a {t}")
            }
            Self::Derive { name, expression } => format!("Crear {name} = {expression}"),
            Self::Dedupe { columns } if columns.is_empty() => "Eliminar filas duplicadas".into(),
            Self::Dedupe { columns } => format!("Eliminar duplicados por {}", columns.join(", ")),
            Self::Sort { column, descending } => {
                format!("Ordenar por {column} {}", if *descending { "↓" } else { "↑" })
            }
            Self::Rename { from, to } => format!("Renombrar {from} → {to}"),
            Self::Drop { columns } => format!("Quitar {}", columns.join(", ")),
        }
    }
}
