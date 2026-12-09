import path from "node:path"
import { loadNativeFunction } from "./native-addon.js"
import { Storage } from "./storage.js"

let nativeStorage: ReturnType<typeof loadNativeFunction> | null | undefined

function storageBinding() {
  if (nativeStorage === undefined) {
    try {
      nativeStorage = loadNativeFunction("nativeStorage", "storage")
    } catch {
      nativeStorage = null
    }
  }
  return nativeStorage
}

export function createWorkspaceStorage(configDir: string, dataDir: string): Storage {
  const dir = `${dataDir}/storage`
  const storage = Storage.create({ dir })

  return {
    ...storage,
    async read<T>(key: string): Promise<T | undefined> {
      const readNative = storageBinding()
      if (!readNative) return storage.read<T>(key)

      let text: unknown
      try {
        const absoluteDataDir = path.dirname(path.resolve(dir))
        const json = await readNative(
          path.resolve(configDir), absoluteDataDir, "storage.readText", JSON.stringify([key]),
        )
        text = typeof json === "string" ? JSON.parse(json) : undefined
      } catch {
        return storage.read<T>(key)
      }

      if (text === null) return undefined
      if (typeof text !== "string") return storage.read<T>(key)
      try {
        // Keep the SDK's parsing semantics for legacy JSON records.
        return JSON.parse(text)
      } catch {
        return undefined
      }
    },
  }
}
