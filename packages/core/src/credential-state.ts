import { randomUUID } from "node:crypto"
import type { Storage } from "./storage.js"
import type { ActiveCredential, CurrentCredentialSelection, LastSetCredential } from "./types.js"

type TrackedCredential = ActiveCredential & { activationId?: string }
type Selection =
  | { kind: "single"; activationId: string; credential: LastSetCredential }
  | { kind: "access-set"; activationId: string; name: string; setAt: string; profiles: ActiveCredential[] }
  | { kind: "profiles" }

export interface CredentialState {
  active: TrackedCredential[]
  selection: Selection | null
}

export type CredentialActivation =
  | { kind: "single"; credential: LastSetCredential }
  | { kind: "access-set"; name: string; setAt: string }

export function isActive(credential: ActiveCredential, now = Date.now()): boolean {
  return Date.parse(credential.expiration) > now
}

function publicCredential({ activationId, ...credential }: TrackedCredential): ActiveCredential {
  return credential
}

export function listActiveCredentials(state: CredentialState): ActiveCredential[] {
  const now = Date.now()
  return state.active.filter((credential) => isActive(credential, now)).map(publicCredential)
}

export function selectSingle(state: CredentialState, credential: LastSetCredential): CredentialState | undefined {
  const previous = state.active.find((profile) => profile.profileName === credential.profileName
    && profile.accountId === credential.accountId && profile.roleName === credential.roleName
    && profile.sessionName === credential.sessionName && isActive(profile))
  if (!previous) return undefined

  const activationId = randomUUID()
  return {
    active: state.active.map((profile) => profile === previous ? { ...profile, activationId } : profile),
    selection: { kind: "single", activationId, credential },
  }
}

export function activateCredentials(
  state: CredentialState,
  profiles: ActiveCredential[],
  selection: CredentialActivation,
): CredentialState {
  const activationId = randomUUID()
  const names = new Set(profiles.map(({ profileName }) => profileName))
  const active = state.active.filter(({ profileName }) => !names.has(profileName))
  return {
    active: [...active, ...profiles.map((profile) => ({ ...profile, activationId }))],
    selection: selection.kind === "single"
      ? { ...selection, activationId }
      : { ...selection, activationId, profiles },
  }
}

export function currentCredentialSelection(state: CredentialState): CurrentCredentialSelection | undefined {
  const { selection } = state
  if (!selection) return undefined
  if (selection.kind === "profiles") {
    const activeProfiles = listActiveCredentials(state)
    return activeProfiles.length ? { kind: "profiles", activeProfiles } : undefined
  }

  const now = Date.now()
  const activeProfiles = state.active
    .filter((profile) => profile.activationId === selection.activationId && isActive(profile, now))
    .map(publicCredential)
  if (!activeProfiles.length) return undefined
  if (selection.kind === "single") return { kind: "single", credential: selection.credential }
  return { kind: "access-set", name: selection.name, setAt: selection.setAt, profiles: selection.profiles, activeProfiles }
}

export function renameCredentialSession(state: CredentialState, originalName: string, sessionName: string): CredentialState {
  const { selection } = state
  return {
    active: state.active.map((profile) => profile.sessionName === originalName ? { ...profile, sessionName } : profile),
    selection: selection?.kind === "single" && selection.credential.sessionName === originalName
      ? { ...selection, credential: { ...selection.credential, sessionName } }
      : selection,
  }
}

export function createCredentialState(storage: Storage) {
  // Tracking and the current selection commit together; older installs stored a bare array here.
  const key = "credentials/active"
  return {
    async read(): Promise<CredentialState> {
      const stored = await storage.readIfPresent<CredentialState | ActiveCredential[]>(key)
      if (stored && !Array.isArray(stored)) return stored

      const state: CredentialState = { active: stored ?? [], selection: { kind: "profiles" } }
      const lastSet = await storage.read<LastSetCredential>("credentials/last-set")
      // Legacy tracking has no set identity; only a matching live single can be identified.
      return (lastSet && selectSingle(state, lastSet)) ?? state
    },
    write: (state: CredentialState) => storage.writeAtomically(key, state),
  }
}
