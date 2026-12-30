import { createRoot } from "react-dom/client";
import App, { version as v } from "@/components";
import styles from "./app.module.css";
import * as api from "./api.js";

const client = new api.Client();

export async function boot() {
  const run = 1;
  const user = await client.load(run);
  user.rename(v);
  const lazy = await import("./worker");
  return lazy;
}

boot();
createRoot(document.body).render(<App className={styles.shell} />);
