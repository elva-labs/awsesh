import { createHash, randomUUID } from "node:crypto"
import fs from "node:fs/promises"
import path from "node:path"
import { isMissingFile, listJsonFiles, readJsonFile, replaceJsonFile } from "./filesystem"
import type { createProfileGroups } from "./profile-groups"
import { readProfileBindings, validateUniqueProfileAccounts, type createProfileSets, type ProfileEnvironmentOptions } from "./profile-sets"
import type { ProfileBinding, ProfileGroup, SSOSession, WorkspaceBinding, WorkspaceDescription, WorkspaceOrganization, WorkspaceProfile } from "./types"

const declaration = path.join(".sesh", "workspace.json")
const pendingShare = { kind: "share-pending" }
let workspaceChanges = Promise.resolve()

type WorkspaceDeclaration =
  | { version: 1; profiles: WorkspaceProfile[] }
  | { version: 2; name: string; profiles: WorkspaceProfile[]; organizations: Record<string, WorkspaceOrganization> }

type WorkspaceDefinition = Pick<WorkspaceDescription, "name" | "profiles" | "organizations">
  & ({ accessSet: ProfileGroup; definition?: never } | { accessSet?: never; definition: WorkspaceDeclaration })

type WorkspaceSource = Pick<WorkspaceBinding, "root" | "source">

function changeWorkspace<T>(operation: () => Promise<T>): Promise<T> {
  const result = workspaceChanges.then(operation)
  workspaceChanges = result.then(() => {}, () => {})
  return result
}

function digest(value: string): string {
  return createHash("sha256").update(value).digest("hex")
}

async function ifPresent<T>(operation: Promise<T>): Promise<T | undefined> {
  try {
    return await operation
  } catch (error) {
    if (isMissingFile(error)) return undefined
    throw error
  }
}

async function canonicalDirectory(directory: string): Promise<string> {
  const root = await fs.realpath(directory)
  if (!(await fs.stat(root)).isDirectory()) throw new Error(`Not a directory: ${JSON.stringify(directory)}`)
  return root
}

function readOrg(value: unknown): string {
  if (typeof value !== "string" || !/^[a-zA-Z0-9_-]{1,128}$/.test(value)) {
    throw new Error("Organization names may use letters, digits, hyphens and underscores (up to 128 characters)")
  }
  return value
}

function readOrganization(value: unknown): WorkspaceOrganization {
  if (typeof value !== "object" || value === null
    || !("startUrl" in value) || typeof value.startUrl !== "string"
    || !("ssoRegion" in value) || typeof value.ssoRegion !== "string"
    || !/^[a-z]{2}(?:-[a-z]+)+-\d+$/.test(value.ssoRegion)) {
    throw new Error("Each workspace organization requires an SSO start URL and region")
  }
  const url = URL.canParse(value.startUrl) ? new URL(value.startUrl) : undefined
  if (!url || url.protocol !== "https:" || url.username || url.password
    || url.href.includes("?") || url.href.includes("#")) {
    throw new Error("Workspace SSO start URLs must use HTTPS without credentials, a query or a fragment")
  }
  return { startUrl: url.href.replace(/\/+$/, ""), ssoRegion: value.ssoRegion }
}

function organizationKey(identity: WorkspaceOrganization) {
  return JSON.stringify([identity.startUrl, identity.ssoRegion])
}

function checkFields(value: object, fields: readonly string[], replacing: boolean) {
  if (replacing && Object.keys(value).some((key) => !fields.includes(key))) {
    throw new Error("Refusing to replace a workspace declaration with unrecognized fields")
  }
}

function readDeclaration(value: unknown, replacing: boolean): WorkspaceDeclaration {
  if (typeof value !== "object" || value === null || !("version" in value)
    || (value.version !== 1 && value.version !== 2)
    || !("profiles" in value) || !Array.isArray(value.profiles) || !value.profiles.length) {
    throw new Error("Expected a version 1 or 2 workspace declaration with at least one profile")
  }
  checkFields(value, value.version === 2 ? ["version", "name", "organizations", "profiles"] : ["version", "profiles"], replacing)
  const profiles = Array.from(value.profiles, (profile: unknown) => {
    if (typeof profile !== "object" || profile === null
      || !("org" in profile) || !("alias" in profile) || typeof profile.alias !== "string"
      || !("accountId" in profile) || typeof profile.accountId !== "string"
      || !("roleName" in profile) || typeof profile.roleName !== "string") {
      throw new Error("Each workspace profile requires an alias, org, account ID and role name")
    }
    checkFields(profile, ["alias", "org", "accountId", "roleName", "region"], replacing)
    const region = "region" in profile ? profile.region : undefined
    if ((region !== undefined || value.version === 2)
      && (typeof region !== "string" || !/^[a-z]{2}(?:-[a-z]+)+-\d+$/.test(region))) {
      throw new Error(`Profile ${profile.alias} requires a valid AWS region`)
    }
    return {
      alias: profile.alias,
      org: readOrg(profile.org),
      accountId: profile.accountId,
      roleName: profile.roleName,
      ...(typeof region === "string" ? { region } : {}),
    }
  })
  validateUniqueProfileAccounts(readProfileBindings(profiles.map((profile) => ({ ...profile, sessionName: profile.org }))))

  if (value.version === 1) {
    if ("organizations" in value) throw new Error("Portable organization identities require a version 2 workspace declaration")
    return { version: 1, profiles }
  }

  if (!("name" in value) || typeof value.name !== "string" || !/^[a-z0-9_-]{1,128}$/.test(value.name)
    || !("organizations" in value) || typeof value.organizations !== "object" || value.organizations === null
    || Array.isArray(value.organizations)) {
    throw new Error("A version 2 workspace declaration requires an access set name and an organizations object")
  }
  const organizations = Object.fromEntries(Object.entries(value.organizations).map(
    ([org, identity]: [string, unknown]) => {
      const organization = readOrganization(identity)
      if (typeof identity === "object" && identity !== null) checkFields(identity, ["startUrl", "ssoRegion"], replacing)
      return [readOrg(org), organization]
    },
  ))
  const used = new Set(profiles.map(({ org }) => org))
  if (used.size !== Object.keys(organizations).length || [...used].some((org) => !Object.hasOwn(organizations, org))) {
    throw new Error("Workspace organization identities must match the organizations used by the profiles")
  }
  return { version: 2, name: value.name, profiles, organizations }
}

async function readSharedFile(file: string): Promise<string | undefined> {
  const entry = await ifPresent(fs.lstat(file))
  if (!entry) return undefined
  if (!entry.isFile()) throw new Error(`Expected a regular workspace file: ${JSON.stringify(file)}`)
  return fs.readFile(file, "utf8")
}

function parseSharedFile(file: string, content: string, replacing = false): WorkspaceDeclaration {
  try {
    const value: unknown = JSON.parse(content)
    return readDeclaration(value, replacing)
  } catch (error) {
    throw new Error(`${JSON.stringify(file)}: ${error instanceof Error ? error.message : String(error)}`, { cause: error })
  }
}

export function createWorkspaces(
  directory: string,
  accessSets: Pick<ReturnType<typeof createProfileGroups>, "get">,
  profileSets: Pick<ReturnType<typeof createProfileSets>, "resolveTargets" | "withResolvedEnvironment">,
  sessions: { exists(name: string): Promise<boolean>; list(): Promise<SSOSession[]> },
  preferredRegion: (sessionName: string, accountId: string) => Promise<string | undefined>,
) {
  const knownDirectory = path.join(directory, "known")

  function recordFile(kind: string, identifier: string): string {
    return path.join(directory, kind, `${digest(identifier)}.json`)
  }

  async function rememberRoot(root: string): Promise<void> {
    const file = recordFile("known", root)
    if (await readJsonFile<unknown>(file).catch(() => undefined) === root) return
    // Discovery and binding changes still work if the local index is unwritable.
    await replaceJsonFile(file, root).catch(() => {})
  }

  async function readRecord(file: string): Promise<string | undefined> {
    const value = await ifPresent(readJsonFile<unknown>(file))
    if (value === undefined || typeof value === "string" && value.length > 0) return value
    throw new Error(`Invalid workspace record: ${JSON.stringify(file)}`)
  }

  async function readPersonal(root: string): Promise<string | typeof pendingShare | undefined> {
    const file = recordFile("personal", root)
    const value = await ifPresent(readJsonFile<unknown>(file))
    if (value === undefined || typeof value === "string" && value.length > 0) return value
    if (typeof value === "object" && value !== null && "kind" in value && value.kind === pendingShare.kind) return pendingShare
    throw new Error(`Invalid workspace record: ${JSON.stringify(file)}`)
  }

  async function findSource(directory: string): Promise<WorkspaceSource | undefined> {
    let root = await canonicalDirectory(directory)
    const ancestors: string[] = []
    while (true) {
      const personal = await readPersonal(root)
      if (typeof personal === "string") return { root, source: { kind: "personal", group: personal } }
      if (personal) throw new Error(`Workspace sharing is incomplete at ${JSON.stringify(root)}. Share again or explicitly bind an access set.`)
      ancestors.push(root)
      const parent = path.dirname(root)
      // A linked Git worktree or submodule has a .git file instead of a directory.
      if (parent === root || await ifPresent(fs.lstat(path.join(root, ".git")))) break
      root = parent
    }
    for (const ancestor of ancestors) {
      const file = path.join(ancestor, declaration)
      const entry = await ifPresent(fs.lstat(file))
      if (!entry) continue
      if (!entry.isFile()) throw new Error(`Expected a regular workspace file: ${JSON.stringify(file)}`)
      return { root: ancestor, source: { kind: "shared", file } }
    }
    return undefined
  }

  function resolveTargets(profiles: readonly ProfileBinding[], regions?: ReadonlyMap<string, string>) {
    validateUniqueProfileAccounts(profiles)
    return profileSets.resolveTargets(profiles, regions)
  }

  async function requireAccessSet(name: string) {
    const accessSet = await accessSets.get(name)
    if (!accessSet) throw new Error(`Access set not found: ${JSON.stringify(name)}`)
    return accessSet
  }

  async function loadDefinition(root: string, source: WorkspaceBinding["source"]): Promise<WorkspaceDefinition> {
    if (source.kind === "personal") {
      const accessSet = await requireAccessSet(source.group)
      return {
        name: accessSet.name,
        profiles: accessSet.profiles.map(({ sessionName, ...profile }) => ({ ...profile, org: sessionName })),
        organizations: {},
        accessSet,
      }
    }
    const content = await readSharedFile(source.file)
    if (content === undefined) throw new Error(`Workspace declaration disappeared: ${JSON.stringify(source.file)}`)
    const definition = parseSharedFile(source.file, content)
    return {
      name: definition.version === 2 ? definition.name : path.basename(root) || root,
      profiles: definition.profiles,
      organizations: definition.version === 2 ? definition.organizations : {},
      definition,
    }
  }

  async function describeSource({ root, source }: WorkspaceSource): Promise<WorkspaceDescription> {
    const { name, profiles, organizations } = await loadDefinition(root, source)
    return { root, name, kind: source.kind, profiles, organizations }
  }

  async function sharedTargets(file: string, definition: WorkspaceDeclaration) {
    try {
      const organizations = new Map<string, string>()
      const identities = new Map<string, string[]>()
      if (definition.version === 2) {
        for (const session of await sessions.list()) {
          let identity: WorkspaceOrganization
          try {
            identity = readOrganization(session)
          } catch {
            continue
          }
          const key = organizationKey(identity)
          identities.set(key, [...identities.get(key) ?? [], session.name])
        }
      }
      const bindings = []
      const regions = new Map<string, string>()
      for (const { org, region, ...profile } of definition.profiles) {
        let sessionName = organizations.get(org)
        if (sessionName === undefined) {
          sessionName = await readRecord(recordFile("organizations", org))
          if (sessionName === undefined && definition.version === 2) {
            const matching = identities.get(organizationKey(definition.organizations[org]))
            if (matching?.length === 1) sessionName = matching[0]
            if (matching && matching.length > 1) {
              throw new Error(`Multiple SSO sessions match ${org}. Run awsesh workspace map ${org} <sso-session>.`)
            }
          }
          if (sessionName === undefined) {
            throw new Error(`No local mapping for ${org}. Run awsesh workspace map ${org} <sso-session>.`)
          }
          organizations.set(org, sessionName)
        }
        if (region !== undefined) regions.set(profile.alias, region)
        bindings.push({ ...profile, sessionName })
      }
      const targets = await resolveTargets(bindings, regions)
      return targets.map((target, index) => {
        const { org } = definition.profiles[index]
        if (definition.version === 2
          && organizationKey(readOrganization(target)) !== organizationKey(definition.organizations[org])) {
          throw new Error(`SSO session ${JSON.stringify(target.sessionName)} does not match the portable identity for ${org}. Run awsesh workspace map ${org} <sso-session>.`)
        }
        return { ...target, org }
      })
    } catch (error) {
      throw new Error(`${JSON.stringify(file)}: ${error instanceof Error ? error.message : String(error)}`, { cause: error })
    }
  }

  async function resolveSource(root: string, source: WorkspaceBinding["source"], workspace: WorkspaceDefinition) {
    const { name, accessSet, definition } = workspace
    const targets = definition
      ? await sharedTargets(path.join(root, declaration), definition)
      : await resolveTargets(accessSet.profiles)
    const { dev, ino, birthtimeMs } = await fs.stat(root)
    const ordered = [...targets].sort((left, right) => left.alias < right.alias ? -1 : left.alias > right.alias ? 1 : 0)
    const fingerprint = digest(JSON.stringify(definition?.version === 2
      ? [2, root, dev, ino, birthtimeMs, source, ordered, name, Object.entries(definition.organizations).sort()]
      : [1, root, dev, ino, birthtimeMs, source, ordered]))
    const trustFile = recordFile(`trust-${source.kind}`, root)
    return { name, targets, fingerprint, trustFile }
  }

  async function resolve(directory: string) {
    const selected = await findSource(directory)
    if (!selected) return undefined
    const { root, source } = selected
    const definition = await loadDefinition(root, source)
    await rememberRoot(root)
    const { name, targets, fingerprint, trustFile } = await resolveSource(root, source, definition)
    const approved = await readRecord(trustFile)
    const trust = approved === fingerprint ? "trusted" : approved === undefined ? "untrusted" : "changed"
    const binding: WorkspaceBinding = { root, revision: fingerprint, source, targets, trust }
    return { name, binding, fingerprint, trustFile }
  }

  async function requireBinding(directory: string) {
    const result = await resolve(directory)
    if (!result) throw new Error("No workspace binding found. Define a personal binding or add .sesh/workspace.json.")
    return result
  }

  async function requireApproved(directory: string) {
    const { name, binding } = await requireBinding(directory)
    if (binding.trust !== "trusted") {
      const reason = binding.trust === "changed" ? "Workspace grants changed." : "Workspace is not trusted."
      throw new Error(`${reason} Run awsesh workspace inspect, then awsesh workspace trust to approve.`)
    }
    return { name, binding }
  }

  async function snapshotAccessSet(group: string) {
    const accessSet = await requireAccessSet(group)
    const regions = new Map<string, string>()
    for (const { alias, sessionName, accountId } of accessSet.profiles) {
      const region = await preferredRegion(sessionName, accountId)
      if (region !== undefined) regions.set(alias, region)
    }
    const targets = await resolveTargets(accessSet.profiles, regions)
    const organizations = new Map<string, WorkspaceOrganization>()
    const profiles = targets.map(({ alias, accountId, roleName, region, startUrl, ssoRegion }) => {
      const identity = readOrganization({ startUrl, ssoRegion })
      const org = `sso-${digest(organizationKey(identity))}`
      organizations.set(org, identity)
      return { alias, accountId, roleName, org, region }
    })
    const snapshot: WorkspaceDeclaration = { version: 2, name: accessSet.name, organizations: Object.fromEntries(organizations), profiles }
    return `${JSON.stringify(snapshot, null, 2)}\n`
  }

  return {
    requireApproved,

    /** Bind this exact directory to an existing local access set. */
    bind(directory: string, name: string): Promise<void> {
      return changeWorkspace(async () => {
        const root = await canonicalDirectory(directory)
        const source = { kind: "personal", group: name } satisfies WorkspaceBinding["source"]
        const { fingerprint, trustFile } = await resolveSource(root, source, await loadDefinition(root, source))
        await replaceJsonFile(recordFile("personal", root), name)
        await replaceJsonFile(trustFile, fingerprint)
        await rememberRoot(root)
      })
    },

    /** Write a portable snapshot of an existing access set at this exact directory. */
    share(directory: string, name: string): Promise<void> {
      return changeWorkspace(async () => {
        const root = await canonicalDirectory(directory)
        const snapshot = await snapshotAccessSet(name)
        const file = path.join(root, declaration)
        const folder = path.dirname(file)
        await fs.mkdir(folder, { recursive: true })
        if (!(await fs.lstat(folder)).isDirectory()) throw new Error(`Expected a regular workspace directory: ${JSON.stringify(folder)}`)
        const previous = await readSharedFile(file)
        if (previous !== undefined) parseSharedFile(file, previous, true)
        const personalFile = recordFile("personal", root)
        const personal = await readPersonal(root)
        const temporary = `${file}.${randomUUID()}.tmp`
        try {
          await fs.writeFile(temporary, snapshot, { flag: "wx" })
          if (await snapshotAccessSet(name) !== snapshot) throw new Error("Access set changed during sharing. Review it and try again.")
          // Leave activation blocked if a conversion is interrupted after changing either record.
          if (typeof personal === "string") await replaceJsonFile(personalFile, pendingShare)
          try {
            if (!(await fs.lstat(folder)).isDirectory() || await readSharedFile(file) !== previous) {
              throw new Error("Workspace declaration changed during sharing. Review it and try again.")
            }
            if (previous === undefined) await fs.link(temporary, file)
            else await fs.rename(temporary, file)
          } catch (error) {
            if (typeof personal === "string") await replaceJsonFile(personalFile, personal)
            throw error
          }
          if (personal) await fs.rm(personalFile, { force: true })
        } finally {
          await fs.rm(temporary, { force: true })
        }
        await rememberRoot(root)
      })
    },

    /** Discover the recommended access set without resolving local SSO mappings. */
    async describe(directory: string): Promise<WorkspaceDescription | undefined> {
      const selected = await findSource(directory)
      if (!selected) return undefined
      const description = await describeSource(selected)
      await rememberRoot(description.root)
      return description
    },

    /** List previously encountered workspace roots with their current descriptions. */
    async list(): Promise<WorkspaceDescription[]> {
      const files = await ifPresent(listJsonFiles(knownDirectory)) ?? []
      const descriptions: WorkspaceDescription[] = []
      for (const file of files) {
        try {
          const root = await readJsonFile<unknown>(path.join(knownDirectory, file))
          if (typeof root !== "string" || !path.isAbsolute(root) || file !== `${digest(root)}.json`) continue
          const selected = await findSource(root)
          if (selected?.root === root) descriptions.push(await describeSource(selected))
        } catch {
          // A stale or unreadable entry should not hide any other workspace.
        }
      }
      return descriptions.sort((left, right) => left.root.localeCompare(right.root))
    },

    /** Remove the personal binding at this exact directory. */
    unbind(directory: string): Promise<void> {
      return changeWorkspace(async () => {
        const root = await canonicalDirectory(directory)
        await fs.rm(recordFile("personal", root), { force: true })
      })
    },

    /** Map a portable organization name to an existing local SSO session. */
    mapOrganization(org: string, sessionName: string): Promise<void> {
      return changeWorkspace(async () => {
        const file = recordFile("organizations", readOrg(org))
        if (!sessionName.trim() || !await sessions.exists(sessionName)) {
          throw new Error(`SSO session not found: ${JSON.stringify(sessionName)}`)
        }
        await replaceJsonFile(file, sessionName)
      })
    },

    /** Resolve the effective binding and its trust status without authenticating. */
    async inspect(directory: string): Promise<WorkspaceBinding | undefined> {
      return (await resolve(directory))?.binding
    },

    /** Approve the currently resolved binding in local configuration. */
    trust(directory: string, reviewedRevision?: string): Promise<WorkspaceBinding> {
      return changeWorkspace(async () => {
        const { binding, fingerprint, trustFile } = await requireBinding(directory)
        if (reviewedRevision !== undefined && reviewedRevision !== fingerprint) {
          throw new Error("Workspace targets changed during review. Inspect the binding again before approving.")
        }
        await replaceJsonFile(trustFile, fingerprint)
        return { ...binding, trust: "trusted" }
      })
    },

    /** Run with the exact approved targets in an isolated AWS environment. */
    async withEnvironment<T>(
      directory: string,
      options: ProfileEnvironmentOptions,
      run: (env: NodeJS.ProcessEnv) => Promise<T>,
    ): Promise<T> {
      const { binding } = await requireApproved(directory)
      return profileSets.withResolvedEnvironment(binding.targets, options, run)
    },
  }
}
