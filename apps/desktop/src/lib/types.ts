// Mirror of the structures defined in the engine crates.

export type Status = "ok" | "warn" | "violated";
export type NumberFormat = "auto" | "integer" | "percent" | "p_value" | "money";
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
}
export type DataSource = { type: "csv" | "parquet" | "excel" | "sqlite" | "sample" | "join" } & Json;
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
}
type Num = number | null;
export interface LineSeries {
  name: string;
  x: Num[];
  y: Num[];
  style: "solid" | "dashed" | "step";
  secondary: boolean;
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
}
export interface Marker {
  axis: "x" | "y";
  value: number;
  label: string;
}
export interface BarSeries {
  name: string;
  values: Num[];
}
export type ChartData =
  | { type: "histogram"; edges: number[]; counts: number[]; lines: LineSeries[]; markers: Marker[] }
  | { type: "line"; series: LineSeries[]; bands: Band[]; points: PointSet[]; markers: Marker[]; x_axis: "value" | "time" }
  | { type: "scatter"; points: PointSet[]; lines: LineSeries[]; bands: Band[]; markers: Marker[]; vectors: PointSet[] }
  | { type: "bar"; categories: string[]; series: BarSeries[]; horizontal: boolean; stacked: boolean; markers: Marker[]; lines: BarSeries[] }
  | { type: "box"; groups: { name: string; low: number; q1: number; median: number; q3: number; high: number; mean: number; outliers: number[] }[] }
  | { type: "heatmap"; x: string[]; y: string[]; values: Num[][]; min: number; max: number }
  | { type: "dendrogram"; labels: string[]; merges: { left: number; right: number; height: number; size: number }[]; cut: number }
  | { type: "graph"; nodes: { id: string; label: string; role: string; depth: number }[]; edges: [string, string][] };
export interface Chart {
  id: string;
  title: string;
  section: Section;
  x_label: string;
  y_label: string;
  data: ChartData;
}
export interface ResultRecord {
  id: string;
  kind: string;
  params: Json;
  dataset_id: string | null;
  dataset_name: string | null;
  seed: number;
  origin: "gui" | "mcp";
  created_at: number;
  duration_ms: number;
  title: string;
  subtitle: string;
  metrics: Metric[];
  assumptions: Assumption[];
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
}

export interface SavedModel {
  id: string;
  name: string;
  kind: string;
  params: Json;
}
export type ReportBlock =
  | { type: "heading"; id: string; text: string }
  | { type: "note"; id: string; text: string }
  | { type: "result"; id: string; result_id: string; comment: string };
export interface Project {
  name: string;
  seed: number;
  models: SavedModel[];
  report: ReportBlock[];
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
