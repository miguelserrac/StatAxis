//! Typed errors with messages aimed at the end user.
//!
//! `Display` gives a translatable text; see [`crate::i18n`].

use crate::{t, tf};
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

pub type Result<T, E = StatError> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq)]
pub enum StatError {
    InvalidInput(String),
    ColumnNotFound(String),
    NotNumeric(String),
    InsufficientData {
        context: String,
        needed: usize,
        got: usize,
    },
    SingularMatrix(String),
    NotConverged(String),
    Expression { message: String, position: usize },
    CircularDependency(String),
    Io { path: String, message: String },
    Parse(String),
    PermissionDenied(String),
    NotFound(String),
    Cancelled,
    Solver(String),
    Internal(String),
}

impl std::error::Error for StatError {}

impl std::fmt::Display for StatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Self::InvalidInput(m) => m.clone(),
            Self::ColumnNotFound(c) => tf!("No existe la columna «{}» en el conjunto de datos.", c),
            Self::NotNumeric(c) => tf!("La columna «{}» no es numérica.", c),
            Self::InsufficientData { context, needed, got } => {
                tf!("Datos insuficientes para {}: se necesitan al menos {} observaciones y hay {}.", context, needed, got)
            }
            Self::SingularMatrix(c) => tf!("La matriz es singular o está mal condicionada en {}.", c),
            Self::NotConverged(c) => tf!("El algoritmo no convergió en {}.", c),
            Self::Expression { message, position } => tf!("Expresión no válida: {} (posición {}).", message, position),
            Self::CircularDependency(c) => tf!("Dependencia circular en el modelo: {}.", c),
            Self::Io { path, message } => tf!("No se pudo leer o escribir «{}»: {}", path, message),
            Self::Parse(m) => tf!("Contenido no válido: {}", m),
            Self::PermissionDenied(m) => tf!("Acceso denegado: {}", m),
            Self::NotFound(m) => tf!("No se encontró {}.", m),
            Self::Cancelled => t!("Ejecución cancelada por el usuario.").into(),
            Self::Solver(m) => tf!("Error del optimizador: {}", m),
            Self::Internal(m) => tf!("Error interno: {}", m),
        })
    }
}

impl StatError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }

    pub fn insufficient(context: impl Into<String>, needed: usize, got: usize) -> Self {
        Self::InsufficientData {
            context: context.into(),
            needed,
            got,
        }
    }

    pub fn io(path: impl Into<String>, error: impl std::fmt::Display) -> Self {
        Self::Io {
            path: path.into(),
            message: error.to_string(),
        }
    }

    /// Stable machine-readable identifier.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "invalid_input",
            Self::ColumnNotFound(_) => "column_not_found",
            Self::NotNumeric(_) => "not_numeric",
            Self::InsufficientData { .. } => "insufficient_data",
            Self::SingularMatrix(_) => "singular_matrix",
            Self::NotConverged(_) => "not_converged",
            Self::Expression { .. } => "expression",
            Self::CircularDependency(_) => "circular_dependency",
            Self::Io { .. } => "io",
            Self::Parse(_) => "parse",
            Self::PermissionDenied(_) => "permission_denied",
            Self::NotFound(_) => "not_found",
            Self::Cancelled => "cancelled",
            Self::Solver(_) => "solver",
            Self::Internal(_) => "internal",
        }
    }

    /// Suggested next step for the user, when there is a sensible one.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::NotNumeric(_) => {
                Some(t!("Elige una columna numérica o conviértela desde la receta de transformaciones."))
            }
            Self::InsufficientData { .. } => {
                Some(t!("Revisa los filtros y los valores ausentes, o carga más observaciones."))
            }
            Self::SingularMatrix(_) => Some(
                t!("Elimina variables redundantes o constantes; la regularización Ridge también tolera la colinealidad."),
            ),
            Self::NotConverged(_) => {
                Some(t!("Estandariza las variables, simplifica el modelo o aumenta el número de observaciones."))
            }
            Self::CircularDependency(_) => {
                Some(t!("Reescribe las ecuaciones para que ninguna variable dependa de sí misma."))
            }
            Self::ColumnNotFound(_) => {
                Some(t!("Comprueba el nombre: puede haber cambiado al editar la receta."))
            }
            Self::Io { .. } => Some(t!("Comprueba que el archivo existe y que no está abierto en exclusiva.")),
            _ => None,
        }
    }
}

impl Serialize for StatError {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("StatError", 3)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.serialize_field("hint", &self.hint())?;
        s.end()
    }
}

impl From<serde_json::Error> for StatError {
    fn from(error: serde_json::Error) -> Self {
        Self::Parse(error.to_string())
    }
}
