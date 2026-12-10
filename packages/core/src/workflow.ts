import { loadNativeFunction, parseNativeJson } from "./native-addon.js"
import type { Awsesh } from "./index.js"
import type { Account, AccountCache, AccountLayout, ActiveCredential, LastSelected, ProfileBinding, SSOLoginInfo, SSOSession } from "./types.js"

interface WorkflowAccount extends Account {
  preferredRole: string | undefined
  region: string | undefined
  profiles: Record<string, string>
  lastProfile: string | undefined
  pinned: boolean
  group: string | undefined
}

interface AccountView {
  cached: boolean
  accounts: WorkflowAccount[]
  collapsedGroups: string[]
  lastAccount: string | undefined
}

interface WorkflowSnapshot {
  accountViews?: Record<string, AccountView>
  sessions: (SSOSession & { authenticated: boolean })[]
  session: string | undefined
  accounts: WorkflowAccount[]
  accountsCached: boolean
  collapsedGroups: string[]
  credentials: ActiveCredential[]
  lastSelected: LastSelected
  lastAccount: string | undefined
  lastSession: string | undefined
}

function snapshotFields(snapshot: WorkflowSnapshot): WorkflowSnapshot {
  function accountFields(account: WorkflowAccount): WorkflowAccount {
    const { preferredRole, region, lastProfile, group } = account
    return { ...account, preferredRole, region, lastProfile, group }
  }
  const { session, accounts, lastAccount, lastSession, accountViews } = snapshot
  return {
    ...snapshot, session, accounts: accounts.map(accountFields), lastAccount, lastSession,
    ...(accountViews && { accountViews: Object.fromEntries(Object.entries(accountViews).map(([name, view]) => [
      name, { ...view, accounts: view.accounts.map(accountFields), lastAccount: view.lastAccount },
    ])) }),
  }
}

type NativeResult<T> = { result: T } | {
  error: { name: string | null; message: string; callbackId: number | null; wrapped: boolean }
}

let callbackSequence = 0

interface CallbackState {
  causes: Map<number, unknown>
  pending: number
}

function workflowBackend(awsesh: Awsesh, state: CallbackState, signal?: AbortSignal) {
  state.pending++
  let closed = false
  const { causes } = state
  function apply<T>(operation: string, args: unknown[]): T {
    const call = loadNativeFunction("applyWorkflowUpdate", "workflow")
    return unwrap(parseNativeJson<NativeResult<T>>(call(operation, JSON.stringify(args)), "workflow"))
  }
  async function verify(name: string, scope: string, operation: string): Promise<void> {
    const session = await awsesh.sessions.get(name)
    const token = session && await awsesh.tokens.get(session.startUrl)
    apply("scope", [session, token, scope, operation])
  }
  function unwrap<T>(envelope: NativeResult<T>): T {
    if ("result" in envelope) return envelope.result
    const { name, message, callbackId, wrapped } = envelope.error
    if (callbackId !== null && causes.has(callbackId)) {
      const cause = causes.get(callbackId)
      if (!wrapped) throw cause
      throw new Error(message, { cause })
    }
    const error = new Error(message)
    if (name && !wrapped) error.name = name
    throw error
  }
  async function invoke(operation: string, payload: string) {
    const args = JSON.parse(payload)
    switch (operation) {
      case "listAccounts": return awsesh.sso.listAccounts(args[0], args[1])
      case "listRoles": return awsesh.sso.listRoles(args[0], args[1], args[2], signal)
      case "getCredentials": return awsesh.sso.getCredentials(args[0], args[1], args[2], args[3])
      case "startLogin": return awsesh.sso.startLogin(args[0])
      case "pollForToken": {
        const info: Omit<SSOLoginInfo, "expiresAt"> & { expiresAt: string } = args[1]
        return awsesh.sso.pollForToken(args[0], { ...info, expiresAt: new Date(info.expiresAt) })
      }
      case "getDashboardUrl": return awsesh.sso.getDashboardUrl(args[0])
      case "getAccountUrl": return awsesh.sso.getAccountUrl(args[0], args[1], args[2], args[3])
      case "sessions.list": return awsesh.sessions.list()
      case "sessions.get": return awsesh.sessions.get(args[0])
      case "sessions.exists": return awsesh.sessions.exists(args[0])
      case "sessions.save": return awsesh.sessions.save(args[0], args[1] ?? undefined)
      case "sessions.remove": return awsesh.sessions.remove(args[0])
      case "tokens.get": return awsesh.tokens.get(args[0])
      case "tokens.save": return awsesh.tokens.save(args[0], args[1], new Date(args[2]))
      case "tokens.remove": return awsesh.tokens.remove(args[0])
      case "accounts.get": return awsesh.accounts.get(args[0])
      case "accounts.update": return awsesh.accounts.update(args[0], async (cache) => {
        await verify(args[0], args[1], "refresh")
        signal?.throwIfAborted()
        return apply<AccountCache>("accounts", [cache, args[1], args[2]])
      })
      case "accountLayout.get": return awsesh.accountLayout.get(args[0])
      case "accountLayout.updateAndGet": return awsesh.accountLayout.updateAndGet(args[0], (layout) =>
        apply<AccountLayout>("layout", [layout, args[1]]))
      case "lastSession.get": return awsesh.lastSession.get()
      case "lastSession.save": return awsesh.lastSession.save(args[0])
      case "lastSelected.get": return awsesh.lastSelected.get()
      case "lastProfiles.getAll": return awsesh.lastProfiles.getAll(args[0])
      case "lastAccountPerSession.get": return awsesh.lastAccountPerSession.get(args[0])
      case "profileNames.getAll": return awsesh.profileNames.getAll(args[0])
      case "profileNames.change": return args[3] === null
        ? awsesh.profileNames.remove(args[0], args[1], args[2])
        : awsesh.profileNames.save(args[0], args[1], args[2], args[3])
      case "preferredRoles.getAll": return awsesh.preferredRoles.getAll(args[0])
      case "preferredRoles.save": return awsesh.preferredRoles.save(args[0], args[1], args[2])
      case "preferredRegions.get": return awsesh.preferredRegions.get(args[0], args[1])
      case "preferredRegions.getAll": return awsesh.preferredRegions.getAll(args[0])
      case "preferredRegions.save": return awsesh.preferredRegions.save(args[0], args[1], args[2])
      case "activeCredentials.list": return awsesh.activeCredentials.list()
      case "currentSelection.get": return awsesh.currentSelection.get()
      case "clearCredential": return awsesh.clearCredential(args[0], args[1], args[2])
      case "clearSessionCredentials": return awsesh.clearSessionCredentials(args[0], args[1])
      case "clearAllCredentials": return awsesh.clearAllCredentials(args[0])
      case "profileGroups.get": return awsesh.profileGroups.get(args[0])
      case "checkAccessSetProfiles": return awsesh.checkAccessSetProfiles(args[0])
      case "setCredential": {
        const { credentials } = args[0]
        return awsesh.setCredential({ ...args[0], credentials: { ...credentials, expiration: new Date(credentials.expiration) } }, {
          validate: () => verify(args[1], args[2], "role assumption"), rememberAccount: args[3] ?? true,
        })
      }
      case "renewTrackedCredential": return awsesh.renewTrackedCredential(args[0],
        () => awsesh.sso.getCredentials(args[1], args[2], args[0].accountId, args[0].roleName),
        () => verify(args[0].sessionName, args[3], "credential renewal"))
      case "writeAccessSetCredentials": {
        const profiles: Parameters<Awsesh["writeAccessSetCredentials"]>[2] = args[2]
        const guards: [ProfileBinding, string][] = args[3]
        return awsesh.writeAccessSetCredentials(args[0], args[1], profiles.map((profile) => ({
          ...profile, credentials: { ...profile.credentials, expiration: new Date(profile.credentials.expiration) },
        })), async () => {
          apply("profileGroup", [args[0], guards.map(([profile]) => profile), await awsesh.profileGroups.get(args[0])])
          await Promise.all(guards.map(([profile, scope]) => verify(profile.sessionName, scope, "access set activation")))
        })
      }
      default: throw new Error(`Unknown workflow callback: ${operation}`)
    }
  }
  return {
    async callback([operation, payload]: [string, string]): Promise<string> {
      try {
        return JSON.stringify({ result: (await invoke(operation, payload)) ?? null })
      } catch (error) {
        const id = ++callbackSequence
        if (!closed) causes.set(id, error)
        const { name, message } = error instanceof Error ? error : { name: "Error", message: String(error) }
        return JSON.stringify({ error: { id, name, message } })
      }
    },
    unwrap,
    close() {
      closed = true
      if (--state.pending === 0) causes.clear()
    },
  }
}

/** Presentation-independent operations for interactive clients. Never returns credentials or tokens. */
export function createWorkflow(awsesh: Awsesh) {
  const create = loadNativeFunction("createNativeWorkflow", "workflow")
  const native = create()
  if (typeof native !== "object" || native === null || !("run" in native) || typeof native.run !== "function"
    || !("roleRequest" in native) || typeof native.roleRequest !== "function") {
    throw new Error("Invalid native workflow")
  }
  const run = native.run.bind(native)
  const roleRequest = native.roleRequest.bind(native)
  const callbacks: CallbackState = { causes: new Map(), pending: 0 }

  async function call<T>(operation: string, args: object = {}): Promise<T> {
    const backend = workflowBackend(awsesh, callbacks)
    try {
      return backend.unwrap(parseNativeJson<NativeResult<T>>(
        await run(operation, JSON.stringify(args), backend.callback), "workflow",
      ))
    } finally {
      backend.close()
    }
  }

  async function snapshotOperation(operation: string, args: object = {}) {
    return snapshotFields(await call<WorkflowSnapshot>(operation, args))
  }

  async function fetchRoles(session: SSOSession, accountId: string, signal?: AbortSignal): Promise<string[]> {
    signal?.throwIfAborted()
    const request: unknown = roleRequest()
    if (typeof request !== "object" || request === null || !("run" in request) || typeof request.run !== "function"
      || !("cancel" in request) || typeof request.cancel !== "function") {
      throw new Error("Invalid native role request")
    }
    const cancel = request.cancel.bind(request)
    signal?.addEventListener("abort", cancel, { once: true })
    const backend = workflowBackend(awsesh, callbacks, signal)
    try {
      return backend.unwrap(parseNativeJson<NativeResult<string[]>>(
        await request.run(JSON.stringify(session), accountId, backend.callback), "roles",
      ))
    } catch (error) {
      signal?.throwIfAborted()
      throw error
    } finally {
      backend.close()
      signal?.removeEventListener("abort", cancel)
    }
  }

  return {
    snapshot: (name?: string, includeCachedSessions?: boolean) => snapshotOperation("snapshot", { name, includeCachedSessions }),
    layout: {
      pinAccount: (name: string, accountId: string, pinned: boolean) => call<AccountLayout>("layout.pinAccount", { name, accountId, pinned }),
      setAccountGroup: (name: string, accountId: string, group: string) => call<AccountLayout>("layout.setAccountGroup", { name, accountId, group }),
      renameAccountGroup: (name: string, group: string, renamed: string) => call<AccountLayout>("layout.renameAccountGroup", { name, group, renamed }),
      removeAccountGroup: (name: string, group: string) => call<AccountLayout>("layout.removeAccountGroup", { name, group }),
      collapseAccountGroup: (name: string, group: string, collapsed: boolean) => call<AccountLayout>("layout.collapseAccountGroup", { name, group, collapsed }),
    },
    refreshAccounts: (name: string) => call<AccountCache>("refreshAccounts", { name }),
    cachedAccounts: async (value: SSOSession) => (await call<AccountCache | null>("cachedAccounts", value)) ?? undefined,
    fetchRoles,
    selectCachedSession: (name: string) => snapshotOperation("selectSession", { name, cachedOnly: true }),
    selectSession: (name: string, refresh?: boolean) => snapshotOperation("selectSession", { name, refresh }),
    async saveSession(value: SSOSession, creating?: boolean, originalName?: string) {
      new URL(value.startUrl)
      return snapshotOperation("saveSession", { ...value, creating, originalName })
    },
    removeSession: (name: string) => snapshotOperation("removeSession", { name }),
    startLogin: (name: string) => call<{ url: string; code: string }>("startLogin", { name }),
    pollLogin: (name: string) => call<{ complete: boolean }>("pollLogin", { name }),
    async cancelLogin(name: string): Promise<void> { await call("cancelLogin", { name }) },
    loadRoles: (name: string, accountId: string, refresh?: boolean) => snapshotOperation("loadRoles", { name, accountId, refresh }),
    preferRole: (name: string, accountId: string, role: string) => snapshotOperation("preferRole", { name, accountId, role }),
    setRegion: (name: string, accountId: string, region: string) => snapshotOperation("setRegion", { name, accountId, region }),
    setProfile: (name: string, accountId: string, role: string, profile: string) => snapshotOperation("setProfile", { name, accountId, role, profile }),
    pinAccount: (name: string, accountId: string, pinned: boolean) => snapshotOperation("pinAccount", { name, accountId, pinned }),
    setAccountGroup: (name: string, accountId: string, group: string) => snapshotOperation("setAccountGroup", { name, accountId, group }),
    renameAccountGroup: (name: string, group: string, renamed: string) => snapshotOperation("renameAccountGroup", { name, group, renamed }),
    removeAccountGroup: (name: string, group: string) => snapshotOperation("removeAccountGroup", { name, group }),
    collapseAccountGroup: (name: string, group: string, collapsed: boolean) => snapshotOperation("collapseAccountGroup", { name, group, collapsed }),
    assumeRole: (name: string, accountId: string, role: string) => snapshotOperation("assumeRole", { name, accountId, role }),
    renewCredential: (name: string, accountId: string, role: string, profileName: string) =>
      snapshotOperation("renewCredential", { name, accountId, role, profile: profileName }),
    assumeAccessSet: (name: string) => call<ActiveCredential[]>("assumeAccessSet", { name, returnProfiles: true }),
    consoleUrl: (name: string, accountId?: string, role?: string) => call<string>("consoleUrl", { name, accountId, role }),
    clearCredential: (accountId: string, role: string, profile: string, name?: string) =>
      snapshotOperation("clearCredential", { name, accountId, role, profile }),
    clearAllCredentials: (name?: string) => snapshotOperation("clearAllCredentials", { name }),
    signOut: (name: string) => snapshotOperation("signOut", { name }),
  }
}
