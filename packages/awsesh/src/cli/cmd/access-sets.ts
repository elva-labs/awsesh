import type { ProfileBinding } from "@awsesh/core"
import { getAwsesh } from "@/instance"
import { cmd } from "./cmd"

function credentialCommand(): string[] {
  const compiled = /^(\/\$bunfs\/|[A-Za-z]:[\\/]~BUN[\\/])/.test(Bun.main)
  const command = compiled ? [process.execPath] : [process.execPath, "run", Bun.main]
  return [...command, "access-sets", "credential-process"]
}

function interactiveShell(): string[] {
  if (process.platform === "win32") return [process.env.ComSpec || "cmd.exe"]
  return [process.env.SHELL || "/bin/sh", "-i"]
}

async function runCommand(argv: string[], env: NodeJS.ProcessEnv): Promise<number> {
  const child = Bun.spawn(argv, { env, stdin: "inherit", stdout: "inherit", stderr: "inherit" })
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

export async function executeAccessSet(name: string, argv?: string[]): Promise<number> {
  const { profileGroups, profileSets } = getAwsesh()
  const set = await profileGroups.get(name)
  if (!set) throw new Error(`Access set not found: ${name}`)
  return profileSets.withEnvironment(
    set.profiles,
    { credentialCommand: credentialCommand() },
    (env) => runCommand(argv?.length ? argv : interactiveShell(), env),
  )
}

export const accessSets = cmd({
  command: ["access-sets", "profiles"],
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
      "Open a scoped shell or run a command (exec <name> -- <command> [args…])",
      (command) => command.parserConfiguration({ "populate--": true })
        .positional("name", { type: "string", demandOption: true }),
      async ({ name, "--": argv }) => {
        if (argv !== undefined && (!Array.isArray(argv) || !argv.every((argument) => typeof argument === "string"))) {
          throw new Error("Usage: awsesh access-sets exec <name> [-- <command> [args…]]")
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
