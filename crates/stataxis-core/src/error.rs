//! Typed errors with messages aimed at the end user (Spanish).

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

pub type Result<T, E = StatError> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StatError {
    #[error("{0}")]
    InvalidInput(String),
    #[error("No existe la columna «{0}» en el conjunto de datos.")]
    ColumnNotFound(String),
    #[error("La columna «{0}» no es numérica.")]
    NotNumeric(String),
    #[error("Datos insuficientes para {context}: se necesitan al menos {needed} observaciones y hay {got}.")]
    InsufficientData {
        context: String,
        needed: usize,
        got: usize,
    },
    #[error("La matriz es singular o está mal condicionada en {0}.")]
    SingularMatrix(String),
    #[error("El algoritmo no convergió en {0}.")]
    NotConverged(String),
    #[error("Expresión no válida: {message} (posición {position}).")]
    Expression { message: String, position: usize },
    #[error("Dependencia circular en el modelo: {0}.")]
    CircularDependency(String),
    #[error("No se pudo leer o escribir «{path}»: {message}")]
    Io { path: String, message: String },
    #[error("Contenido no válido: {0}")]
    Parse(String),
    #[error("Acceso denegado: {0}")]
    PermissionDenied(String),
    #[error("No se encontró {0}.")]
    NotFound(String),
    #[error("Ejecución cancelada por el usuario.")]
    Cancelled,
    #[error("Error del optimizador: {0}")]
    Solver(String),
    #[error("Error interno: {0}")]
    Internal(String),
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
                Some("Elige una columna numérica o conviértela desde la receta de transformaciones.")
            }
            Self::InsufficientData { .. } => {
                Some("Revisa los filtros y los valores ausentes, o carga más observaciones.")
            }
            Self::SingularMatrix(_) => Some(
                "Elimina variables redundantes o constantes; la regularización Ridge también tolera la colinealidad.",
            ),
            Self::NotConverged(_) => {
                Some("Estandariza las variables, simplifica el modelo o aumenta el número de observaciones.")
            }
            Self::CircularDependency(_) => {
                Some("Reescribe las ecuaciones para que ninguna variable dependa de sí misma.")
            }
            Self::ColumnNotFound(_) => {
                Some("Comprueba el nombre: puede haber cambiado al editar la receta.")
            }
            Self::Io { .. } => Some("Comprueba que el archivo existe y que no está abierto en exclusiva."),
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
