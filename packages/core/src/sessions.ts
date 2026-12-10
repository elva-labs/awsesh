import { nativeJson, optional } from "./native-addon.js"
import type { SSOSession } from "./types.js"

export interface SessionsOptions {
  dir: string
}

export namespace Sessions {
  export function create({ dir }: SessionsOptions) {
    function call<T>(operation: string, ...args: unknown[]) {
      return nativeJson<T>("nativeSessions", "sessions", dir, `sessions.${operation}`, JSON.stringify(args))
    }

    return {
      list: () => call<SSOSession[]>("list"),
      load: (name: string) => optional(call<SSOSession | null>("get", name)),
      save: async (session: SSOSession): Promise<void> => { await call("save", session, null) },
      remove: async (name: string): Promise<void> => { await call("remove", name) },
      exists: (name: string) => call<boolean>("exists", name),
      count: () => call<number>("count"),
    }
  }
}

export type Sessions = ReturnType<typeof Sessions.create>
