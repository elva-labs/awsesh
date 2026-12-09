import fs from "node:fs/promises"
import path from "node:path"
import { isMissingFile, listJsonFiles, readJsonFile, writePrivateFileAtomically } from "./filesystem.js"
import { readProfileBindings, validateUniqueProfileAccounts } from "./profile-sets.js"
import type { ProfileBinding, ProfileGroup } from "./types.js"

let groupChanges = Promise.resolve()

function changeGroup(operation: () => Promise<void>): Promise<void> {
  const result = groupChanges.then(operation)
  groupChanges = result.then(() => {}, () => {})
  return result
}

export function createProfileGroups(
  directory: string,
  resolve: (profiles: readonly ProfileBinding[]) => Promise<ProfileBinding[]>,
) {
  function fileName(name: string) {
    if (!/^[a-z0-9_-]{1,128}$/.test(name)) {
      throw new Error("Access set names may use lowercase letters, digits, hyphens and underscores (up to 128 characters)")
    }
    return `group-${name}.json`
  }

  async function readGroup(file: string): Promise<ProfileGroup> {
    const value = await readJsonFile<unknown>(path.join(directory, file))
    if (typeof value !== "object" || value === null || !("name" in value) || typeof value.name !== "string"
      || fileName(value.name) !== file || !("profiles" in value)) {
      throw new Error(`Invalid access set file: ${file}`)
    }
    return { name: value.name, profiles: readProfileBindings(value.profiles, true) }
  }

  async function get(name: string): Promise<ProfileGroup | undefined> {
    try {
      return await readGroup(fileName(name))
    } catch (error) {
      if (isMissingFile(error)) return undefined
      throw error
    }
  }

  return {
    get,

    async list(): Promise<ProfileGroup[]> {
      let files: string[]
      try {
        files = await listJsonFiles(directory)
      } catch (error) {
        if (isMissingFile(error)) return []
        throw error
      }
      return Promise.all(files.filter((file) => file.startsWith("group-")).sort().map(readGroup))
    },

    /** Replace the entire definition in one write so concurrent readers see a complete group. */
    save: async (name: string, profiles: readonly ProfileBinding[]): Promise<void> => {
      const target = path.join(directory, fileName(name))
      const bindings = readProfileBindings(profiles, true)
      return changeGroup(async () => {
        const previous = await get(name)
        validateUniqueProfileAccounts(bindings, previous?.profiles)
        if (bindings.length) await resolve(bindings)
        await fs.mkdir(directory, { recursive: true })
        await writePrivateFileAtomically(target, `${JSON.stringify({ name, profiles: bindings }, null, 2)}\n`)
      })
    },

    remove: (name: string): Promise<void> => changeGroup(() => fs.rm(path.join(directory, fileName(name)), { force: true })),
  }
}
