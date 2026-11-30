export * from "./types"
export { AWSClient } from "./client"
export { Credentials } from "./credentials"
export { Sessions } from "./sessions"
export { Storage } from "./storage"
export { createWorkflow } from "./workflow"

import { createHash, randomUUID } from "node:crypto"
import path from "node:path"
import { AWSClient } from "./client"
import { Credentials } from "./credentials"
import { Sessions } from "./sessions"
import { Storage } from "./storage"
import { legacySessionKey, readJsonFile, sessionStorageKey } from "./filesystem"
import { createProfileSets, readProfileBindings, validateUniqueProfileAccounts } from "./profile-sets"
import { createProfileGroups } from "./profile-groups"
import type {
  AwseshOptions,
  SSOSession,
  SSOLoginInfo,
  TokenCache,
  AccountCache,
  AccountLayout,
  RoleCredentials,
  LastSelected,
  LastSelectedPerSession,
  ActiveCredential,
  LastSetCredential,
  SetCredentialOptions,
  SetCredentialResult,
  ProfileBinding,
} from "./types"

interface TokenCacheStored {
  token: string
  expiresAt: string
  startUrl: string
  signInId?: string
}

type AccountProfileNames = Record<string, Record<string, string>>
type SessionProfileNames = Record<string, AccountProfileNames>
type AccessSetCredential = ProfileBinding & Pick<SetCredentialOptions, "credentials" | "accountName" | "region">

// Coordinate SDK instances sharing either the AWS credentials file or the tracking data.
let credentialStateAccess = Promise.resolve()

function withCredentialState<T>(operation: () => Promise<T>): Promise<T> {
  const result = credentialStateAccess.then(operation)
  credentialStateAccess = result.then(() => {}, () => {})
  return result
}

function trackCredential(options: SetCredentialOptions, profileName: string, isDefault: boolean): ActiveCredential {
  const { credentials, sessionName, accountId, accountName, roleName, region } = options
  return { profileName, accountId, accountName, roleName, sessionName, expiration: credentials.expiration.toISOString(), isDefault, region }
}

function namedProfileTargets(bindings: readonly ProfileBinding[], active: readonly ActiveCredential[]) {
  const profiles = readProfileBindings(bindings)
  validateUniqueProfileAccounts(profiles)
  return new Map(profiles.map(({ alias, sessionName, accountId, roleName }) => {
    const tracked = active.filter((credential) => credential.profileName === alias)
    if (tracked.some((credential) => credential.isDefault || credential.sessionName !== sessionName
      || credential.accountId !== accountId || credential.roleName !== roleName)) {
      throw new Error(`AWS credentials profile ${alias} is tracked for a different account, role, or SSO session`)
    }
    return [alias, tracked.length > 0]
  }))
}

function hashUrl(url: string): string {
  return createHash("sha256").update(url).digest("hex").slice(0, 16)
}

function own<T>(record: Record<string, T> | undefined, key: string): T | undefined {
  return record && Object.hasOwn(record, key) ? record[key] : undefined
}

export function createAwsesh(options: AwseshOptions) {
  const { configDir, dataDir, awsDir } = options

  const storage = Storage.create({ dir: `${dataDir}/storage` })
  const sessions = Sessions.create({ dir: `${configDir}/sessions` })
  const clients = new Map<string, AWSClient>()
  let accountStateAccess = Promise.resolve()

  function clientForRegion(region: string): AWSClient {
    const existing = clients.get(region)
    if (existing) return existing
    const client = new AWSClient(region)
    clients.set(region, client)
    return client
  }

  async function getToken(startUrl: string): Promise<TokenCache | undefined> {
    const hash = hashUrl(startUrl)
    const data = await storage.read<TokenCacheStored>(`token/${hash}`)
    if (!data) return undefined

    const expiresAt = new Date(data.expiresAt)
    if (expiresAt <= new Date()) return undefined

    return {
      token: data.token,
      expiresAt,
      startUrl: data.startUrl,
      signInId: data.signInId,
    }
  }

  function getRoleCredentials(session: SSOSession, token: string, accountId: string, roleName: string) {
    return clientForRegion(session.ssoRegion).getRoleCredentials(token, accountId, roleName)
  }

  const profileSets = createProfileSets({ getSession: sessions.load, getToken, getRoleCredentials })
  const profileGroups = createProfileGroups(path.join(configDir, "profile-groups"), profileSets.resolve)

  async function profileNamesForSession(sessionName: string): Promise<AccountProfileNames> {
    return own(await storage.read<SessionProfileNames>("preference/profile-names"), sessionName) ?? {}
  }

  // Resolved per-operation so a runtime toggle (e.g. WSL on/off) takes effect immediately
  async function getAwsDir(): Promise<string> {
    return options.resolveAwsDir ? await options.resolveAwsDir() : awsDir
  }

  async function accountCache(name: string) {
    const cache = await storage.read<AccountCache>(`accounts/${sessionStorageKey(name)}`)
    const legacy = legacySessionKey(name)
    if (cache || legacy === undefined) return { cache, legacy: false }
    const session = await readJsonFile<SSOSession>(`${configDir}/sessions/${legacy}.json`).catch(() => undefined)
    return {
      cache: session?.name === name ? await storage.read<AccountCache>(`accounts/${legacy}`) : undefined,
      legacy: true,
    }
  }

  function withAccountState<T>(operation: () => Promise<T>) {
    const result = accountStateAccess.then(operation)
    accountStateAccess = result.then(() => {}, () => {})
    return result
  }

  function updateAccountCache(name: string, update: (cache: AccountCache | undefined) => AccountCache | Promise<AccountCache>) {
    return withAccountState(async () => {
      const { cache } = await accountCache(name)
      const updated = await update(cache)
      await storage.write(`accounts/${sessionStorageKey(name)}`, updated)
      return updated
    })
  }

  async function updateAccountLayout(sessionName: string, fn: (layout: AccountLayout) => AccountLayout): Promise<AccountLayout> {
    const data = await storage.update<Record<string, Partial<AccountLayout>>>("preference/account-layout", (draft) => {
      return { ...draft, [sessionName]: fn({ pinned: [], groups: {}, collapsed: [], ...own(draft, sessionName) }) }
    })
    return { pinned: [], groups: {}, collapsed: [], ...own(data, sessionName) }
  }

  return {
    profileSets,
    profileGroups,

    sessions: {
      list: () => sessions.list(),
      get: (name: string) => sessions.load(name),
      save: async (session: SSOSession, originalName?: string) => {
        if (originalName === undefined || originalName === session.name) {
          const { cache, legacy } = await accountCache(session.name)
          if (legacy && cache) await storage.write(`accounts/${sessionStorageKey(session.name)}`, cache)
          return sessions.save(session)
        }
        if (!await sessions.exists(originalName)) throw new Error(`SSO session not found: ${originalName}`)
        if (await sessions.exists(session.name)) throw new Error("A session with this name already exists")
        await sessions.save(session)
        const { cache } = await accountCache(originalName)
        if (cache) await storage.write(`accounts/${sessionStorageKey(session.name)}`, cache)
        for (const key of ["last-accounts", "last-profiles", "profile-names", "preferred-roles", "preferred-regions", "account-layout"]) {
          const values = await storage.read<Record<string, unknown>>(`preference/${key}`)
          if (!values || !Object.hasOwn(values, originalName)) continue
          const updated = { ...values, [session.name]: values[originalName] }
          delete updated[originalName]
          await storage.write(`preference/${key}`, updated)
        }
        for (const key of ["last-session", "last-selected"]) {
          const value = await storage.read<LastSelected>(`preference/${key}`)
          if (value?.session === originalName) await storage.write(`preference/${key}`, { ...value, session: session.name })
        }
        await withCredentialState(async () => {
          const active = await storage.read<ActiveCredential[]>("credentials/active")
          if (active) await storage.write("credentials/active", active.map((value) => value.sessionName === originalName ? { ...value, sessionName: session.name } : value))
          const previous = await storage.read<LastSetCredential>("credentials/last-set")
          if (previous?.sessionName === originalName) await storage.write("credentials/last-set", { ...previous, sessionName: session.name })
          await sessions.remove(originalName)
        })
        await storage.remove(`accounts/${sessionStorageKey(originalName)}`)
      },
      remove: (name: string) => sessions.remove(name),
      exists: (name: string) => sessions.exists(name),
      count: () => sessions.count(),
    },

    sso: {
      startLogin: (session: SSOSession) => clientForRegion(session.ssoRegion).startSSOLogin(session.startUrl),
      pollForToken: (session: SSOSession, loginInfo: SSOLoginInfo) => clientForRegion(session.ssoRegion).pollForToken(loginInfo),
      listAccounts: (session: SSOSession, token: string) => clientForRegion(session.ssoRegion).listAccounts(token),
      listRoles: (session: SSOSession, token: string, accountId: string, signal?: AbortSignal) =>
        clientForRegion(session.ssoRegion).listAccountRoles(token, accountId, signal),
      getCredentials: getRoleCredentials,
      getDashboardUrl: (session: SSOSession) => clientForRegion(session.ssoRegion).getDashboardURL(session.startUrl),
      getAccountUrl: (session: SSOSession, accountId: string, _token: string, roleName: string) =>
        clientForRegion(session.ssoRegion).getAccountURL(accountId, session.startUrl, roleName),
    },

    tokens: {
      get: getToken,
      getWithExpired: async (startUrl: string): Promise<TokenCache | undefined> => {
        const hash = hashUrl(startUrl)
        const data = await storage.read<TokenCacheStored>(`token/${hash}`)
        if (!data) return undefined

        return {
          token: data.token,
          expiresAt: new Date(data.expiresAt),
          startUrl: data.startUrl,
          signInId: data.signInId,
        }
      },
      save: (startUrl: string, token: string, expiresAt: Date): Promise<void> =>
        withAccountState(() => storage.write<TokenCacheStored>(`token/${hashUrl(startUrl)}`, {
          token,
          expiresAt: expiresAt.toISOString(),
          startUrl,
          signInId: randomUUID(),
        })),
      remove: (startUrl: string): Promise<void> =>
        withAccountState(() => storage.remove(`token/${hashUrl(startUrl)}`)),
      isValid: (cache: TokenCache): boolean => {
        return cache.expiresAt > new Date()
      },
    },

    accounts: {
      get: (name: string) => withAccountState(async () => (await accountCache(name)).cache),
      save: async (name: string, cache: AccountCache): Promise<void> => {
        await updateAccountCache(name, () => cache)
      },
      update: updateAccountCache,
    },

    lastSelected: {
      get: async (): Promise<LastSelected> => {
        const data = await storage.read<LastSelected>("preference/last-selected")
        return data ?? {}
      },
      save: async (selected: Partial<LastSelected>): Promise<void> => {
        await storage.update<LastSelected>("preference/last-selected", (existing) => ({
          ...existing,
          ...selected,
        }))
      },
    },

    lastSession: {
      get: async (): Promise<string | undefined> => {
        const data = await storage.read<{ session: string }>("preference/last-session")
        return data?.session
      },
      save: async (sessionName: string): Promise<void> => {
        await storage.write("preference/last-session", { session: sessionName })
      },
    },

    lastAccountPerSession: {
      get: async (sessionName: string): Promise<string | undefined> => {
        const data = await storage.read<LastSelectedPerSession>("preference/last-accounts")
        return own(data, sessionName)
      },
      save: async (sessionName: string, accountId: string): Promise<void> => {
        await storage.update<LastSelectedPerSession>("preference/last-accounts", (draft) => {
          return { ...draft, [sessionName]: accountId }
        })
      },
      getAll: async (): Promise<LastSelectedPerSession> => {
        const data = await storage.read<LastSelectedPerSession>("preference/last-accounts")
        return data ?? {}
      },
    },

    lastProfiles: {
      getAll: async (sessionName: string): Promise<Record<string, string>> => {
        const data = await storage.read<Record<string, Record<string, string>>>("preference/last-profiles")
        return own(data, sessionName) ?? {}
      },
    },

    profileNames: {
      getAll: profileNamesForSession,
      get: async (sessionName: string, accountName: string, roleName: string): Promise<string | undefined> => {
        return own(own(await profileNamesForSession(sessionName), accountName), roleName)
      },
      save: async (sessionName: string, accountName: string, roleName: string, profileName: string): Promise<void> => {
        await storage.update<SessionProfileNames>(
          "preference/profile-names",
          (draft) => {
            const accounts = own(draft, sessionName)
            return { ...draft, [sessionName]: { ...accounts, [accountName]: { ...own(accounts, accountName), [roleName]: profileName } } }
          }
        )
      },
      getForAccount: async (sessionName: string, accountName: string): Promise<Record<string, string>> => {
        return own(await profileNamesForSession(sessionName), accountName) ?? {}
      },
      remove: async (sessionName: string, accountName: string, roleName: string): Promise<void> => {
        await storage.update<SessionProfileNames>(
          "preference/profile-names",
          (draft) => {
            if (own(own(own(draft, sessionName), accountName), roleName)) {
              delete draft[sessionName][accountName][roleName]
              if (Object.keys(draft[sessionName][accountName]).length === 0) {
                delete draft[sessionName][accountName]
              }
              if (Object.keys(draft[sessionName]).length === 0) {
                delete draft[sessionName]
              }
            }
            return draft
          }
        )
      },
    },

    preferredRoles: {
      get: async (sessionName: string, accountId: string): Promise<string | undefined> => {
        const data = await storage.read<Record<string, Record<string, string>>>("preference/preferred-roles")
        return own(own(data, sessionName), accountId)
      },
      save: async (sessionName: string, accountId: string, roleName: string): Promise<void> => {
        await storage.update<Record<string, Record<string, string>>>("preference/preferred-roles", (draft) => {
          return { ...draft, [sessionName]: { ...own(draft, sessionName), [accountId]: roleName } }
        })
      },
      getAll: async (sessionName: string): Promise<Record<string, string>> => {
        const data = await storage.read<Record<string, Record<string, string>>>("preference/preferred-roles")
        return own(data, sessionName) ?? {}
      },
    },

    preferredRegions: {
      get: async (sessionName: string, accountId: string): Promise<string | undefined> => {
        const data = await storage.read<Record<string, Record<string, string>>>("preference/preferred-regions")
        return own(own(data, sessionName), accountId)
      },
      save: async (sessionName: string, accountId: string, region: string): Promise<void> => {
        await storage.update<Record<string, Record<string, string>>>("preference/preferred-regions", (draft) => {
          return { ...draft, [sessionName]: { ...own(draft, sessionName), [accountId]: region } }
        })
      },
      getAll: async (sessionName: string): Promise<Record<string, string>> => {
        const data = await storage.read<Record<string, Record<string, string>>>("preference/preferred-regions")
        return own(data, sessionName) ?? {}
      },
    },

    accountLayout: {
      get: async (sessionName: string): Promise<AccountLayout> => {
        const data = await storage.read<Record<string, Partial<AccountLayout>>>("preference/account-layout")
        return { pinned: [], groups: {}, collapsed: [], ...own(data, sessionName) }
      },
      update: async (sessionName: string, fn: (layout: AccountLayout) => AccountLayout): Promise<void> => {
        await updateAccountLayout(sessionName, fn)
      },
      updateAndGet: updateAccountLayout,
    },

    /** @internal Low-level primitive. Prefer `setCredential()` for most use cases. */
    credentials: {
      write: (profileName: string, creds: RoleCredentials, region?: string) => withCredentialState(async () => {
        await Credentials.write({
          awsDir: await getAwsDir(),
          profileName,
          credentials: creds,
          region,
        })
      }),
      removeProfile: (profileName: string) => withCredentialState(async () => {
        await Credentials.removeProfile({
          awsDir: await getAwsDir(),
          profileName,
        })
      }),
      listProfiles: async () => {
        return Credentials.listProfiles(await getAwsDir())
      },
    },

    /** @internal Low-level primitive. Prefer `setCredential()` / `clearCredential()` for most use cases. */
    activeCredentials: {
      list: async (): Promise<ActiveCredential[]> => {
        const data = await storage.read<ActiveCredential[]>("credentials/active")
        if (!data || !Array.isArray(data)) return []
        const now = new Date()
        return data.filter((c) => new Date(c.expiration) > now)
      },
      save: (credential: ActiveCredential) => withCredentialState(async () => {
        await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
          const list = Array.isArray(existing) ? existing : []
          const now = new Date()
          const filtered = list
            .filter((c) => new Date(c.expiration) > now)
            .filter((c) => !(c.accountId === credential.accountId && c.roleName === credential.roleName))
            .map((c) => (credential.isDefault ? { ...c, isDefault: false } : c))
            .filter((c) => c.isDefault || c.profileName !== "default")
          return [...filtered, credential]
        })
      }),
      getForAccount: async (accountId: string): Promise<ActiveCredential[]> => {
        const data = await storage.read<ActiveCredential[]>("credentials/active")
        if (!data || !Array.isArray(data)) return []
        const now = new Date()
        return data.filter((c) => c.accountId === accountId && new Date(c.expiration) > now)
      },
      cleanup: () => withCredentialState(async () => {
        await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
          if (!existing || !Array.isArray(existing)) return []
          const now = new Date()
          return existing.filter((c) => new Date(c.expiration) > now)
        })
      }),
      remove: (accountId: string, roleName: string) => withCredentialState(async () => {
        await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
          if (!existing || !Array.isArray(existing)) return []
          return existing.filter((c) => !(c.accountId === accountId && c.roleName === roleName))
        })
      }),
    },

    /** @internal Check named profile ownership before the workflow requests role credentials. */
    checkAccessSetProfiles(bindings: readonly ProfileBinding[]): Promise<string> {
      return withCredentialState(async () => {
        const directory = await getAwsDir()
        const active = await storage.readIfPresent<ActiveCredential[]>("credentials/active") ?? []
        await Credentials.checkNamedProfiles(directory, namedProfileTargets(bindings, active))
        return directory
      })
    },

    /** @internal Store an entire access set without updating the default profile or selection preferences. */
    writeAccessSetCredentials(
      directory: string,
      profiles: readonly AccessSetCredential[],
      validate: () => Promise<void>,
    ): Promise<ActiveCredential[]> {
      return withCredentialState(async () => {
        if (directory !== await getAwsDir()) throw new Error("AWS credentials directory changed during access set activation")
        await validate()
        const active = await storage.readIfPresent<ActiveCredential[]>("credentials/active") ?? []
        const targets = namedProfileTargets(profiles, active)
        const records = profiles.map((profile) => trackCredential(profile, profile.alias, false))
        if (records.some(({ expiration }) => Date.parse(expiration) <= Date.now())) {
          throw new Error("Role credentials expired during access set activation")
        }
        const updated = [...active.filter(({ profileName }) => !targets.has(profileName)), ...records]
        await Credentials.writeNamedProfiles(
          directory,
          profiles.map(({ alias, credentials, region }) => ({ profileName: alias, credentials, region })),
          targets,
          () => storage.writeAtomically("credentials/active", updated),
        )
        return records
      })
    },

    /** @internal Low-level primitive. Prefer `setCredential()` / `clearCredential()` for most use cases. */
    lastSetCredential: {
      get: async (): Promise<LastSetCredential | undefined> => {
        return storage.read<LastSetCredential>("credentials/last-set")
      },
      save: async (credential: LastSetCredential): Promise<void> => {
        await storage.write("credentials/last-set", credential)
      },
      clear: async (): Promise<void> => {
        await storage.remove("credentials/last-set")
      },
    },

    /**
     * High-level API: Set credentials with all tracking automatically handled.
     * Writes to ~/.aws/credentials, updates activeCredentials, lastSetCredential, and lastSelected.
     * If no profileName is provided, looks up the configured profile for this session/account/role.
     */
    setCredential: (options: SetCredentialOptions): Promise<SetCredentialResult> => withCredentialState(async () => {
      const {
        credentials,
        sessionName,
        accountId,
        accountName,
        roleName,
        region,
        profileName: customProfileName,
      } = options

      // Look up configured profile if none provided
      const configuredProfile = customProfileName === undefined
        ? await storage.read<Record<string, Record<string, Record<string, string>>>>("preference/profile-names")
            .then(data => own(own(own(data, sessionName), accountName), roleName))
        : undefined

      const profileName = customProfileName || configuredProfile || "default"
      const isDefault = !customProfileName && !configuredProfile

      // 1. Write to ~/.aws/credentials
      await Credentials.write({
        awsDir: await getAwsDir(),
        profileName,
        credentials,
        region,
      })

      // 2. Track active credential
      await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
        const list = Array.isArray(existing) ? existing : []
        const filtered = list
          .filter((c) => c.profileName !== profileName)
          .map((c) => (isDefault ? { ...c, isDefault: false } : c))
          .filter((c) => c.isDefault || c.profileName !== "default")
        return [
          ...filtered,
          trackCredential(options, profileName, isDefault),
        ]
      })

      // 3. Update last set credential (for whoami)
      await storage.write<LastSetCredential>("credentials/last-set", {
        profileName,
        accountId,
        accountName,
        roleName,
        sessionName,
        region,
        setAt: new Date().toISOString(),
      })

      await storage.update<Record<string, Record<string, string>>>("preference/last-profiles", (draft) => {
        return { ...draft, [sessionName]: { ...own(draft, sessionName), [accountId]: profileName } }
      })

      // 4. Update last selected (for UI defaults)
      await storage.update<LastSelected>("preference/last-selected", (existing) => ({
        ...existing,
        session: sessionName,
        account: accountName,
        role: roleName,
      }))

      return {
        profileName,
        expiration: credentials.expiration,
        isDefault,
      }
    }),

    /**
     * High-level API: Clear a specific credential.
     * Removes from activeCredentials and clears lastSetCredential if it matches.
     */
    clearCredential: (accountId: string, roleName: string, removeProfile?: string): Promise<void> => withCredentialState(async () => {
      const matches = (credential: ActiveCredential | LastSetCredential) =>
        credential.accountId === accountId && credential.roleName === roleName
        && (!removeProfile || credential.profileName === removeProfile)
      // 1. Remove from active credentials tracking
      await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
        if (!existing || !Array.isArray(existing)) return []
        if (removeProfile && existing.some((credential) => credential.profileName === removeProfile && !matches(credential))) {
          throw new Error(`AWS credentials profile ${removeProfile} is tracked for a different account or role`)
        }
        return existing.filter((c) => !matches(c))
      })

      // 2. Clear lastSetCredential if it matches
      const lastSet = await storage.read<LastSetCredential>("credentials/last-set")
      if (lastSet && matches(lastSet)) {
        await storage.remove("credentials/last-set")
      }

      // 3. Optionally remove from ~/.aws/credentials
      if (removeProfile) {
        await Credentials.removeProfile({ awsDir: await getAwsDir(), profileName: removeProfile })
      }
    }),

    /**
     * High-level API: Clear all credentials for a session.
     * Removes all matching credentials and clears lastSetCredential if it matches.
     */
    clearSessionCredentials: (sessionName: string, removeProfiles?: boolean): Promise<void> => withCredentialState(async () => {
      const active = await storage.read<ActiveCredential[]>("credentials/active")
      const sessionCreds = (active || []).filter((c) => c.sessionName === sessionName)

      // 1. Remove profiles from ~/.aws/credentials if requested
      if (removeProfiles && sessionCreds.length > 0) {
        await Credentials.removeProfiles({
          awsDir: await getAwsDir(),
          profileNames: sessionCreds.map((cred) => cred.profileName),
        })
      }

      // 2. Remove from active credentials tracking
      await storage.update<ActiveCredential[]>("credentials/active", (existing) => {
        if (!existing || !Array.isArray(existing)) return []
        return existing.filter((c) => c.sessionName !== sessionName)
      })

      // 3. Clear lastSetCredential if it matches
      const lastSet = await storage.read<LastSetCredential>("credentials/last-set")
      if (lastSet && lastSet.sessionName === sessionName) {
        await storage.remove("credentials/last-set")
      }
    }),

    /**
     * High-level API: Clear all credentials.
     * Removes all tracked credentials and clears lastSetCredential.
     */
    clearAllCredentials: (removeProfiles?: boolean): Promise<void> => withCredentialState(async () => {
      // 1. Remove profiles from ~/.aws/credentials if requested
      if (removeProfiles) {
        const active = await storage.read<ActiveCredential[]>("credentials/active")
        if (active?.length) {
          await Credentials.removeProfiles({
            awsDir: await getAwsDir(),
            profileNames: active.map((cred) => cred.profileName),
          })
        }
      }

      // 2. Clear active credentials tracking
      await storage.write<ActiveCredential[]>("credentials/active", [])

      // 3. Clear lastSetCredential
      await storage.remove("credentials/last-set")
    }),
  }
}

export type Awsesh = ReturnType<typeof createAwsesh>
