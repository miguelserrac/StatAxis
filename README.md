<div align="center">

<img src="apps/desktop/src-tauri/icons/128x128@2x.png" width="104" alt="StatAxis logo" />

# StatAxis

**Statistics, quality, design of experiments, econometrics, risk and optimization for Windows.**
A native desktop workstation where you type or load data, run analyses, check their assumptions and produce reproducible reports, all on your own computer.

[![Build Windows](https://github.com/miguelserrac/StatAxis/actions/workflows/build-windows.yml/badge.svg)](https://github.com/miguelserrac/StatAxis/actions/workflows/build-windows.yml)
[![Latest release](https://img.shields.io/github/v/release/miguelserrac/StatAxis?display_name=tag&sort=semver)](https://github.com/miguelserrac/StatAxis/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-2456e8.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows)

![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-1.97%2B-000000?logo=rust)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![TypeScript](https://img.shields.io/badge/TypeScript-7-3178C6?logo=typescript&logoColor=white)

[**⬇ Download StatAxis-Setup.exe**](https://github.com/miguelserrac/StatAxis/releases/latest/download/StatAxis-Setup.exe)

</div>

> **Disclaimer.** StatAxis is an analytical and educational tool. It does not provide financial, medical or investment advice. Results depend on your data and on the assumptions of each method. Use it at your own risk; see the [MIT License](LICENSE).

> **Languages.** The interface, the results, the reports and the MCP responses are available in **English** and **Spanish**. Change the language in Settings at any time; no restart is needed.

---

![Response surface of a chemical reaction with its optimum, equation and contour charts](docs/screenshots/response-surface.png)

## Highlights

StatAxis covers the daily analysis work usually split between a statistics package and a spreadsheet. You type, paste or import data, assign a role to each variable, choose an analysis and get interactive charts, diagnostics, warnings about the assumptions that do not hold and reports you can reproduce. Its tables are edited like a spreadsheet, but formulas belong to whole columns, not to single cells. It is part of **Axis Suite**, together with [BackAxis](https://github.com/miguelserrac/BackAxis).

- **Local.** Every calculation runs on your machine. No paid services and no remote APIs.
- **Deterministic.** All randomness starts from a visible seed stored in the project: the same seed gives the same result.
- **Rust engine.** The window, the MCP server and the stdio bridge share one engine.
- **Assumption-aware.** When an assumption fails, StatAxis explains it and, if a robust alternative exists, offers a button to apply it.
- **Everything stays up to date.** When the data change, StatAxis marks the results that depended on them and recalculates them with one click. Every table edit can be undone.
- **Safe work.** Projects are saved automatically and offered back after an unexpected shutdown.
- **Light on memory.** Data lives in a cache with a configurable limit; the interface only receives schemas, aggregates and pages of rows.
- **One installer.** The application and the `stataxis-mcp.exe` server are installed together. No Python or other runtime to set up.

## Modules

| Module | What it does |
| --- | --- |
| **Data** | Tables typed by hand or pasted from Excel, with ranges, fill, undo and redo. CSV and TSV with delimiter and encoding detection, Parquet, Excel (sheet and range), SQLite (table or read-only `SELECT`) and 15 sample datasets. Calculated columns, sort, filter, find and replace, recode, split, stack and unstack, joins, column profiles and a reversible transformation recipe. Export to XLSX and CSV. |
| **Statistics** | Descriptives, frequency tables and crosstabs, normality, 21 families of distributions, confidence intervals, a distribution calculator, tests for one and two samples and for proportions, parametric and non-parametric group comparisons with effect sizes and Dunnett's comparisons with a control, repeated measures (Friedman with Kendall's W, McNemar and Cochran's Q), agreement between raters (Cohen's simple and weighted kappa, Fleiss' kappa), Cronbach's alpha, outliers (Grubbs and generalized ESD, excluded with one click and never deleted), correlations, and sample size and power. |
| **Experiments** | Full and fractional factorials, Plackett-Burman, central composite, Box-Behnken, mixture, Taguchi and D-optimal designs with random run orders. Multifactor ANOVA with type III sums of squares, multiple comparisons and optimal conditions, general linear model (ANCOVA, nested factors, repeated measures, variance components), response surfaces and desirability. |
| **Quality** | Control charts (X̄-R, X̄-S, I-MR, p, np, c, u, EWMA, CUSUM and T²) with Western Electric and Nelson rules, capability, gauge R&R and acceptance sampling. Reliability: Weibull, exponential, lognormal and log-logistic with censoring, Kaplan-Meier and log-rank, Cox regression (Efron and Breslow ties, strata, late entries and effects that change over time, Schoenfeld test, predicted curves) and regression of life data with right, left and interval censoring, Arrhenius and inverse power stress and acceleration factors. |
| **Models** | OLS, WLS and HC3 errors with full diagnostics; Ridge, Lasso and ElasticNet; 27 simple curves, polynomial, nonlinear and robust regression; logistic, probit and Poisson; stepwise and all-subsets selection; model comparison. PCA, factor, discriminant, correspondence and canonical analysis, PLS and clustering. MSTL, ETS, ARIMA/SARIMA/ARIMAX, Holt-Winters, moving averages and GARCH(1,1) with automatic comparison. White, Chow, Granger, cointegration and VAR. |
| **Business** | Pivot tables, free chart builder, goal seek and sensitivity tables. |
| **Risk** | Monte Carlo or Latin hypercube simulation with 1,000 to 250,000 iterations, Iman-Conover correlations, equations with `npv`, `irr`, `xirr`, `mirr`, `payback`, `pv` and `pmt`, VaR, CVaR and tornado charts. |
| **Solver** | Linear and integer programming with shadow prices, reduced costs and sensitivity ranges; Markowitz portfolios with the efficient frontier; scenarios, also built from the percentiles of a simulation; `.lp` and `.mps` import. |
| **Reports** | A reorderable notebook with a cover, pinned results, headings, notes and images, numbered tables and figures, and a word counter. Exports Word (DOCX), HTML, Markdown, reproducible JSON and XLSX. PDF through the print dialog. |

The state of every feature is listed in [docs/ROADMAP.md](docs/ROADMAP.md) (in Spanish).

<table>
  <tr>
    <td><img src="docs/screenshots/data.png" alt="Editable table with a small profile of each column" /></td>
    <td><img src="docs/screenshots/anova.png" alt="Multifactor ANOVA with assumption checks" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Editable tables with a profile of each column</sub></td>
    <td align="center"><sub>Multifactor ANOVA with assumption checks and suggested fixes</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/control-chart.png" alt="Means and range control charts" /></td>
    <td><img src="docs/screenshots/regression.png" alt="Linear regression with metrics and assumption checks" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Control charts with out-of-control signals</sub></td>
    <td align="center"><sub>Linear regression</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/cointegration.png" alt="Cointegration of two quarterly series" /></td>
    <td><img src="docs/screenshots/monte-carlo.png" alt="Monte Carlo simulation of an industrial project" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Cointegration and other econometric tests</sub></td>
    <td align="center"><sub>Monte Carlo risk simulation</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/cox-regression.png" alt="Cox regression with a forest plot of the hazard ratios and survival curves of two profiles" /></td>
    <td><img src="docs/screenshots/life-regression.png" alt="Weibull regression of an accelerated life test with temperature and voltage" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Cox regression with survival curves for the profiles you choose</sub></td>
    <td align="center"><sub>Accelerated life test extrapolated to the conditions of use</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/repeated-measures.png" alt="Friedman test of three repeated measures with Kendall's W" /></td>
    <td><img src="docs/screenshots/outliers.png" alt="Generalized ESD test with two outliers and buttons to exclude them" /></td>
  </tr>
  <tr>
    <td align="center"><sub>Repeated measures with Kendall's W and pairwise comparisons</sub></td>
    <td align="center"><sub>Outliers, excluded with the filter and never deleted</sub></td>
  </tr>
</table>

![Time series forecast in the dark theme](docs/screenshots/forecast-dark.png)

![Linear program with shadow prices and sensitivity](docs/screenshots/solver.png)

### Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Run the analysis |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Command palette |
| <kbd>Ctrl</kbd>+<kbd>S</kbd> | Save the `.stataxis` project |
| <kbd>Ctrl</kbd>+<kbd>E</kbd> | Export the report |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | Show or hide the explorer and the inspector |
| <kbd>Ctrl</kbd>+<kbd>J</kbd> | Show or hide the bottom panel |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Find and replace in the table |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> / <kbd>Ctrl</kbd>+<kbd>Y</kbd> | Undo and redo table edits |
| <kbd>F9</kbd> | Save residuals and other columns of a result in the table |

## Download & install

Requires Windows 10 or 11 (x64).

1. Go to the [latest release](https://github.com/miguelserrac/StatAxis/releases/latest) and download **`StatAxis-Setup.exe`** (an `.msi` is also published).
2. Run the installer. `StatAxis-Setup.exe` installs per user and needs no administrator rights; the MSI installs for the whole machine. WebView2, included in Windows 11 and in up-to-date Windows 10, is downloaded if it is missing.
3. Open **StatAxis** and start a blank project, import a file or load one of the sample datasets.

> The installer is not code-signed yet, so Windows SmartScreen may show a warning: click **More info → Run anyway**.

To verify a download, compare its hash with `SHA256SUMS.txt` from the same release:

```powershell
Get-FileHash .\StatAxis-Setup.exe -Algorithm SHA256
```

## MCP server for external clients

StatAxis implements the [Model Context Protocol](https://modelcontextprotocol.io). Any compatible external MCP client can load data, run analyses and export reports, and the results appear in the open window. The `MCP :47831` pill in the top bar shows the status, turns the server off and copies the configurations below, already filled in with your port, token and install path.

### HTTP

While the application is open, the server listens on `http://127.0.0.1:47831/mcp`:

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

If you set a token in Settings, add the header:

```json
"headers": { "Authorization": "Bearer YOUR_TOKEN" }
```

### stdio

`stataxis-mcp.exe`, installed next to `StatAxis.exe`, serves clients that start a process:

```json
{
  "mcpServers": {
    "stataxis": {
      "command": "C:\\Users\\<you>\\AppData\\Local\\StatAxis\\stataxis-mcp.exe",
      "args": []
    }
  }
}
```

The path above is that of the per-user installer; the popover always shows the real one. If the application is open, the bridge forwards requests to it. If it is closed, the bridge uses its own engine and results last as long as the connection.

| Option | Use |
| --- | --- |
| `--port 47831` | Port of the application, if you changed it |
| `--token TOKEN` | Token of the application; also read from `STATAXIS_MCP_TOKEN` |
| `--allow FOLDER` | Limits the folders the bridge's own engine can access; repeatable |
| `--headless` | Does not look for the open application |
| `--http` | Serves its own engine over HTTP instead of stdio |

### Tools, resources and prompts

- **Data:** `dataset_load`, `dataset_sample`, `dataset_profile`, `dataset_transform`, `dataset_join`, `dataset_unload`
- **Tables and designs:** `table_create`, `table_edit`, `table_reshape`, `design_create`
- **Every analysis:** `analysis_catalog` lists the 69 analyses of the application and gives the parameters of any of them; `analysis_run` runs it, on all the rows or on those that meet a condition
- **Statistics:** `stats_describe`, `stats_normality`, `stats_fit_distribution`, `stats_hypothesis_test`, `stats_correlation`
- **Models:** `model_regression`, `model_logistic`, `model_pca`, `model_cluster`, `ts_decompose`, `ts_forecast`, `ts_garch`
- **Risk and optimization:** `risk_run_montecarlo`, `optim_solve_lp_milp`, `optim_solve_portfolio_qp`, `optim_run_scenarios`
- **Results:** `result_details`, `result_save_columns`, `ui_focus_result`, `report_export`
- **Resources:** `stataxis://datasets`, `stataxis://datasets/{id}/schema`, `stataxis://datasets/{id}/profile`, `stataxis://results`, `stataxis://results/{id}`, `stataxis://workspace/state`
- **Prompts:** `audit_dataset`, `compare_groups_rigorously`, `build_dcf_risk_model`, `formulate_optimization_problem`

The most common analyses have a tool of their own; the others are reached through the catalog, so that clients do not have to read dozens of definitions. Responses are compact: result identifier, metrics, assumption warnings and facts to interpret it. Full tables are paged with `result_details`.

### Security

- The server only listens on `127.0.0.1` and rejects requests coming from web pages.
- The bearer token is optional. Without it, any program in your session can use the server.
- The list of allowed folders is optional. Without it, a client can read any data file you have access to and save reports where it asks.
- Source files are never modified and SQLite is opened read-only. Editing a dataset stores the edited table in the project.

## Architecture

A Cargo workspace with the engine in independent crates and a thin Tauri v2 shell on top.

```mermaid
flowchart LR
    subgraph App["StatAxis.exe (Tauri v2)"]
        UI[React + TypeScript<br/>WebView2]
        SH[Window, settings, events]
        HTTP[MCP over HTTP<br/>127.0.0.1]
    end
    subgraph Engine["Rust engine"]
        E[stataxis-mcp<br/>session engine]
        L[io · stats · models<br/>risk · optim · report]
    end
    CL[External MCP client]
    BR[stataxis-mcp.exe<br/>stdio bridge]

    UI -- IPC --> SH
    SH --> E
    HTTP --> E
    E --> L
    CL -- HTTP --> HTTP
    CL -- stdio --> BR
    BR -- forwards --> HTTP
```

```text
crates/
  stataxis-core     Common types, results, project, recipes, expressions and compute limits
  stataxis-io       Import, table editing, formulas, profiles, joins and sample datasets
  stataxis-stats    Distributions, tests, power, pivot tables, quality and reliability
  stataxis-models   Regression, ANOVA, designs, multivariate analysis, time series and econometrics
  stataxis-risk     Monte Carlo simulation, goal seek and financial functions
  stataxis-optim    Linear, integer and quadratic programming
  stataxis-report   Word, HTML, Markdown, JSON and XLSX reports
  stataxis-mcp      Session engine, MCP server over HTTP and stdio bridge
apps/desktop        Tauri v2 window (src-tauri) and React + TypeScript interface (src)
```

Each analysis takes a parameter structure and returns an `AnalysisResult` with metrics, assumption checks, interpretation, tables and charts. That result is the same in the window, in reports and in MCP responses.

Linear and integer programs are solved by a solver written in Rust. HiGHS is available as an optional backend of `stataxis-optim` (feature `highs`, off by default); it needs CMake and a C++ compiler.

A `.stataxis` project is a versioned JSON file with recipes, saved analyses, the seed, the report and the tables created or edited in StatAxis, compressed inside the file. Imported files that were not edited are stored as a path: if you move one, you have to import it again. Projects from version 0.1.0 still open.

## Build from source

Requirements:

1. [Rust](https://rustup.rs) 1.97 or later, `x86_64-pc-windows-msvc` toolchain.
2. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++".
3. [Node.js](https://nodejs.org) 22 or later.
4. WebView2.

Development mode:

```powershell
cd apps\desktop
npm ci
npm run tauri dev
```

Installers (NSIS and MSI), written to `target\release\bundle`:

```powershell
cd apps\desktop
npm ci
npm run tauri build
```

Both commands first run `npm run sidecar`, which compiles `stataxis-mcp` and places it in `apps/desktop/src-tauri/binaries` so that Tauri bundles it.

### Tests

```powershell
cd apps\desktop
npm ci
npm run build
npm run sidecar
cd ..\..
cargo test --workspace
```

The desktop crate embeds the interface and the sidecar, so both are built first. Tests compare numerical results with values computed with reference statistical libraries. To test only the engine, run `cargo test`. On Linux, `stataxis-desktop` needs the development packages of GTK 3, WebKitGTK 4.1, librsvg and libayatana-appindicator.

## Releases

[`build-windows.yml`](.github/workflows/build-windows.yml) runs only for `v*` tags and by hand (`workflow_dispatch`); ordinary pushes to `main` do not start it. For a tag, pushed from git or created by publishing a release on GitHub, it runs the tests, builds the installers, checks that both ship `StatAxis.exe` and `stataxis-mcp.exe`, and attaches these files to the release of that tag:

- `StatAxis-Setup.exe`
- `StatAxis-<version>-x64.msi`
- `SHA256SUMS.txt`

A manual run builds the same installers and keeps them as an artifact of the run, without publishing a release.

The tag must match the version in `Cargo.toml`, `apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json`.

## License

[MIT](LICENSE) © 2026 Miguel Serra Cortés · [@miguelserrac](https://github.com/miguelserrac)
