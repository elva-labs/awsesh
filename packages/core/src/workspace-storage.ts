import { nativeJson, optional } from "./native-addon.js"
import type { AccountCache, AccountLayout, AwseshOptions, LastSelected, LastSelectedPerSession, SSOSession, TokenCache } from "./types.js"

type StringMap = Record<string, string>
type AccountProfileNames = Record<string, StringMap>
type TokenRecord = Omit<TokenCache, "expiresAt"> & { expiresAt: string }

export function createStorageOperations({ configDir, dataDir }: AwseshOptions) {
  function call<T>(operation: string, ...args: unknown[]) {
    return nativeJson<T>("nativeStorage", "storage", configDir, dataDir, operation, JSON.stringify(args))
  }
  function get<T>(operation: string, ...args: unknown[]) {
    return optional(call<T | null>(operation, ...args))
  }
  async function write(operation: string, ...args: unknown[]): Promise<void> {
    await call<null>(operation, ...args)
  }
  async function token(operation: string, startUrl: string): Promise<TokenCache | undefined> {
    const stored = await get<TokenRecord>(operation, startUrl)
    return stored && { ...stored, expiresAt: new Date(stored.expiresAt), signInId: stored.signInId }
  }
  function preference(section: string) {
    return {
      get: (name: string, accountId: string) => get<string>(`${section}.get`, name, accountId),
      getAll: (name: string) => call<StringMap>(`${section}.getAll`, name),
      save: (name: string, accountId: string, value: string) => write(`${section}.save`, name, accountId, value),
    }
  }
  let accountAccess = Promise.resolve()
  function withAccounts<T>(operation: () => Promise<T>): Promise<T> {
    const result = accountAccess.then(operation)
    accountAccess = result.then(() => {}, () => {})
    return result
  }
  let layoutAccess = Promise.resolve()
  function updateLayout(name: string, update: (layout: AccountLayout) => AccountLayout): Promise<AccountLayout> {
    const result = layoutAccess.then(async () => {
      const previous = await call<AccountLayout>("accountLayout.get", name)
      const updated = update(structuredClone(previous))
      await call("accountLayout.replace", name, previous, updated)
      return updated
    })
    layoutAccess = result.then(() => {}, () => {})
    return result
  }

  return {
    sessions: {
      list: () => call<SSOSession[]>("sessions.list"),
      get: (name: string) => get<SSOSession>("sessions.get", name),
      exists: (name: string) => call<boolean>("sessions.exists", name),
      count: () => call<number>("sessions.count"),
      save: (session: SSOSession, originalName?: string) => write("sessions.save", session, originalName),
      remove: (name: string) => write("sessions.remove", name),
    },
    tokens: {
      get: (startUrl: string) => token("tokens.get", startUrl),
      getWithExpired: (startUrl: string) => token("tokens.getWithExpired", startUrl),
      save: (startUrl: string, value: string, expiresAt: Date) =>
        withAccounts(() => write("tokens.save", startUrl, value, expiresAt.toISOString())),
      remove: (startUrl: string) => withAccounts(() => write("tokens.remove", startUrl)),
      isValid: (cache: TokenCache) => cache.expiresAt > new Date(),
    },
    accounts: {
      get: (name: string) => withAccounts(() => get<AccountCache>("accounts.get", name)),
      save: (name: string, cache: AccountCache) => withAccounts(() => write("accounts.save", name, cache)),
      update: (name: string, update: (cache: AccountCache | undefined) => AccountCache | Promise<AccountCache>) =>
        withAccounts(async () => {
          const previous = await get<AccountCache>("accounts.get", name)
          const updated = await update(structuredClone(previous))
          await call("accounts.replace", name, previous, updated)
          return updated
        }),
    },
    lastSelected: {
      get: () => call<LastSelected>("lastSelected.get"),
      save: (selected: Partial<LastSelected>) => write("lastSelected.save",
        Object.fromEntries(Object.entries(selected).map(([field, value]) => [field, value ?? null]))),
    },
    lastSession: {
      get: () => get<string>("lastSession.get"),
      save: (name: string) => write("lastSession.save", name),
    },
    lastAccountPerSession: {
      get: (name: string) => get<string>("lastAccountPerSession.get", name),
      getAll: () => call<LastSelectedPerSession>("lastAccountPerSession.getAll"),
      save: (name: string, accountId: string) => write("lastAccountPerSession.save", name, accountId),
    },
    lastProfiles: {
      getAll: (name: string) => call<StringMap>("lastProfiles.getAll", name),
    },
    profileNames: {
      get: (name: string, accountName: string, role: string) => get<string>("profileNames.get", name, accountName, role),
      getAll: (name: string) => call<AccountProfileNames>("profileNames.getAll", name),
      getForAccount: (name: string, accountName: string) => call<StringMap>("profileNames.getForAccount", name, accountName),
      save: (name: string, accountName: string, role: string, profile: string) =>
        write("profileNames.save", name, accountName, role, profile),
      remove: (name: string, accountName: string, role: string) => write("profileNames.remove", name, accountName, role),
    },
    preferredRoles: preference("preferredRoles"),
    preferredRegions: preference("preferredRegions"),
    accountLayout: {
      get: (name: string) => call<AccountLayout>("accountLayout.get", name),
      update: async (name: string, update: (layout: AccountLayout) => AccountLayout): Promise<void> => {
        await updateLayout(name, update)
      },
      updateAndGet: updateLayout,
    },
  }
}
