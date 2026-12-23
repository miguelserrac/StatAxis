// Mirror of the structures defined in the engine crates.

export type Status = "ok" | "warn" | "violated";
export type NumberFormat = "auto" | "integer" | "percent" | "p_value" | "money" | "fine";
export type Cell = null | boolean | number | string;
export type ColumnKind = "number" | "integer" | "text" | "boolean" | "date";
export type Json = Record<string, any>;

export interface ColumnSchema {
  name: string;
  kind: ColumnKind;
}
export interface DatasetInfo {
  id: string;
  name: string;
  source: DataSource;
  recipe: TransformStep[];
  steps: string[];
  rows: number;
  columns: ColumnSchema[];
  bytes: number;
  loaded: boolean;
  error: string | null;
  /** Columns given by a formula. */
  calculated: string[];
  undo: number;
  redo: number;
  /** Grows with every change of the data. */
  revision: number;
}
export type DataSource = { type: "csv" | "parquet" | "excel" | "sqlite" | "sample" | "join" | "table" } & Json;
/** Change of a table; rows and columns are counted from zero. */
export type TableEdit =
  | { op: "write"; row: number; column: number; cells: (string | number | null)[][]; header?: boolean }
  | { op: "clear"; row: number; column: number; rows: number; columns: number }
  | { op: "fill"; row: number; column: number; rows: number; columns: number; pattern: number; right?: boolean }
  | { op: "insert_rows"; at: number; count: number }
  | { op: "delete_rows"; rows: number[] }
  | { op: "move_rows"; rows: number[]; to: number }
  | { op: "add_column"; name?: string; at?: number; kind?: string }
  | { op: "rename_column"; from: string; to: string }
  | { op: "delete_columns"; columns: string[] }
  | { op: "move_column"; column: string; to: number }
  | { op: "set_kind"; column: string; kind: string }
  | { op: "sort"; keys: { column: string; descending: boolean }[] }
  | { op: "keep"; condition: string }
  | { op: "dedupe"; columns: string[] }
  | { op: "replace"; search: { text: string; columns: string[]; whole: boolean; match_case: boolean }; with: string };
export interface Recoverable {
  id: string;
  name: string;
  path: string | null;
  saved_at: number;
}
export type TransformStep = { op: string } & Json;

export interface NumericProfile {
  mean: number;
  median: number;
  std: number;
  iqr: number;
  skewness: number | null;
  kurtosis: number | null;
  min: number;
  p05: number;
  q1: number;
  q3: number;
  p95: number;
  max: number;
  outliers_iqr: number;
  outliers_z: number;
}
export interface ColumnProfile extends ColumnSchema {
  nulls: number;
  null_share: number;
  distinct: number;
  numeric?: NumericProfile;
  bins: number[];
  bin_labels: string[];
}

export interface Metric {
  key: string;
  label: string;
  value: Cell;
  format: NumberFormat;
  tone?: Status;
}
export interface QuickAction {
  label: string;
  kind: string;
  params: Json;
  /** Condition added to the selection of rows. */
  filter?: string;
}
export interface Assumption {
  key: string;
  name: string;
  status: Status;
  statistic: number | null;
  p_value: number | null;
  explanation: string;
  action?: QuickAction;
}
export type Section = "summary" | "diagnostics" | "validation";
export interface ResultTable {
  id: string;
  title: string;
  section: Section;
  columns: { label: string; format: NumberFormat }[];
  rows: Cell[][];
  /** Rows that stand out, such as totals. */
  strong?: number[];
}
export type AreaFill = "none" | "filled" | "stacked";
type Num = number | null;
export interface LineSeries {
  name: string;
  x: Num[];
  y: Num[];
  style: "solid" | "dashed" | "step";
  secondary: boolean;
  area?: AreaFill;
}
export interface Band {
  name: string;
  x: Num[];
  lower: Num[];
  upper: Num[];
}
export interface PointSet {
  name: string;
  x: Num[];
  y: Num[];
  /** What identifies each point. */
  labels?: string[];
  /** Size of each bubble. */
  sizes?: number[];
  /** The names are always written. */
  named?: boolean;
}
export interface Marker {
  axis: "x" | "y";
  value: number;
  label: string;
}
export interface BarSeries {
  name: string;
  values: Num[];
  /** Drawn against the axis on the right. */
  secondary?: boolean;
  area?: AreaFill;
}
export interface MeanSeries {
  name: string;
  mean: Num[];
  low: Num[];
  high: Num[];
}
export type ChartData =
  | { type: "histogram"; edges: number[]; counts: number[]; lines: LineSeries[]; markers: Marker[] }
  | { type: "line"; series: LineSeries[]; bands: Band[]; points: PointSet[]; markers: Marker[]; x_axis: "value" | "time" }
  | { type: "scatter"; points: PointSet[]; lines: LineSeries[]; bands: Band[]; markers: Marker[]; vectors: PointSet[] }
  | { type: "bar"; categories: string[]; series: BarSeries[]; horizontal: boolean; stacked: boolean; markers: Marker[]; lines: BarSeries[] }
  | { type: "box"; groups: { name: string; low: number; q1: number; median: number; q3: number; high: number; mean: number; outliers: number[] }[] }
  | { type: "means"; categories: string[]; series: MeanSeries[]; legend: string }
  | { type: "heatmap"; x: string[]; y: string[]; values: Num[][]; min: number; max: number }
  | { type: "contour"; x: number[]; y: number[]; values: Num[][]; lines: { value: number; segments: [number, number, number, number][] }[]; points: PointSet[]; corners: string[] }
  | { type: "pie"; categories: string[]; values: number[] }
  | { type: "matrix"; names: string[]; columns: Num[][]; correlations: Num[][]; groups: string[]; codes: number[] }
  | { type: "dendrogram"; labels: string[]; merges: { left: number; right: number; height: number; size: number }[]; cut: number }
  | { type: "graph"; nodes: { id: string; label: string; role: string; depth: number }[]; edges: [string, string][] };
/** Look of a chart edited by hand; what is missing keeps its usual value. */
export interface ChartStyle {
  title?: string;
  x_label?: string;
  y_label?: string;
  x_min?: number;
  x_max?: number;
  y_min?: number;
  y_max?: number;
  colors?: string[];
  width?: number;
  background?: string;
  show_title?: boolean;
}
export interface Chart {
  id: string;
  title: string;
  section: Section;
  x_label: string;
  y_label: string;
  /** Name of the axis on the right, when some series uses it. */
  y2_label?: string;
  /** Marks of the vertical axis when its scale is not linear. */
  y_ticks?: { value: number; label: string }[];
  /** Marks of decimal logarithms. */
  x_ticks?: { value: number; label: string }[];
  style?: ChartStyle;
  data: ChartData;
}
export interface ResultRecord {
  id: string;
  kind: string;
  params: Json;
  dataset_id: string | null;
  dataset_name: string | null;
  /** Condition that the rows had to meet, with the rows left and the total. */
  filter?: string;
  selected?: [number, number];
  seed: number;
  origin: "gui" | "mcp";
  created_at: number;
  duration_ms: number;
  title: string;
  subtitle: string;
  metrics: Metric[];
  assumptions: Assumption[];
  /** Fitted model written with its numbers. */
  equation?: string;
  interpretation: string[];
  tables: ResultTable[];
  charts: Chart[];
  payload: any;
}
export interface ResultSummary {
  id: string;
  kind: string;
  title: string;
  subtitle: string;
  dataset_name: string | null;
  origin: "gui" | "mcp";
  created_at: number;
  /** The data have changed since it was computed. */
  stale: boolean;
}

export interface SavedModel {
  id: string;
  name: string;
  kind: string;
  params: Json;
  filter?: string;
}
export type ReportBlock =
  | { type: "heading"; id: string; text: string; level: number }
  | { type: "note"; id: string; text: string }
  | { type: "result"; id: string; result_id: string; comment: string; parts?: Record<string, Part> }
  | { type: "image"; id: string; image_id: string; title: string; number?: string; width: number };
/** Presence, number and title of one element of a result in the report. */
export interface Part {
  hidden?: boolean;
  number?: string;
  title?: string;
}
export interface Layout {
  cover: boolean;
  subtitle: string;
  authors: string;
  date: string;
  logos: string[];
  header: string;
  page_numbers: boolean;
  provenance: boolean;
  datasets: boolean;
}
export interface Outline {
  items: { block: string; key: string; kind: "table" | "figure"; number: string; auto: boolean; title: string }[];
  sections: { title: string; level: number; words: number; tables: number }[];
  words: number;
  tables: number;
}
export interface ImageInfo {
  id: string;
  name: string;
  width: number;
  height: number;
}
export interface Project {
  name: string;
  seed: number;
  models: SavedModel[];
  report: ReportBlock[];
  layout: Layout;
  notes: string;
}
export interface Memory {
  cache: number;
  budget: number;
  process: number;
  loaded: number;
}
export interface Settings {
  theme: "light" | "dark";
  lang: "es" | "en";
  threads: number;
  memory_mb: number;
  mcp_enabled: boolean;
  mcp_port: number;
  mcp_token: string;
  mcp_folders: string[];
  auto_focus: boolean;
  recent: string[];
}
export interface McpStatus {
  running: boolean;
  port: number;
  error: string | null;
  bridge: string;
}
export interface Catalog {
  version: string;
  samples: { name: string; title: string; description: string }[];
  optimization_templates: { id: string; title: string; description: string; params: Json }[];
  risk_template: RiskModel;
  functions: string[];
  formulas: { name: string; signature: string; group: string; help: string }[];
}

export type Distribution = { family: string } & Json;
export interface Curve {
  discrete: boolean;
  x: number[];
  y: number[];
  mean: number;
  p5: number;
  p95: number;
}
export interface RiskModel {
  inputs: { name: string; distribution: Distribution }[];
  equations: { name: string; expression: string }[];
  outputs: { name: string; label?: string | null; threshold?: number | null; goal: "higher" | "lower" }[];
  correlations?: { names: string[]; matrix: number[][] } | null;
  iterations: number;
  sampling: "latin_hypercube" | "monte_carlo";
}

export interface McpCall {
  type: "mcp_call";
  tool: string;
  arguments: any;
  ok: boolean;
  message: string;
  result_id: string | null;
  at: number;
  duration_ms: number;
}
export type EngineEvent =
  | { type: "result_added"; result_id: string; kind: string; title: string; origin: "gui" | "mcp" }
  | { type: "datasets_changed" }
  | { type: "project_changed" }
  | { type: "focus_result"; result_id: string }
  | { type: "progress"; job_id: string; fraction: number; message: string }
  | { type: "log"; level: string; message: string; at: number };

export interface EngineError {
  code: string;
  message: string;
  hint: string | null;
}
