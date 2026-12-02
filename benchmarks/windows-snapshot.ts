import { resolve } from "node:path"
const variant = resolve(process.argv[2])
const requests = await Bun.file(resolve(variant, "requests.jsonl")).text()
const home = resolve("home")
const child = Bun.spawn([process.execPath, "packages/desktop/bridge/index.ts"], {
  cwd: variant,
  env: { ...process.env, USERPROFILE: home, HOME: home, XDG_CONFIG_HOME: resolve("config"), XDG_DATA_HOME: resolve("data") },
  stdin: new Blob([requests]),
  stdout: "pipe",
  stderr: "inherit",
})
const output = await new Response(child.stdout).text()
if (await child.exited !== 0) throw new Error("SDK helper failed")
const replies = output.trim().split("\n").map(line => JSON.parse(line))
if (replies.length !== requests.trim().split("\n").length || !Array.isArray(replies.at(-1)?.result?.sessions)) {
  throw new Error("Missing startup snapshot")
}
