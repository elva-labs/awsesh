import { nativeCallback } from "./native-callback.js"
import type { RoleCredentials } from "./types.js"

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

export namespace Credentials {
  export async function checkNamedProfiles(awsDir: string, targets: ReadonlyMap<string, boolean>): Promise<void> {
    await nativeCallback("nativeCredentials", "credentials", [
      undefined, awsDir, "check", JSON.stringify([Object.fromEntries(targets)]),
    ])
  }

  export async function writeProfiles(
    awsDir: string,
    profiles: readonly NamedProfile[],
    commit: () => Promise<void>,
    targets?: ReadonlyMap<string, boolean>,
  ): Promise<void> {
    await nativeCallback("nativeCredentials", "credentials", [
      undefined, awsDir, "write", JSON.stringify([profiles, targets && Object.fromEntries(targets)]),
    ], async () => { await commit(); return true })
  }

  export async function write({ awsDir, ...profile }: WriteCredentialsOptions): Promise<void> {
    await nativeCallback("nativeCredentials", "credentials", [
      undefined, awsDir, "write", JSON.stringify([[profile], null]),
    ])
  }

  export function removeProfile({ awsDir, profileName }: RemoveProfileOptions): Promise<void> {
    return removeProfiles({ awsDir, profileNames: [profileName] })
  }

  export async function removeProfiles({ awsDir, profileNames }: RemoveProfilesOptions, commit?: () => Promise<void>): Promise<void> {
    await nativeCallback("nativeCredentials", "credentials", [
      undefined, awsDir, "remove", JSON.stringify([[...profileNames]]),
    ], commit && (async () => { await commit(); return true }))
  }

  export function listProfiles(awsDir: string): Promise<string[]> {
    return nativeCallback("nativeCredentials", "credentials", [undefined, awsDir, "list", "[]"])
  }
}
