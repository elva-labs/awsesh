import path from "node:path"
import fs from "node:fs/promises"
import { isMissingFile, writePrivateFileAtomically } from "./filesystem"
import type { RoleCredentials } from "./types"

export interface WriteCredentialsOptions {
  awsDir: string
  profileName: string
  credentials: RoleCredentials
  region?: string
}

export interface RemoveProfileOptions {
  awsDir: string
  profileName: string
}

export interface RemoveProfilesOptions {
  awsDir: string
  profileNames: Iterable<string>
}

type NamedProfile = Omit<WriteCredentialsOptions, "awsDir">

async function readIfPresent(file: string): Promise<string | undefined> {
  try {
    return await fs.readFile(file, "utf-8")
  } catch (error) {
    if (isMissingFile(error)) return undefined
    throw error
  }
}

function profileSections(content: string) {
  return Array.from(content.matchAll(/^[\t ]*\[([^\]\r\n]+)\][\t ]*(?:[;#][^\r\n]*)?\r?$/gm), (match) => ({
    name: match[1].trim(),
    offset: match.index,
  }))
}

async function inspectNamedProfiles(awsDir: string, targets: ReadonlyMap<string, boolean>) {
  const credentialsFile = path.join(awsDir, "credentials")
  const [content, config] = await Promise.all([
    readIfPresent(credentialsFile),
    readIfPresent(path.join(awsDir, "config")),
  ])
  const sections = profileSections(content ?? "")
  for (const { name } of sections) {
    if (targets.get(name) === false) throw new Error(`AWS credentials profile ${name} already exists and is not tracked for this access set member`)
  }
  for (const { name } of profileSections(config ?? "")) {
    const profile = /^profile\s+(.+)$/.exec(name)?.[1].replace(/^(['"])(.*)\1$/, "$2")
    if (profile !== undefined && targets.has(profile)) {
      throw new Error(`AWS config profile ${profile} already exists`)
    }
  }
  return { credentialsFile, content, sections }
}

function serializeProfile({ profileName, credentials, region }: NamedProfile, newline: string): string {
  return [
    `[${profileName}]`,
    `aws_access_key_id = ${credentials.accessKeyId}`,
    `aws_secret_access_key = ${credentials.secretAccessKey}`,
    `aws_session_token = ${credentials.sessionToken}`,
    ...(region ? [`region = ${region}`] : []),
    "",
    "",
  ].join(newline)
}

function replaceProfileSections(
  original: string,
  sections: ReturnType<typeof profileSections>,
  replacements: Map<string, string>,
  newline: string,
): string {
  const replaced = new Set<string>()
  let updated = original.slice(0, sections[0]?.offset ?? original.length)
  for (const [index, section] of sections.entries()) {
    const replacement = replacements.get(section.name)
    if (replacement === undefined) {
      updated += original.slice(section.offset, sections[index + 1]?.offset)
    } else if (!replaced.has(section.name)) {
      updated += replacement
      replaced.add(section.name)
    }
  }
  const appended = [...replacements].filter(([name]) => !replaced.has(name)).map(([, value]) => value).join("")
  if (appended && updated && !updated.endsWith("\n")) updated += newline
  return updated + appended
}

async function resolveCredentialsFile(file: string, content: string | undefined): Promise<string> {
  if (content !== undefined) return fs.realpath(file)
  // A dangling credentials symlink must not be replaced by a regular file.
  const existing = await fs.lstat(file).catch((error: unknown) => {
    if (!isMissingFile(error)) throw error
  })
  if (existing) throw new Error("AWS credentials file changed during the operation")
  return file
}

export namespace Credentials {
  /** @internal Check for collisions with profiles outside the requested bindings. */
  export async function checkNamedProfiles(awsDir: string, targets: ReadonlyMap<string, boolean>): Promise<void> {
    await inspectNamedProfiles(awsDir, targets)
  }

  /** @internal Replace only the named sections and restore the original file if tracking fails. */
  export async function writeNamedProfiles(
    awsDir: string,
    profiles: readonly NamedProfile[],
    targets: ReadonlyMap<string, boolean>,
    commit: () => Promise<void>,
  ): Promise<void> {
    const { credentialsFile, content, sections } = await inspectNamedProfiles(awsDir, targets)
    const original = content ?? ""
    const newline = original.includes("\r\n") ? "\r\n" : "\n"
    const replacements = new Map(profiles.map((profile) => [profile.profileName, serializeProfile(profile, newline)]))
    const updated = replaceProfileSections(original, sections, replacements, newline)

    await fs.mkdir(awsDir, { recursive: true })
    const file = await resolveCredentialsFile(credentialsFile, content)
    if (await readIfPresent(file) !== content) throw new Error("AWS credentials file changed during access set activation")
    await writePrivateFileAtomically(file, updated)
    try {
      await commit()
    } catch (error) {
      try {
        if (await readIfPresent(file) !== updated) throw new Error("AWS credentials file changed after access set activation")
        if (content === undefined) await fs.unlink(file)
        else await writePrivateFileAtomically(file, content)
      } catch (rollbackError) {
        throw new AggregateError([error, rollbackError], "Could not track access set credentials or restore the AWS credentials file")
      }
      throw error
    }
  }

  export async function write(options: WriteCredentialsOptions): Promise<void> {
    const { awsDir, profileName } = options
    const credentialsPath = path.join(awsDir, "credentials")

    await fs.mkdir(awsDir, { recursive: true })
    const content = await readIfPresent(credentialsPath)
    const original = content ?? ""
    const newline = original.includes("\r\n") ? "\r\n" : "\n"
    const replacements = new Map([[profileName, serializeProfile(options, newline)]])
    const updated = replaceProfileSections(original, profileSections(original), replacements, newline)
    await writePrivateFileAtomically(await resolveCredentialsFile(credentialsPath, content), updated)
  }

  export async function removeProfile(options: RemoveProfileOptions): Promise<void> {
    await removeProfiles({ awsDir: options.awsDir, profileNames: [options.profileName] })
  }

  export async function removeProfiles(options: RemoveProfilesOptions): Promise<void> {
    const { awsDir } = options
    const replacements = new Map(Array.from(options.profileNames, (name) => [name, ""]))
    if (replacements.size === 0) return
    const credentialsPath = path.join(awsDir, "credentials")
    const content = await readIfPresent(credentialsPath)
    if (content === undefined) return
    const updated = replaceProfileSections(content, profileSections(content), replacements, "\n")
    if (updated !== content) await writePrivateFileAtomically(await fs.realpath(credentialsPath), updated)
  }

  export async function listProfiles(awsDir: string): Promise<string[]> {
    const credentialsPath = path.join(awsDir, "credentials")

    const content = await readIfPresent(credentialsPath)
    return [...new Set(profileSections(content ?? "").map(({ name }) => name))]
  }
}
