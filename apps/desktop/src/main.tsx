import { createRoot } from "react-dom/client";
import { App } from "./App";
import { useStore } from "./lib/store";
import "./styles.css";

/** The interface is painted again when the language changes. */
const Root = () => <App key={useStore((s) => s.settings.lang)} />;
createRoot(document.getElementById("root")!).render(<Root />);
