import { render } from "@solidjs/web";
import "./styles/base.css.ts";
import App from "./App";
import { Application, createApplication } from "./lib/application";

const root = document.getElementById("root");
if (!root) throw new Error("Missing application root");
root.replaceChildren();
render(() => {
  const app = createApplication();
  return (
    <Application value={app}>
      <App />
    </Application>
  );
}, root);
