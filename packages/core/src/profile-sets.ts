import { optional } from "./native-addon.js"
import { nativeCallback } from "./native-callback.js"
import { decodeSso, ssoEnvironment, ssoRecord, ssoString } from "./native-sso.js"
import type { AwseshOptions, ProfileBinding, ProfileGroup } from "./types.js"

export interface CredentialProcessOutput {
  Version: number
  AccessKeyId: string
  SecretAccessKey: string
  SessionToken: string
  Expiration: string
}

export function createProfileOperations({ configDir, dataDir }: AwseshOptions) {
  function call<T>(operation: string, args: unknown[], callback?: (request: string, payload?: string) => Promise<boolean>) {
    return nativeCallback<T>("nativeProfiles", "profiles", [
      configDir, dataDir, operation, JSON.stringify(args), ssoEnvironment(),
    ], callback)
  }
  return {
    profileSets: {
      resolve: (profiles: readonly ProfileBinding[]) => call<(ProfileBinding & { region: string })[]>("resolve", [profiles]),
      async credentialProcess(binding: string): Promise<CredentialProcessOutput> {
        const decoded: unknown = JSON.parse(Buffer.from(binding, "base64url").toString("utf8"))
        const output = ssoRecord(decodeSso(await call("credentialProcess", [decoded]), "credentialProcess"))
        if (typeof output.Version !== "number") throw new Error("Invalid native credential process response")
        return {
          Version: output.Version,
          AccessKeyId: ssoString(output.AccessKeyId),
          SecretAccessKey: ssoString(output.SecretAccessKey),
          SessionToken: ssoString(output.SessionToken),
          Expiration: ssoString(output.Expiration),
        }
      },
      async withEnvironment<T>(
        profiles: readonly ProfileBinding[],
        options: { credentialCommand: readonly string[]; env?: NodeJS.ProcessEnv },
        run: (environment: NodeJS.ProcessEnv) => Promise<T>,
      ): Promise<T> {
        const result: { value: T }[] = []
        await call("withEnvironment", [profiles, options.credentialCommand, options.env ?? process.env], async (_, payload) => {
          if (payload === undefined) throw new Error("Missing native profile environment")
          result.push({ value: await run(JSON.parse(payload)) })
          return true
        })
        if (!result.length) throw new Error("Missing native profile environment result")
        return result[0].value
      },
    },
    profileGroups: {
      get: (name: string) => optional(call<ProfileGroup | null>("groups.get", [name])),
      list: () => call<ProfileGroup[]>("groups.list", []),
      async save(name: string, profiles: readonly ProfileBinding[]): Promise<void> {
        await call("groups.save", [name, profiles])
      },
      async remove(name: string): Promise<void> {
        await call("groups.remove", [name])
      },
    },
  }
}
