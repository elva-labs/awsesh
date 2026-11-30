import type { LastSetCredential } from "@awsesh/core"
import { cmd } from "./cmd"
import { UI } from "../ui"
import { getAwsesh } from "@/instance"
import { printSessionInfo } from "@/util/styled-output"

export const whoami = cmd<{ json: boolean }>({
  command: "whoami",
  describe: "Show current AWS identity",
  builder: (yargs) =>
    yargs.option("json", {
      type: "boolean",
      alias: "j",
      describe: "Output as JSON",
      default: false,
    }),
  handler: async ({ json }) => {
    const awsesh = getAwsesh()
    const current = await awsesh.currentSelection.get()

    if (!current) {
      if (json) {
        UI.println(JSON.stringify(null))
      } else {
        UI.info("No AWS credentials currently configured.")
        UI.info("Run 'awsesh' to configure your AWS credentials.")
      }
      return
    }

    async function identity({ sessionName, accountName, accountId, roleName, profileName, region }: Omit<LastSetCredential, "setAt">) {
      return {
        sessionName, accountName, accountId, roleName,
        region: region ?? (await awsesh.sessions.get(sessionName))?.defaultRegion ?? "unknown",
        profileName,
      }
    }

    if (current.kind === "single") {
      const info = await identity(current.credential)
      if (json) UI.println(JSON.stringify(info, null, 2))
      else printSessionInfo(info)
      return
    }

    const profiles = await Promise.all(current.activeProfiles.map(async (profile) => ({
      ...await identity(profile),
      expiration: profile.expiration,
    })))
    if (json) {
      const result = current.kind === "access-set" ? { accessSet: current.name, profiles } : { profiles }
      UI.println(JSON.stringify(result, null, 2))
    } else {
      UI.println(current.kind === "access-set" ? `Access set: ${current.name}` : "Active AWS profiles:")
      for (const profile of profiles) {
        UI.println(`  ${profile.profileName}  ${profile.sessionName} / ${profile.accountName} (${profile.accountId}) / ${profile.roleName} / ${profile.region}`)
      }
    }
  },
})
