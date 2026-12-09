import { loadNativeFunction, parseNativeJson } from "./native-addon.js"
import { callWithCallback } from "./native-callback.js"
import { ssoEndpoints } from "./native-sso.js"
import type { Awsesh } from "./index.js"
import type { Account, AccountCache, AccountLayout, ActiveCredential, AwseshOptions, LastSelected, SSOSession } from "./types.js"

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

const workflowOptions = new WeakMap<Awsesh, AwseshOptions>()

export function registerWorkflowOptions(awsesh: Awsesh, options: AwseshOptions): void {
  workflowOptions.set(awsesh, options)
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

/** Presentation-independent operations for interactive clients. Never returns credentials or tokens. */
export function createWorkflow(awsesh: Awsesh) {
  const options = workflowOptions.get(awsesh)
  if (!options) throw new TypeError("createWorkflow requires an instance from createAwsesh")
  const create = loadNativeFunction("createNativeWorkflow", "workflow")
  const native = create(options.configDir, options.dataDir, options.awsDir, JSON.stringify(ssoEndpoints()))
  if (typeof native !== "object" || native === null || !("run" in native) || typeof native.run !== "function"
    || !("roleRequest" in native) || typeof native.roleRequest !== "function") {
    throw new Error("Invalid native workflow")
  }
  const run = native.run.bind(native)
  const roleRequest = native.roleRequest.bind(native)
  const resolveDirectory = options.resolveAwsDir

  function call<T>(operation: string, args: object = {}, usesAwsDirectory = false): Promise<T> {
    return callWithCallback((callback) => run(operation, JSON.stringify(args), callback), "workflow",
      usesAwsDirectory ? resolveDirectory : undefined)
  }

  async function snapshotOperation(operation: string, args: object = {}, usesAwsDirectory = false) {
    return snapshotFields(await call<WorkflowSnapshot>(operation, args, usesAwsDirectory))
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
    try {
      return parseNativeJson(await request.run(JSON.stringify(session), accountId), "roles")
    } catch (error) {
      signal?.throwIfAborted()
      throw error
    } finally {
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
    saveSession: (value: SSOSession, creating?: boolean, originalName?: string) =>
      snapshotOperation("saveSession", { ...value, creating, originalName }),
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
    assumeRole: (name: string, accountId: string, role: string) => snapshotOperation("assumeRole", { name, accountId, role }, true),
    renewCredential: (name: string, accountId: string, role: string, profileName: string) =>
      snapshotOperation("renewCredential", { name, accountId, role, profile: profileName }, true),
    assumeAccessSet: (name: string) => call<ActiveCredential[]>("assumeAccessSet", { name, returnProfiles: true }, true),
    consoleUrl: (name: string, accountId?: string, role?: string) => call<string>("consoleUrl", { name, accountId, role }),
    clearCredential: (accountId: string, role: string, profile: string, name?: string) =>
      snapshotOperation("clearCredential", { name, accountId, role, profile }, true),
    clearAllCredentials: (name?: string) => snapshotOperation("clearAllCredentials", { name }, true),
    signOut: (name: string) => snapshotOperation("signOut", { name }, true),
  }
}
