# StatAxis

Estación de trabajo de escritorio para estadística, econometría, series temporales, riesgo financiero y optimización. Forma parte de **Axis Suite**, junto a BackAxis. Es software libre (licencia MIT) y funciona en Windows 10 y 11.

StatAxis no es una hoja de cálculo. Cargas datos, asignas el papel de cada variable, eliges un análisis y obtienes gráficos interactivos, diagnósticos, avisos sobre los supuestos que no se cumplen e informes que se pueden reproducir.

- **Local.** Los cálculos se hacen en tu equipo. No usa servicios de pago ni API remotas.
- **Determinista.** Todo lo aleatorio parte de una semilla visible y guardada en el proyecto: la misma semilla da el mismo resultado.
- **Motor en Rust.** La interfaz, el servidor MCP y el puente de línea de órdenes usan el mismo motor.
- **Poca memoria.** Los datos viven en una caché con límite configurable. La interfaz solo recibe esquemas, agregados y páginas de filas.

## Qué incluye

| Módulo | Contenido |
| --- | --- |
| **Datos** | CSV y TSV con detección de separador y codificación, Parquet, Excel (hoja y rango), SQLite (tabla o `SELECT` de solo lectura) y cinco conjuntos de muestra. Perfil por columna, uniones con vista previa de las filas sin pareja y receta de transformaciones reversible. |
| **Estadística** | Descriptivos, normalidad con QQ-plot y banda del 95 %, ajuste de distribuciones, contrastes paramétricos y no paramétricos con tamaño del efecto, tablas de contingencia y correlaciones. |
| **Modelos** | OLS, WLS y errores HC3 con diagnóstico completo; Ridge, Lasso y ElasticNet; regresión logística; PCA; K-Means++, jerárquico y DBSCAN; MSTL, ETS, ARIMA/SARIMA/ARIMAX y GARCH(1,1). |
| **Riesgo** | Simulación de Monte Carlo o hipercubo latino de 1.000 a 250.000 iteraciones, correlaciones de Iman-Conover, ecuaciones con `npv`, `irr`, `xirr`, `mirr`, `payback`, `pv` y `pmt`, VaR, CVaR y tornado. |
| **Solver** | Programación lineal y entera con precios sombra, costes reducidos y rangos de sensibilidad; cartera de Markowitz con frontera eficiente; escenarios, también a partir de los percentiles de una simulación; importación de `.lp` y `.mps`. |
| **Informes** | Cuaderno ordenable con resultados fijados, apartados y notas. Exporta HTML, Markdown, JSON reproducible y XLSX. El PDF se obtiene desde el diálogo de impresión. |

Cuando un supuesto no se cumple, StatAxis lo explica y, si existe una alternativa robusta, ofrece un botón para aplicarla.

### Atajos

| Atajo | Acción |
| --- | --- |
| `Ctrl+Enter` | Ejecutar el análisis |
| `Ctrl+K` | Paleta de órdenes |
| `Ctrl+S` | Guardar el proyecto `.stataxis` |
| `Ctrl+E` | Exportar el informe |
| `Ctrl+B` | Mostrar u ocultar el explorador y el inspector |
| `Ctrl+J` | Mostrar u ocultar el panel inferior |

## Arquitectura

```text
crates/
  stataxis-core     Tipos comunes, resultados, proyecto, recetas, expresiones y límites de cómputo
  stataxis-io       Importación, perfiles, uniones, transformaciones y conjuntos de muestra
  stataxis-stats    Distribuciones, contrastes, correlaciones y supuestos
  stataxis-models   Regresión, multivariante, clustering y series temporales
  stataxis-risk     Simulación de Monte Carlo y funciones financieras
  stataxis-optim    Programación lineal, entera y cuadrática
  stataxis-report   Informes HTML, Markdown, JSON y XLSX
  stataxis-mcp      Motor de la sesión, servidor MCP por HTTP y puente stdio
apps/desktop        Ventana en Tauri v2 (src-tauri) e interfaz en React y TypeScript (src)
```

Cada análisis recibe una estructura de parámetros y devuelve un `AnalysisResult` con indicadores, comprobaciones de supuestos, interpretación, tablas y gráficos. Ese resultado es el mismo en la ventana, en los informes y en las respuestas MCP. `apps/desktop/src-tauri` solo gestiona la ventana, los ajustes y los eventos.

Los programas lineales y enteros se resuelven con un solver escrito en Rust. HiGHS está disponible como alternativa opcional en `stataxis-optim` (característica `highs`, desactivada por defecto); necesita CMake y un compilador de C++.

### Archivos de proyecto

Un archivo `.stataxis` es un JSON versionado con las rutas de los datos, las recetas, los análisis guardados, la semilla, los resultados fijados en el informe y las notas. No contiene copias de los datos: si mueves un archivo de origen, tendrás que volver a importarlo.

## Compilar en Windows 10 u 11

Requisitos:

1. [Rust](https://rustup.rs) 1.97 o posterior, con la cadena `x86_64-pc-windows-msvc`.
2. [Build Tools de Visual Studio](https://visualstudio.microsoft.com/es/visual-cpp-build-tools/) con «Desarrollo para el escritorio con C++».
3. [Node.js](https://nodejs.org) 22 o posterior.
4. WebView2, que ya viene con Windows 11 y con Windows 10 actualizado.

Para trabajar en modo desarrollo, desde PowerShell:

```powershell
cd apps\desktop
npm ci
npm run tauri dev
```

Para crear el instalador con el puente `stataxis-mcp.exe` incluido:

```powershell
cargo build --release -p stataxis-mcp
New-Item -ItemType Directory -Force apps\desktop\src-tauri\binaries
Copy-Item target\release\stataxis-mcp.exe apps\desktop\src-tauri\binaries\stataxis-mcp-x86_64-pc-windows-msvc.exe
cd apps\desktop
npm ci
npm run tauri -- build --config src-tauri/tauri.release.conf.json
```

El instalador queda en `target\release\bundle\nsis`. No está firmado, así que Windows puede mostrar un aviso de SmartScreen la primera vez.

### Pruebas

```powershell
cd apps\desktop; npm ci; npm run build; cd ..\..
cargo test --workspace
```

La interfaz se compila antes porque la ventana la incorpora. Las pruebas comparan los resultados numéricos con valores calculados con bibliotecas estadísticas de referencia. Para probar solo el motor, sin las dependencias de la ventana, usa `cargo test`. En Linux, `stataxis-desktop` necesita los paquetes de desarrollo de GTK 3, WebKitGTK 4.1, librsvg y libayatana-appindicator.

## GitHub Actions

El flujo [`build-windows.yml`](.github/workflows/build-windows.yml) se ejecuta en `windows-latest` con cada cambio en `main`, en las solicitudes de cambios, con las etiquetas `v*` y a mano. Compila la interfaz, ejecuta `cargo test --workspace` y publica dos artefactos en la página de cada ejecución:

- **StatAxis-instalador**: el instalador de la aplicación, con el puente incluido.
- **stataxis-mcp**: el ejecutable `stataxis-mcp.exe` suelto.

## Conectar clientes MCP externos

StatAxis implementa el estándar MCP (*Model Context Protocol*). Un cliente compatible puede cargar datos, ejecutar análisis y exportar informes, y los resultados aparecen en la ventana abierta. La píldora `MCP :47831` de la barra superior muestra el estado, permite apagar el servidor y copia las configuraciones siguientes ya completadas.

### HTTP

Con la aplicación abierta, el servidor atiende en `http://127.0.0.1:47831/mcp`:

```json
{
  "mcpServers": {
    "stataxis": {
      "type": "http",
      "url": "http://127.0.0.1:47831/mcp"
    }
  }
}
```

Si defines un token en Ajustes, añade la cabecera:

```json
"headers": { "Authorization": "Bearer TU_TOKEN" }
```

### stdio

El puente `stataxis-mcp.exe` sirve para clientes que lanzan un proceso:

```json
{
  "mcpServers": {
    "stataxis": {
      "command": "C:\\Users\\USUARIO\\AppData\\Local\\StatAxis\\stataxis-mcp.exe",
      "args": []
    }
  }
}
```

Si la aplicación está abierta, el puente le reenvía las peticiones. Si está cerrada, usa su propio motor y los resultados duran lo que dure la conexión.

| Opción | Uso |
| --- | --- |
| `--port 47831` | Puerto de la aplicación, si lo cambiaste |
| `--token TOKEN` | Token de la aplicación; también se lee de `STATAXIS_MCP_TOKEN` |
| `--allow CARPETA` | Limita las carpetas accesibles con el motor propio; se puede repetir |
| `--headless` | No busca la aplicación abierta |
| `--http` | Publica el motor propio por HTTP en lugar de stdio |

### Herramientas, recursos y plantillas

- **Datos:** `dataset_load`, `dataset_sample`, `dataset_profile`, `dataset_transform`, `dataset_join`, `dataset_unload`
- **Estadística:** `stats_describe`, `stats_normality`, `stats_fit_distribution`, `stats_hypothesis_test`, `stats_correlation`
- **Modelos:** `model_regression`, `model_logistic`, `model_pca`, `model_cluster`, `ts_decompose`, `ts_forecast`, `ts_garch`
- **Riesgo y optimización:** `risk_run_montecarlo`, `optim_solve_lp_milp`, `optim_solve_portfolio_qp`, `optim_run_scenarios`
- **Resultados:** `result_details`, `ui_focus_result`, `report_export`
- **Recursos:** `stataxis://datasets`, `stataxis://datasets/{id}/schema`, `stataxis://datasets/{id}/profile`, `stataxis://results`, `stataxis://results/{id}`, `stataxis://workspace/state`
- **Plantillas:** `audit_dataset`, `compare_groups_rigorously`, `build_dcf_risk_model`, `formulate_optimization_problem`

Las respuestas son compactas: identificador del resultado, métricas, avisos de supuestos y hechos para interpretarlo. Las tablas completas se piden por páginas con `result_details`.

### Seguridad

- El servidor solo escucha en `127.0.0.1` y rechaza las peticiones que proceden de páginas web.
- El token Bearer es opcional. Sin él, cualquier programa de tu sesión puede usar el servidor.
- La lista de carpetas permitidas es opcional. Sin ella, un cliente puede leer cualquier archivo de datos al que tengas acceso y guardar informes donde indique.
- Los archivos de origen nunca se modifican y SQLite se abre en modo de solo lectura.

## Licencia

[MIT](LICENSE) © 2026 Miguel Serra Cortés
