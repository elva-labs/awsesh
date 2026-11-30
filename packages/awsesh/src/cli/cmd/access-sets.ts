import { createHash } from "node:crypto"
import fs from "node:fs/promises"
import { homedir } from "node:os"
import path from "node:path"
import { createWorkflow, type ProfileBinding } from "@awsesh/core"
import { xdgCache } from "xdg-basedir"
import { getAwsesh } from "@/instance"
import { cmd } from "./cmd"

const scopeDirectory = path.join(xdgCache ?? path.join(homedir(), ".cache"), "awsesh", "access-sets")
const scopeLifetimeDays = 30

function credentialCommand(): string[] {
  const compiled = /^(\/\$bunfs\/|[A-Za-z]:[\\/]~BUN[\\/])/.test(Bun.main)
  const command = compiled ? [process.execPath] : [process.execPath, "run", Bun.main]
  return [...command, "access-sets", "credential-process"]
}

async function runCommand(argv: string[]): Promise<number> {
  const child = Bun.spawn(argv, { stdin: "inherit", stdout: "inherit", stderr: "inherit" })
  const interrupt = () => child.kill("SIGINT")
  const terminate = () => child.kill("SIGTERM")
  process.on("SIGINT", interrupt)
  process.on("SIGTERM", terminate)
  try {
    return await child.exited
  } finally {
    process.off("SIGINT", interrupt)
    process.off("SIGTERM", terminate)
  }
}

async function cacheScopedConfig(config: string): Promise<string> {
  await fs.mkdir(scopeDirectory, { recursive: true, mode: 0o700 })
  const day = Math.floor(Date.now() / (24 * 60 * 60 * 1000))
  const identifier = createHash("sha256").update(config).digest("hex")
  const configFile = path.join(scopeDirectory, `${day}-${identifier}.config`)
  const temporaryFile = path.join(scopeDirectory, `${day}-${crypto.randomUUID()}.pending`)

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

async function printScopedEnvironment(name: string): Promise<void> {
  const { profileGroups, profileSets } = getAwsesh()
  const set = await profileGroups.get(name)
  if (!set) throw new Error(`Access set not found: ${name}`)

  const script = await profileSets.withEnvironment(
    set.profiles,
    { credentialCommand: credentialCommand() },
    async (env) => {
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
      return lines.join("\n")
    },
  )
  console.log(script)
}

export async function executeAccessSet(name: string, argv?: string[]): Promise<number> {
  await createWorkflow(getAwsesh()).assumeAccessSet(name)
  return argv?.length ? runCommand(argv) : 0
}

export const accessSets = cmd({
  command: ["access-set", "access-sets", "profiles"],
  describe: "Manage and use local AWS access sets",
  builder: (yargs) => yargs
    .command(
      "list",
      "List saved access sets",
      (command) => command.option("json", { type: "boolean", describe: "Output as JSON" }),
      async ({ json }) => {
        const sets = await getAwsesh().profileGroups.list()
        if (json) {
          console.log(JSON.stringify(sets, null, 2))
          return
        }
        if (!sets.length) console.log("No access sets defined.")
        for (const { name, profiles } of sets) {
          console.log(name)
          for (const { alias, sessionName, accountId, roleName } of profiles) {
            console.log(`  ${alias}: ${JSON.stringify(sessionName)} / ${accountId} / ${roleName}`)
          }
        }
      },
    )
    .command(
      ["define <name>", "replace <name>"],
      "Save or replace an access set",
      (command) => command.positional("name", { type: "string", demandOption: true })
        .option("profile", {
          type: "string",
          array: true,
          nargs: 4,
          demandOption: true,
          describe: "Alias, SSO session, account ID and role name (repeat for each profile)",
        }),
      async ({ name, profile }) => {
        const profiles: ProfileBinding[] = []
        for (let index = 0; index < profile.length; index += 4) {
          const [alias, sessionName, accountId, roleName] = profile.slice(index, index + 4)
          profiles.push({ alias, sessionName, accountId, roleName })
        }
        await getAwsesh().profileGroups.save(name, profiles)
      },
    )
    .command(
      "remove <name>",
      "Remove a saved access set",
      (command) => command.positional("name", { type: "string", demandOption: true }),
      async ({ name }) => {
        await getAwsesh().profileGroups.remove(name)
      },
    )
    .command(
      "exec <name>",
      "Assume a saved set, optionally running a command after --",
      (command) => command.parserConfiguration({ "populate--": true, "parse-positional-numbers": false })
        .positional("name", { type: "string", demandOption: true })
        .option("eval", { type: "boolean", describe: "Output shell commands for a terminal-only access set" }),
      async ({ name, eval: scoped, "--": argv }) => {
        if (argv !== undefined && (!Array.isArray(argv) || !argv.every((argument) => typeof argument === "string"))) {
          throw new Error("Usage: awsesh access-set exec <name> [--eval | -- <command> [args…]]")
        }
        if (scoped) {
          if (argv?.length) throw new Error("Use either --eval or -- <command>, not both")
          await printScopedEnvironment(name)
          return
        }
        process.exitCode = await executeAccessSet(name, argv)
      },
    )
    .command(
      "credential-process <binding>",
      false,
      (command) => command.positional("binding", { type: "string", demandOption: true }),
      async ({ binding }) => {
        const credentials = await getAwsesh().profileSets.credentialProcess(binding)
        console.log(JSON.stringify(credentials))
      },
    )
    .demandCommand(1, 1),
  handler: async () => {},
})
