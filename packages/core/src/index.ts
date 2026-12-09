export * from "./types.js"
export { AWSClient } from "./client.js"
export { Credentials } from "./credentials.js"
export { Sessions } from "./sessions.js"
export { Storage } from "./storage.js"
export { createWorkflow } from "./workflow.js"
export { readNativeSnapshot, type NativeSnapshot } from "./native-snapshot.js"

import { createHash, randomUUID } from "node:crypto"
import path from "node:path"
import { AWSClient } from "./client.js"
import { Credentials } from "./credentials.js"
import { Sessions } from "./sessions.js"
import { legacySessionKey, readJsonFile, sessionStorageKey } from "./filesystem.js"
import { createWorkspaceStorage } from "./native-storage.js"
import { createProfileSets, readProfileBindings, validateUniqueProfileAccounts } from "./profile-sets.js"
import { createProfileGroups } from "./profile-groups.js"
import {
  activateCredentials,
  createCredentialState,
  currentCredentialSelection,
  isActive,
  listActiveCredentials,
  renameCredentialSession,
  selectSingle,
  type CredentialActivation,
  type CredentialState,
} from "./credential-state.js"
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
} from "./types.js"

interface TokenCacheStored {
  token: string
  expiresAt: string
  startUrl: string
  signInId?: string
}

type AccountProfileNames = Record<string, Record<string, string>>
type SessionProfileNames = Record<string, AccountProfileNames>
type AccessSetCredential = ProfileBinding & Pick<SetCredentialOptions, "credentials" | "accountName" | "region">
type CredentialIdentity = Pick<ActiveCredential, "profileName" | "sessionName" | "accountId" | "roleName">
interface SingleCredentialActivation {
  validate: () => Promise<void>
  rememberAccount: boolean
}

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

  const storage = createWorkspaceStorage(configDir, dataDir)
  const credentialState = createCredentialState(storage)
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

  async function writeTrackedCredentials({
    directory, profiles, state, selection, commit = credentialState.write, targets,
  }: {
    directory: string
    profiles: readonly { record: ActiveCredential; credentials: RoleCredentials }[]
    state: CredentialState
    selection: CredentialActivation
    commit?: (state: CredentialState) => Promise<void>
    targets?: ReadonlyMap<string, boolean>
  }): Promise<ActiveCredential[]> {
    const records = profiles.map(({ record }) => record)
    const now = Date.now()
    if (records.some((record) => !isActive(record, now))) {
      throw new Error("Role credentials expired during activation")
    }
    const updated = activateCredentials(state, records, selection)
    await Credentials.writeProfiles(directory, profiles.map(({ record, credentials }) => ({
      profileName: record.profileName, region: record.region, credentials,
    })), () => commit(updated), targets)
    return records
  }

  async function clearTrackedCredentials(
    matches: (credential: ActiveCredential) => boolean,
    profilesToRemove: (matching: ActiveCredential[], active: readonly ActiveCredential[]) => string[],
    clearSelection = false,
  ): Promise<void> {
    const state = await credentialState.read()
    const profileNames = profilesToRemove(state.active.filter(matches), state.active)
    const updated = {
      active: state.active.filter((profile) => !matches(profile)),
      selection: clearSelection ? null : state.selection,
    }
    const commit = () => credentialState.write(updated)
    if (profileNames.length) {
      await Credentials.removeProfiles({ awsDir: await getAwsDir(), profileNames }, commit)
    } else {
      await commit()
    }
  }

  async function commitSingleCredential(
    state: CredentialState,
    { sessionName, accountId, profileName, accountName, roleName }: LastSetCredential,
    rememberAccount: boolean,
  ): Promise<void> {
    const profilesKey = "preference/last-profiles"
    const selectedKey = "preference/last-selected"
    const profiles = await storage.read<Record<string, Record<string, string>>>(profilesKey)
    const selected = await storage.read<LastSelected>(selectedKey)
    const restore: (() => Promise<void>)[] = []

    async function writePreference<T>(key: string, previous: T | undefined, updated: T) {
      await storage.writeAtomically(key, updated)
      restore.unshift(() => previous === undefined ? storage.remove(key) : storage.writeAtomically(key, previous))
    }

    try {
      await writePreference(profilesKey, profiles, {
        ...profiles, [sessionName]: { ...own(profiles, sessionName), [accountId]: profileName },
      })
      await writePreference(selectedKey, selected, { ...selected, session: sessionName, account: accountName, role: roleName })
      if (rememberAccount) {
        const accountsKey = "preference/last-accounts"
        const accounts = await storage.read<LastSelectedPerSession>(accountsKey)
        await writePreference(accountsKey, accounts, { ...accounts, [sessionName]: accountId })
      }
      await credentialState.write(state)
    } catch (error) {
      const errors = [error]
      for (const undo of restore) {
        try {
          await undo()
        } catch (rollbackError) {
          errors.push(rollbackError)
        }
      }
      if (errors.length > 1) throw new AggregateError(errors, "Could not commit credential tracking or restore selection preferences")
      throw error
    }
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
        return withCredentialState(async () => {
          if (!await sessions.exists(originalName)) throw new Error(`SSO session not found: ${originalName}`)
          if (await sessions.exists(session.name)) throw new Error("A session with this name already exists")
          const state = await credentialState.read()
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
          await credentialState.write(renameCredentialSession(state, originalName, session.name))
          await sessions.remove(originalName)
          await storage.remove(`accounts/${sessionStorageKey(originalName)}`)
        })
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
      save: (selected: Partial<LastSelected>): Promise<void> => withCredentialState(async () => {
        await storage.update<LastSelected>("preference/last-selected", (existing) => ({
          ...existing,
          ...selected,
        }))
      }),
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
      save: (sessionName: string, accountId: string): Promise<void> => withCredentialState(async () => {
        await storage.update<LastSelectedPerSession>("preference/last-accounts", (draft) => {
          return { ...draft, [sessionName]: accountId }
        })
      }),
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
        const state = await credentialState.read()
        const active = state.active.filter((profile) => profile.profileName !== profileName)
        await Credentials.writeProfiles(await getAwsDir(), [{ profileName, credentials: creds, region }], async () => {
          if (active.length !== state.active.length) await credentialState.write({ ...state, active })
        })
      }),
      removeProfile: (profileName: string) => withCredentialState(() =>
        clearTrackedCredentials((profile) => profile.profileName === profileName, () => [profileName])),
      listProfiles: async () => {
        return Credentials.listProfiles(await getAwsDir())
      },
    },

    /** @internal Low-level primitive. Prefer `setCredential()` / `clearCredential()` for most use cases. */
    activeCredentials: {
      list: async (): Promise<ActiveCredential[]> => listActiveCredentials(await credentialState.read()),
      save: (credential: ActiveCredential) => withCredentialState(async () => {
        const state = await credentialState.read()
        const now = Date.now()
        const active = state.active
          .filter((c) => c.profileName !== credential.profileName && isActive(c, now))
          .filter((c) => !(c.accountId === credential.accountId && c.roleName === credential.roleName))
          .map((c) => credential.isDefault ? { ...c, isDefault: false } : c)
          .filter((c) => c.isDefault || c.profileName !== "default")
        await credentialState.write({ ...state, active: [...active, credential] })
      }),
      getForAccount: async (accountId: string): Promise<ActiveCredential[]> =>
        listActiveCredentials(await credentialState.read()).filter((c) => c.accountId === accountId),
      cleanup: () => withCredentialState(() => {
        const now = Date.now()
        return clearTrackedCredentials((profile) => !isActive(profile, now), () => [])
      }),
      remove: (accountId: string, roleName: string) => withCredentialState(() =>
        clearTrackedCredentials((profile) => profile.accountId === accountId && profile.roleName === roleName, () => [])),
    },

    /** @internal Refresh a tracked profile without changing its activation or preferences. */
    async renewTrackedCredential(
      { profileName, sessionName, accountId, roleName }: CredentialIdentity,
      fetchCredentials: () => Promise<RoleCredentials>,
      validate: () => Promise<void>,
    ): Promise<void> {
      const matches = (credential: ActiveCredential) => credential.profileName === profileName
        && credential.sessionName === sessionName && credential.accountId === accountId && credential.roleName === roleName
      const directory = await getAwsDir()
      const previous = (await credentialState.read()).active.find(matches)
      if (!previous || !isActive(previous)) throw new Error("Active credential not found")

      const credentials = await fetchCredentials()
      const values = [credentials.accessKeyId, credentials.secretAccessKey, credentials.sessionToken]
      if (values.some((value) => !value || /[\r\n]/.test(value))) {
        throw new Error("SSO returned invalid credentials")
      }

      await withCredentialState(async () => {
        if (directory !== await getAwsDir()) throw new Error("AWS credentials directory changed during renewal")
        await validate()
        const state = await credentialState.read()
        const current = state.active.find(matches)
        if (!current || current.activationId !== previous.activationId || current.expiration !== previous.expiration
          || current.region !== previous.region || current.isDefault !== previous.isDefault) {
          throw new Error(`AWS credentials profile ${profileName} changed during renewal`)
        }
        if (!(credentials.expiration.getTime() > Date.now())) throw new Error("Role credentials expired during renewal")

        const renewed = { ...current, expiration: credentials.expiration.toISOString() }
        await Credentials.writeProfiles(directory, [{ profileName, credentials, region: current.region }], () =>
          credentialState.write({ ...state, active: state.active.map((profile) => profile === current ? renewed : profile) }))
      })
    },

    /** @internal Check named profile ownership before the workflow requests role credentials. */
    checkAccessSetProfiles(bindings: readonly ProfileBinding[]): Promise<string> {
      return withCredentialState(async () => {
        const directory = await getAwsDir()
        const { active } = await credentialState.read()
        await Credentials.checkNamedProfiles(directory, namedProfileTargets(bindings, active))
        return directory
      })
    },

    /** @internal Activate an entire access set without updating the default profile or single-role preferences. */
    writeAccessSetCredentials(
      name: string,
      directory: string,
      profiles: readonly AccessSetCredential[],
      validate: () => Promise<void>,
    ): Promise<ActiveCredential[]> {
      return withCredentialState(async () => {
        if (directory !== await getAwsDir()) throw new Error("AWS credentials directory changed during access set activation")
        await validate()
        const state = await credentialState.read()
        return writeTrackedCredentials({
          directory,
          profiles: profiles.map((profile) => ({ record: trackCredential(profile, profile.alias, false), credentials: profile.credentials })),
          state,
          selection: { kind: "access-set", name, setAt: new Date().toISOString() },
          targets: namedProfileTargets(profiles, state.active),
        })
      })
    },

    currentSelection: {
      get: async () => currentCredentialSelection(await credentialState.read()),
    },

    /** @internal Single-role compatibility view of the current selection. */
    lastSetCredential: {
      get: async (): Promise<LastSetCredential | undefined> => {
        const current = currentCredentialSelection(await credentialState.read())
        return current?.kind === "single" ? current.credential : undefined
      },
      save: (credential: LastSetCredential): Promise<void> => withCredentialState(async () => {
        const updated = selectSingle(await credentialState.read(), credential)
        if (updated) await credentialState.write(updated)
      }),
      clear: (): Promise<void> => withCredentialState(async () => {
        const state = await credentialState.read()
        if (state.selection?.kind === "single") await credentialState.write({ ...state, selection: null })
      }),
    },

    /**
     * High-level API: Set credentials with all tracking automatically handled.
     * Writes to ~/.aws/credentials and updates active credentials, current selection, and UI defaults.
     * If no profileName is provided, looks up the configured profile for this session/account/role.
     */
    setCredential: (options: SetCredentialOptions, activation?: SingleCredentialActivation): Promise<SetCredentialResult> => withCredentialState(async () => {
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

      const lastSet = {
        profileName,
        accountId,
        accountName,
        roleName,
        sessionName,
        region,
        setAt: new Date().toISOString(),
      }
      const directory = await getAwsDir()
      const state = await credentialState.read()
      await activation?.validate()
      await writeTrackedCredentials({
        directory,
        profiles: [{ record: trackCredential(options, profileName, isDefault), credentials }],
        state,
        selection: { kind: "single", credential: lastSet },
        commit: (updated) => commitSingleCredential(updated, lastSet, activation?.rememberAccount ?? false),
      })

      return {
        profileName,
        expiration: credentials.expiration,
        isDefault,
      }
    }),

    /**
     * High-level API: Clear a specific credential.
     * Removes matching credentials from tracking and from the current selection.
     */
    clearCredential: (accountId: string, roleName: string, removeProfile?: string): Promise<void> => withCredentialState(async () => {
      const matches = (credential: ActiveCredential) =>
        credential.accountId === accountId && credential.roleName === roleName
        && (!removeProfile || credential.profileName === removeProfile)
      await clearTrackedCredentials(matches, (_, active) => {
        if (!removeProfile) return []
        if (active.some((credential) => credential.profileName === removeProfile && !matches(credential))) {
          throw new Error(`AWS credentials profile ${removeProfile} is tracked for a different account or role`)
        }
        return [removeProfile]
      })
    }),

    /**
     * High-level API: Clear all credentials for a session.
     * Removes all matching credentials from tracking and from the current selection.
     */
    clearSessionCredentials: (sessionName: string, removeProfiles?: boolean): Promise<void> => withCredentialState(() =>
      clearTrackedCredentials((profile) => profile.sessionName === sessionName,
        (matching) => removeProfiles ? matching.map(({ profileName }) => profileName) : [])),

    /**
     * High-level API: Clear all credentials.
     * Removes all tracked credentials and clears the current selection.
     */
    clearAllCredentials: (removeProfiles?: boolean): Promise<void> => withCredentialState(() =>
      clearTrackedCredentials(() => true,
        (matching) => removeProfiles ? matching.map(({ profileName }) => profileName) : [], true)),
  }
}

export type Awsesh = ReturnType<typeof createAwsesh>
