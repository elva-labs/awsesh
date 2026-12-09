import { optional } from "./native-addon.js"
import { nativeCallback } from "./native-callback.js"
import type {
  ActiveCredential, AwseshOptions, CurrentCredentialSelection, LastSetCredential, ProfileBinding,
  RoleCredentials, SetCredentialOptions, SetCredentialResult,
} from "./types.js"

export type AccessSetCredential = ProfileBinding & Pick<SetCredentialOptions, "credentials" | "accountName" | "region">
export type CredentialIdentity = Pick<ActiveCredential, "profileName" | "sessionName" | "accountId" | "roleName">
export interface SingleCredentialActivation {
  validate: () => Promise<void>
  rememberAccount: boolean
}

export function createCredentialOperations({ dataDir, awsDir, resolveAwsDir }: AwseshOptions) {
  function call<T>(operation: string, args: unknown[] = [], validate?: () => Promise<void>, fetch?: () => Promise<RoleCredentials>) {
    const callback = resolveAwsDir || validate || fetch ? async (request: string) => {
      if (request === "directory") return resolveAwsDir ? await resolveAwsDir() : awsDir
      if (request === "fetch") return fetch?.()
      await validate?.()
      return true
    } : undefined
    return nativeCallback<T>("nativeCredentials", "credentials", [dataDir, awsDir, operation, JSON.stringify(args)], callback)
  }
  async function write(operation: string, args?: unknown[], validate?: () => Promise<void>, fetch?: () => Promise<RoleCredentials>) {
    await call<null>(operation, args, validate, fetch)
  }
  return {
    credentials: {
      write: (profileName: string, credentials: RoleCredentials, region?: string) =>
        write("write", [{ profileName, credentials, region }]),
      removeProfile: (name: string) => write("remove", [name]),
      listProfiles: () => call<string[]>("list"),
    },
    activeCredentials: {
      list: () => call<ActiveCredential[]>("active.list"),
      save: (credential: ActiveCredential) => write("active.save", [credential]),
      getForAccount: async (accountId: string) =>
        (await call<ActiveCredential[]>("active.list")).filter((entry) => entry.accountId === accountId),
      cleanup: () => write("active.cleanup"),
      remove: (accountId: string, roleName: string) => write("active.remove", [accountId, roleName]),
    },
    renewTrackedCredential: (identity: CredentialIdentity, fetch: () => Promise<RoleCredentials>, validate: () => Promise<void>) =>
      write("renew", [identity], validate, fetch),
    checkAccessSetProfiles: (bindings: readonly ProfileBinding[]) => call<string>("accessSet.check", [bindings]),
    writeAccessSetCredentials: (name: string, directory: string, profiles: readonly AccessSetCredential[], validate: () => Promise<void>) =>
      call<ActiveCredential[]>("accessSet.write", [name, directory, profiles], validate),
    currentSelection: {
      get: () => optional(call<CurrentCredentialSelection | null>("selection")),
    },
    lastSetCredential: {
      get: () => optional(call<LastSetCredential | null>("single.get")),
      save: (credential: LastSetCredential) => write("single.save", [credential]),
      clear: () => write("single.clear"),
    },
    async setCredential(options: SetCredentialOptions, activation?: SingleCredentialActivation): Promise<SetCredentialResult> {
      const { profileName, isDefault } = await call<Omit<SetCredentialResult, "expiration">>(
        "set", [options, activation?.rememberAccount ?? false], activation?.validate,
      )
      return { profileName, isDefault, expiration: options.credentials.expiration }
    },
    clearCredential: (accountId: string, roleName: string, removeProfile?: string) =>
      write("clear", [accountId, roleName, removeProfile]),
    clearSessionCredentials: (name: string, removeProfiles?: boolean) => write("clearSession", [name, removeProfiles ?? false]),
    clearAllCredentials: (removeProfiles?: boolean) => write("clearAll", [removeProfiles ?? false]),
  }
}
