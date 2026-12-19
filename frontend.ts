import { rm } from "node:fs/promises";
import { solid } from "@earthlings/solid-bun-plugin";
import vanillaExtract from "./build/vanilla-extract";

const mode = Bun.argv[2];
if (mode === "dev" || mode === "fixture") {
  const { default: page } =
    mode === "dev" ? await import("./index.html") : await import("./tests/desktop.html");
  const server = Bun.serve({
    hostname: "localhost",
    port: mode === "dev" ? 5173 : 5174,
    development: { hmr: true },
    routes: { "/": page },
  });
  console.log(`Development server listening at ${server.url}`);
} else if (mode === "preview") {
  const routes: Record<string, Response> = {};
  for await (const file of new Bun.Glob("**/*").scan("dist")) {
    routes[file === "index.html" ? "/" : "/" + file] = new Response(Bun.file("dist/" + file));
  }
  if (!routes["/"]) throw new Error("Run bun run build before preview");
  const server = Bun.serve({ hostname: "localhost", port: 4173, development: false, routes });
  console.log(`Preview listening at ${server.url}`);
} else if (mode === "build" || mode === "inventory") {
  const bundle = await Bun.build({
    entrypoints: ["./index.html"],
    target: "browser",
    conditions: ["browser", "production"],
    define: { "process.env.NODE_ENV": '"production"' },
    minify: true,
    splitting: true,
    plugins: [vanillaExtract, solid({ generate: "dom" })],
    metafile: mode === "inventory",
  });
  if (mode === "inventory") {
    if (!bundle.metafile) throw new Error("Missing bundle metadata");
    const modules = new Set<string>();
    for (const output of Object.values(bundle.metafile.outputs)) {
      for (const [file, input] of Object.entries(output.inputs)) {
        if (input.bytesInOutput && file.includes("node_modules/")) modules.add(file);
      }
    }
    console.log(JSON.stringify([...modules]));
  } else {
    await rm("dist", { recursive: true, force: true });
    await Promise.all(bundle.outputs.map((file) => Bun.write("dist/" + file.path, file)));
    for (const file of bundle.outputs) console.log(`${file.path}  ${file.size} bytes`);
  }
} else {
  throw new Error("Expected dev, fixture, build, preview, or inventory");
}
