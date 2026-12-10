import { nativeJson } from "./native-addon.js"

export interface StorageOptions {
  dir: string
}

export namespace Storage {
  export function create({ dir }: StorageOptions) {
    function call<T>(operation: string, ...args: unknown[]): Promise<T> {
      return nativeJson("nativeSessions", "storage", dir, `json.${operation}`, JSON.stringify(args))
    }
    async function readIfPresent<T>(key: string): Promise<T | undefined> {
      const text = await call<string | null>("read", key)
      return text === null ? undefined : JSON.parse(text)
    }
    async function read<T>(key: string): Promise<T | undefined> {
      const text = await call<string | null>("readOptional", key)
      try {
        return text === null ? undefined : JSON.parse(text)
      } catch {
        return undefined
      }
    }
    async function write<T>(key: string, value: T, atomic: boolean): Promise<void> {
      const text = JSON.stringify(value, null, 2)
      if (text === undefined) throw new TypeError("Storage value is not JSON serializable")
      await call("write", key, text, atomic)
    }

    return {
      read,
      readIfPresent,
      write: <T>(key: string, value: T) => write(key, value, false),
      writeAtomically: <T>(key: string, value: T) => write(key, value, true),
      async update<T>(key: string, update: (existing: T) => T): Promise<T> {
        const existing = await read<T>(key)
        const updated = update(existing === undefined ? JSON.parse("{}") : existing)
        await write(key, updated, false)
        return updated
      },
      async remove(key: string): Promise<void> { await call("remove", key) },
      list: (prefix: string) => call<string[]>("list", prefix),
      exists: (key: string) => call<boolean>("exists", key),
    }
  }
}

export type Storage = ReturnType<typeof Storage.create>
