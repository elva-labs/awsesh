import { homedir } from "node:os"
import path from "node:path"
import { createAwsesh, createWorkflow, type ProfileBinding } from "@awsesh/core"

export const configDir = path.join(process.env.XDG_CONFIG_HOME || path.join(homedir(), ".config"), "awsesh")
export const dataDir = path.join(process.env.XDG_DATA_HOME || path.join(homedir(), ".local", "share"), "awsesh")

export const awsesh = createAwsesh({
  configDir,
  dataDir,
  awsDir: path.join(homedir(), ".aws"),
})
const workflow = createWorkflow(awsesh)

function string(value: unknown): string {
  if (typeof value !== "string") throw new Error("Expected a string argument")
  return value
}

function optional(value: unknown): string | undefined {
  return value === undefined || value === null ? undefined : string(value)
}

function profiles(value: unknown): ProfileBinding[] {
  if (!Array.isArray(value)) throw new Error("Expected a list of profiles")
  return value.map((item: unknown) => {
    if (typeof item !== "object" || item === null) throw new Error("Expected a profile")
    return {
      alias: string("alias" in item ? item.alias : undefined),
      sessionName: string("sessionName" in item ? item.sessionName : undefined),
      accountId: string("accountId" in item ? item.accountId : undefined),
      roleName: string("roleName" in item ? item.roleName : undefined),
    }
  })
}

async function updateAccessSet(name: string, args: Record<string, unknown>, remove: boolean) {
  const { profileGroups } = awsesh
  const original = optional(args.originalName)
  if (original !== undefined) {
    const current = await profileGroups.get(original)
    if (!current || JSON.stringify(current.profiles) !== JSON.stringify(profiles(args.originalProfiles))) {
      throw new Error(`Access set ${original} changed in another client. Cancel and refresh before trying again.`)
    }
  }
  if (remove) {
    if (original !== name) throw new Error("Expected the original access set name")
    await profileGroups.remove(name)
    return null
  }
  if (original !== name && await profileGroups.get(name)) throw new Error(`An access set named ${name} already exists`)
  const members = profiles(args.profiles)
  await profileGroups.save(name, members)
  if (original !== undefined && original !== name) {
    try {
      await profileGroups.remove(original)
    } catch (error) {
      try {
        await profileGroups.remove(name)
      } catch {
        throw new Error(`Could not complete rename. Both ${original} and ${name} may exist; refresh the list.`)
      }
      throw error
    }
  }
  return { name, profiles: members }
}

export async function dispatchWorkflow(operation: string, args: Record<string, unknown>) {
  const name = optional(args.name)
  const account = optional(args.accountId)
  const role = optional(args.role)
  switch (operation) {
    case "snapshot": return workflow.snapshot(name)
    case "listAccessSets": return awsesh.profileGroups.list()
    case "saveAccessSet": return updateAccessSet(string(name), args, false)
    case "removeAccessSet": return updateAccessSet(string(name), args, true)
    case "prepareAccessSetShell": {
      await resolveAccessSet(string(name))
      return null
    }
    case "accessSetAccounts": {
      const sessionName = string(name)
      if (args.refresh === true) await workflow.refreshAccounts(sessionName)
      return (await workflow.snapshot(sessionName)).accounts
    }
    case "accessSetRoles": return (await workflow.loadRoles(string(name), string(account), args.refresh === true)).accounts
    case "selectSession": return args.cachedOnly === true
      ? workflow.selectCachedSession(string(name))
      : workflow.selectSession(string(name), args.refresh === true)
    case "revalidateAccounts": return workflow.refreshAccounts(string(name)).then(() => null)
    case "saveSession": {
      if (!("startUrl" in args) || !("ssoRegion" in args) || !("defaultRegion" in args)) throw new Error("Incomplete SSO session")
      return workflow.saveSession({ name: string(name), startUrl: string(args.startUrl), ssoRegion: string(args.ssoRegion), defaultRegion: string(args.defaultRegion) }, args.creating === true, optional(args.originalName))
    }
    case "removeSession": return workflow.removeSession(string(name))
    case "startLogin": return workflow.startLogin(string(name))
    case "pollLogin": return workflow.pollLogin(string(name))
    case "cancelLogin": return workflow.cancelLogin(string(name))
    case "loadRoles": return workflow.loadRoles(string(name), string(account), args.refresh === true)
    case "preferRole": return workflow.preferRole(string(name), string(account), string(role))
    case "setRegion": return workflow.setRegion(string(name), string(account), "region" in args ? string(args.region) : "")
    case "setProfile": return workflow.setProfile(string(name), string(account), string(role), "profile" in args ? string(args.profile) : "")
    case "pinAccount": return workflow.pinAccount(string(name), string(account), args.pinned === true)
    case "setAccountGroup": return workflow.setAccountGroup(string(name), string(account), "group" in args ? string(args.group) : "")
    case "renameAccountGroup": return workflow.renameAccountGroup(string(name), string(args.group), string(args.renamed))
    case "removeAccountGroup": return workflow.removeAccountGroup(string(name), string(args.group))
    case "collapseAccountGroup": return workflow.collapseAccountGroup(string(name), string(args.group), args.collapsed === true)
    case "assumeRole": return workflow.assumeRole(string(name), string(account), string(role))
    case "consoleUrl": return workflow.consoleUrl(string(name), account, role)
    case "clearCredential": return workflow.clearCredential(string(account), string(role), "profile" in args ? string(args.profile) : "", name)
    case "clearAllCredentials": return workflow.clearAllCredentials(name)
    case "signOut": return workflow.signOut(string(name))
    default: throw new Error("Unknown SDK operation")
  }
}

export async function resolveAccessSet(name: string) {
  const set = await awsesh.profileGroups.get(name)
  if (!set) throw new Error(`Access set not found: ${name}`)
  await awsesh.profileSets.resolve(set.profiles)
  return set
}
