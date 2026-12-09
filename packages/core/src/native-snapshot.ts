import { homedir } from "node:os"
import path from "node:path"
import { loadNativeFunction } from "./native-addon.js"

export type NativeSnapshot =
  | null
  | boolean
  | number
  | string
  | NativeSnapshot[]
  | { [key: string]: NativeSnapshot }

let snapshotJson: ReturnType<typeof loadNativeFunction> | undefined

/** Read the shared Rust core snapshot using the current process environment. */
export async function readNativeSnapshot(): Promise<NativeSnapshot> {
  snapshotJson ??= loadNativeFunction("snapshotJson", "snapshot")
  const home = () => (process.platform === "win32" ? process.env.USERPROFILE : process.env.HOME) || homedir()
  const configDir = path.resolve(process.env.XDG_CONFIG_HOME || path.join(home(), ".config"), "awsesh")
  const dataDir = path.resolve(process.env.XDG_DATA_HOME || path.join(home(), ".local", "share"), "awsesh")
  const json = await snapshotJson(configDir, dataDir, process.versions.bun === undefined)
  if (typeof json !== "string") throw new Error("The native snapshot addon did not return JSON")
  return JSON.parse(json)
}
