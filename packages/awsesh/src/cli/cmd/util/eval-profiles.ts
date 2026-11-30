import { createHash, randomUUID } from "node:crypto"
import fs from "node:fs/promises"
import { homedir } from "node:os"
import path from "node:path"
import { xdgCache } from "xdg-basedir"

const scopeDirectory = path.join(xdgCache ?? path.join(homedir(), ".cache"), "awsesh", "access-sets")
const scopeLifetimeDays = 30

async function cacheScopedConfig(config: string): Promise<string> {
  await fs.mkdir(scopeDirectory, { recursive: true, mode: 0o700 })
  const day = Math.floor(Date.now() / (24 * 60 * 60 * 1000))
  const identifier = createHash("sha256").update(config).digest("hex")
  const configFile = path.join(scopeDirectory, `${day}-${identifier}.config`)
  const temporaryFile = path.join(scopeDirectory, `${day}-${randomUUID()}.pending`)
  for (const file of await fs.readdir(scopeDirectory, { withFileTypes: true })) {
    if (!file.isFile()) continue
    const cached = /^(\d+)-(?:[0-9a-f]{64}\.config|[0-9a-f-]{36}\.pending)$/.exec(file.name)
    if (cached && Number(cached[1]) < day - scopeLifetimeDays) {
      await fs.rm(path.join(scopeDirectory, file.name), { force: true })
    }
  }
  try {
    await fs.writeFile(temporaryFile, config, { mode: 0o600, flag: "wx" })
    await fs.rename(temporaryFile, configFile)
  } finally {
    await fs.rm(temporaryFile, { force: true })
  }
  return configFile
}

export async function printEvalProfiles(env: NodeJS.ProcessEnv): Promise<void> {
  if (!env.AWS_CONFIG_FILE) throw new Error("Missing scoped AWS configuration")
  const configFile = await cacheScopedConfig(await fs.readFile(env.AWS_CONFIG_FILE, "utf8"))
  const credentialsFile = path.join(scopeDirectory, "credentials")
  await fs.writeFile(credentialsFile, "", { mode: 0o600 })
  const fish = path.basename(process.env.SHELL ?? "") === "fish"
  const quote = (value: string) => fish
    ? `'${value.replace(/['\\]/g, "\\$&")}'`
    : `'${value.replace(/'/g, `'"'"'`)}'`
  const lines = Object.keys(process.env)
    .filter((variable) => !Object.hasOwn(env, variable) && /^[a-zA-Z_][a-zA-Z0-9_]*$/.test(variable))
    .map((variable) => fish ? `set -e ${variable};` : `unset ${variable};`)
  const exports = {
    AWS_CONFIG_FILE: configFile,
    AWS_SHARED_CREDENTIALS_FILE: credentialsFile,
    AWS_SDK_LOAD_CONFIG: env.AWS_SDK_LOAD_CONFIG ?? "1",
    AWS_EC2_METADATA_DISABLED: env.AWS_EC2_METADATA_DISABLED ?? "true",
    BOTO_CONFIG: credentialsFile,
  }
  for (const [variable, value] of Object.entries(exports)) {
    lines.push(fish ? `set -gx ${variable} ${quote(value)};` : `export ${variable}=${quote(value)};`)
  }
  console.log(lines.join("\n"))
}
