import path from "node:path"
import { createInterface } from "node:readline"
import { configureAppearance, prepareThemeDirectory } from "./appearance"
import { checkUpdate, confirmLaunch, installUpdate } from "./update"
import { configDir, dataDir, dispatchWorkflow } from "./workflow"
import { isWslAvailable, WslWorkspace } from "./wsl"

const helperPath = path.basename(process.execPath).toLowerCase() === "awsesh-sdk.exe"
  ? path.join(path.dirname(process.execPath), "awsesh-sdk-linux-x64")
  : path.resolve(import.meta.dir, "../dist/Sesh/awsesh-sdk-linux-x64")
const workspace = new WslWorkspace(configDir, helperPath)

async function dispatch(request: unknown, id?: number) {
  if (typeof request !== "object" || request === null || !("operation" in request) || typeof request.operation !== "string") throw new Error("Invalid SDK request")
  const args = "args" in request ? request.args : {}
  if (typeof args !== "object" || args === null || Array.isArray(args)) throw new Error("Invalid SDK arguments")
  const values = args as Record<string, unknown>
  switch (request.operation) {
    // Desktop preferences remain local, regardless of the selected AWS workspace.
    case "getAppearance": return configureAppearance(configDir, dataDir)
    case "setAppearance": return configureAppearance(configDir, dataDir, values)
    case "openThemeDirectory": return prepareThemeDirectory(configDir)
    case "checkUpdate": return checkUpdate(values)
    case "installUpdate": return installUpdate(values)
    case "wslStatus": return { available: await isWslAvailable(), enabled: await workspace.enabled() }
    case "setUseWslWorkspace": {
      if (typeof values.enabled !== "boolean") throw new Error("Expected a boolean enabled argument")
      let snapshot: unknown
      if (values.enabled) {
        snapshot = await workspace.enable()
      } else {
        snapshot = await dispatchWorkflow("snapshot", {})
        await workspace.disable()
      }
      return { enabled: values.enabled, snapshot }
    }
    default: return await workspace.enabled()
      ? workspace.request(request.operation, values, id)
      : dispatchWorkflow(request.operation, values)
  }
}

// Requests carrying an ID run concurrently so slow network work never blocks the serialized queue.
const concurrent = new Set(["revalidateAccounts", "checkUpdate", "installUpdate"])

async function respond(request: unknown, id?: number) {
  try {
    const result = await dispatch(request, id)
    process.stdout.write(`${JSON.stringify({ id, result: result ?? null })}\n`)
  } catch (error) {
    process.stdout.write(`${JSON.stringify({ id, error: error instanceof Error ? error.message : "SDK operation failed" })}\n`)
  }
}

async function serve() {
  // Tells a pending update's swap script that this build started.
  await confirmLaunch()
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity })
  try {
    for await (const line of lines) {
      let request: unknown
      try {
        request = JSON.parse(line)
      } catch {
        process.stdout.write(`${JSON.stringify({ error: "Invalid SDK request" })}\n`)
        continue
      }
      if (typeof request === "object" && request && "operation" in request && typeof request.operation === "string" && concurrent.has(request.operation) &&
          "id" in request && typeof request.id === "number" && Number.isSafeInteger(request.id) && request.id > 0) {
        void respond(request, request.id)
      } else {
        await respond(request)
      }
    }
  } finally {
    await workspace.close()
  }
}

await serve()
