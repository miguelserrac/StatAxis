import { Database, FileSpreadsheet, FlaskConical } from "lucide-react";
import { DataGrid } from "../components/Tables";
import { Button, Empty } from "../components/ui";
import { activeDataset, useStore } from "../lib/store";

export function Datos() {
  const dataset = useStore(activeDataset);
  if (!dataset)
    return (
      <Empty icon={Database} title="No hay datos cargados">
        <p className="mb-3">Importa un archivo CSV, Excel, Parquet o SQLite, o prueba con un conjunto de muestra. Los originales nunca se modifican.</p>
        <span className="flex justify-center gap-2">
          <Button variant="primary" icon={FileSpreadsheet} onClick={() => useStore.setState({ dialog: "import" })}>
            Importar datos
          </Button>
          <Button icon={FlaskConical} onClick={() => useStore.setState({ dialog: "samples" })}>
            Datos de muestra
          </Button>
        </span>
      </Empty>
    );
  return <DataGrid dataset={dataset} />;
}
