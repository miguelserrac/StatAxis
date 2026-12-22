import { Database, FileSpreadsheet, Table2 } from "lucide-react";
import { t } from "../lib/i18n";
import { DataGrid } from "../components/Grid";
import { Button, Empty } from "../components/ui";
import { activeDataset, attempt, newTable, useStore } from "../lib/store";

export function Datos() {
  const dataset = useStore(activeDataset);
  if (!dataset)
    return (
      <Empty icon={Database} title={t("No hay datos cargados")}>
        <p className="mb-3">{t("Escribe los datos en una tabla nueva o importa un archivo CSV, Excel, Parquet o SQLite. Los originales nunca se modifican.")}</p>
        <span className="flex justify-center gap-2">
          <Button variant="primary" icon={Table2} onClick={() => void attempt(newTable)}>{t("Nueva tabla")}</Button>
          <Button icon={FileSpreadsheet} onClick={() => useStore.setState({ dialog: "import" })}>{t("Importar datos")}</Button>
        </span>
      </Empty>
    );
  return <DataGrid key={dataset.id} dataset={dataset} />;
}
