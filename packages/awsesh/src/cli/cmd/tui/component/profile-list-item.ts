import type { Awsesh, ProfileBinding } from "@awsesh/core"
import type { FilterableListItem } from "../ui/filterable-list"

export async function loadAccountNames(accounts: Awsesh["accounts"], sessionNames: Iterable<string>) {
  const entries = await Promise.all([...new Set(sessionNames)].map(async (sessionName) => {
    const cache = await accounts.get(sessionName).catch(() => undefined)
    const names = new Map(cache?.accounts.map(({ accountId, name }) => [accountId, name]))
    return { sessionName, names }
  }))
  return new Map(entries.map(({ sessionName, names }) => [sessionName, names]))
}

export function profileListItem<T extends Pick<ProfileBinding, "alias" | "accountId" | "roleName">>(
  profile: T,
  scope: string,
  accountName?: string,
): FilterableListItem<T> {
  return {
    id: profile.alias,
    title: accountName || `Account ${profile.accountId}`,
    value: profile,
    subtitle: [profile.alias, accountName ? profile.accountId : undefined, profile.roleName, scope].filter(Boolean).join(" · "),
  }
}
