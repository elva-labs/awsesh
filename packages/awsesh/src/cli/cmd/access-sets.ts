import { createWorkflow, type ProfileBinding } from "@awsesh/core"
import { getAwsesh } from "@/instance"
import { cmd } from "./cmd"
import { commandArguments, credentialCommand, runCommand } from "./util/profile-process"
import { printEvalProfiles } from "./util/eval-profiles"

async function printScopedEnvironment(name: string): Promise<void> {
  const { profileGroups, profileSets } = getAwsesh()
  const set = await profileGroups.get(name)
  if (!set) throw new Error(`Access set not found: ${name}`)

  await profileSets.withEnvironment(
    set.profiles,
    { credentialCommand: credentialCommand() },
    printEvalProfiles,
  )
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
      async ({ name, eval: scoped, "--": argumentsAfterSeparator }) => {
        const argv = commandArguments(argumentsAfterSeparator, "access-set exec <name> [--eval | -- <command> [args…]]")
        if (scoped) {
          if (argv.length) throw new Error("Use either --eval or -- <command>, not both")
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
