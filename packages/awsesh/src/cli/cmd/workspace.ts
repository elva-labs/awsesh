import { createWorkflow, type WorkspaceBinding } from "@awsesh/core"
import { getAwsesh } from "@/instance"
import { cmd } from "./cmd"
import { commandArguments, credentialCommand, runCommand } from "./util/profile-process"
import { printEvalProfiles } from "./util/eval-profiles"

function printBinding({ root, source, targets, trust }: WorkspaceBinding) {
  const origin = source.kind === "personal" ? `personal access set ${source.group}` : `shared ${JSON.stringify(source.file)}`
  console.log(`${JSON.stringify(root)} (${origin}; ${trust})`)
  for (const { alias, org, sessionName, accountId, roleName, region, startUrl, ssoRegion } of targets) {
    const session = `${org ? `${org} → ` : ""}${JSON.stringify(sessionName)}`
    console.log(`  ${alias}: ${session} / ${accountId} / ${roleName} (${region}; SSO ${JSON.stringify(startUrl)} in ${JSON.stringify(ssoRegion)})`)
  }
}

export const workspace = cmd({
  command: "workspace",
  describe: "Recommend, review and assume the AWS access set for a directory",
  builder: (yargs) => yargs
    .option("directory", { type: "string", default: process.cwd(), describe: "Folder to bind or start discovery from" })
    .command(
      "bind <name>",
      "Bind the current directory to a local access set",
      (command) => command.positional("name", { type: "string", demandOption: true, describe: "Access set name" })
        .option("shared", { type: "boolean", describe: "Write a portable recommendation to .sesh/workspace.json" }),
      async ({ name, directory, shared }) => {
        const { workspaces } = getAwsesh()
        if (shared) await workspaces.share(directory, name)
        else await workspaces.bind(directory, name)
        console.log(`Bound ${directory} to ${shared ? "shared" : "personal"} access set ${name}.`)
      },
    )
    .command(
      "unbind",
      "Remove the personal binding at the current directory",
      (command) => command,
      async ({ directory }) => {
        await getAwsesh().workspaces.unbind(directory)
      },
    )
    .command(
      "map <org> <session>",
      "Map a shared organization name to a local SSO session",
      (command) => command
        .positional("org", { type: "string", demandOption: true })
        .positional("session", { type: "string", demandOption: true }),
      async ({ org, session }) => {
        await getAwsesh().workspaces.mapOrganization(org, session)
      },
    )
    .command(
      "show",
      "Show the recommended access set without resolving SSO sessions",
      (command) => command.option("json", { type: "boolean", describe: "Output as JSON" }),
      async ({ directory, json }) => {
        const recommendation = await getAwsesh().workspaces.describe(directory)
        if (json) console.log(JSON.stringify(recommendation ?? null, null, 2))
        else if (!recommendation) console.log("No workspace binding found.")
        else {
          console.log(`${recommendation.name} (${recommendation.kind}; ${recommendation.root})`)
          for (const profile of recommendation.profiles) {
            console.log(`  ${profile.alias}: ${profile.org} / ${profile.accountId} / ${profile.roleName}`)
          }
        }
      },
    )
    .command(
      "inspect",
      "Show the effective workspace targets and trust status",
      (command) => command.option("json", { type: "boolean", describe: "Output as JSON" }),
      async ({ json, directory }) => {
        const binding = await getAwsesh().workspaces.inspect(directory)
        if (json) console.log(JSON.stringify(binding ?? null, null, 2))
        else if (binding) printBinding(binding)
        else console.log("No workspace binding found.")
      },
    )
    .command(
      "trust",
      "Approve the current workspace targets in local configuration",
      (command) => command,
      async ({ directory }) => {
        printBinding(await getAwsesh().workspaces.trust(directory))
      },
    )
    .command(
      ["assume", "exec"],
      "Assume the recommended profiles, optionally running a command after --",
      (command) => command.parserConfiguration({ "populate--": true, "parse-positional-numbers": false })
        .option("eval", { type: "boolean", describe: "Output shell commands for this terminal only" }),
      async ({ directory, eval: scoped, "--": argumentsAfterSeparator }) => {
        const argv = commandArguments(argumentsAfterSeparator, "workspace assume [--eval | -- <command> [args…]]")
        const awsesh = getAwsesh()
        if (scoped) {
          if (argv.length) throw new Error("Use either --eval or -- <command>, not both")
          await awsesh.workspaces.withEnvironment(directory, { credentialCommand: credentialCommand() }, printEvalProfiles)
          return
        }
        const active = await createWorkflow(awsesh).assumeWorkspace(directory)
        if (argv.length) process.exitCode = await runCommand(argv)
        else console.log(`Assumed workspace profiles: ${active.map(({ profileName }) => profileName).join(", ")}`)
      },
    )
    .demandCommand(1, 1),
  handler: async () => {},
})
