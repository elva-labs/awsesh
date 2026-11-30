import { TextAttributes } from "@opentui/core"
import { useTerminalDimensions } from "@opentui/solid"
import { createMemo, createResource, createSignal, onMount, Show } from "solid-js"
import { createWorkflow, type ProfileBinding, type ProfileGroup } from "@awsesh/core"
import { useAccessSetPicker } from "../component/access-set-picker"
import { useAWS } from "../context/aws"
import { useAwsesh } from "../context/awsesh"
import { useCommand } from "../context/command"
import { useCredentials } from "../context/credentials"
import { useKeybind } from "../context/keybind"
import { useRoute } from "../context/route"
import { useTheme } from "../context/theme"
import { DialogConfirm } from "../ui/dialog-confirm"
import { DialogPrompt } from "../ui/dialog-prompt"
import { useDialog } from "../ui/dialog"
import { FilterableList, type FilterableListItem } from "../ui/filterable-list"
import { Footer, Header, KeybindHint, Layout } from "../ui/layout"
import { useToast } from "../ui/toast"

function memberCount(profiles: readonly ProfileBinding[]): string {
  return `${profiles.length} ${profiles.length === 1 ? "profile" : "profiles"}`
}

function suggestedAlias(accountName: string, accountId: string, roleName: string): string {
  // Match the desktop account inspector's “Name profile” action.
  const normalize = (name: string) => (name.match(/[A-Za-z0-9]+/g) ?? []).join("-").toLowerCase()
  const role = (normalize(roleName) || "role").slice(0, 64)
  const account = (normalize(accountName) || accountId).slice(0, 127 - role.length)
  return `${account.replace(/-$/, "")}-${role.replace(/-$/, "")}`
}

export function AccessSetsScreen() {
  const route = useRoute()
  const command = useCommand()
  const keybind = useKeybind()
  const { theme } = useTheme()
  const awsesh = useAwsesh()
  const { accounts, profileGroups, profileSets } = awsesh
  const aws = useAWS()
  const credentials = useCredentials()
  const workflow = createWorkflow(awsesh)
  const dialog = useDialog()
  const toast = useToast()
  const picker = useAccessSetPicker()
  const dimensions = useTerminalDimensions()

  const [sets, setSets] = createSignal<ProfileGroup[]>([])
  const [selectedName, setSelectedName] = createSignal<string>()
  const [detailName, setDetailName] = createSignal<string>()
  const [selectedAlias, setSelectedAlias] = createSignal<string>()
  const [status, setStatus] = createSignal("Loading access sets…")
  const [loadError, setLoadError] = createSignal<string>()
  const [assumeError, setAssumeError] = createSignal<string>()
  const [busy, setBusy] = createSignal(false)
  const detail = createMemo(() => sets().find(({ name }) => name === detailName()))
  const [accountNames] = createResource(detail, async (set) => {
    const sessions = new Set(set.profiles.map(({ sessionName }) => sessionName))
    const entries = await Promise.all([...sessions].map(async (name) => {
      const cache = await accounts.get(name).catch(() => undefined)
      const names = new Map(cache?.accounts.map(({ accountId, name }) => [accountId, name]))
      return { name, names }
    }))
    return new Map(entries.map(({ name, names }) => [name, names]))
  })
  const selectedSet = () => detail() ?? sets().find(({ name }) => name === selectedName())
  const compact = () => dimensions().width < 58

  async function run(action: () => Promise<void>) {
    if (busy()) return
    setBusy(true)
    setAssumeError(undefined)
    try {
      await action()
    } catch (error) {
      toast.error(error)
    } finally {
      setStatus("")
      setBusy(false)
    }
  }

  function load() {
    return run(async () => {
      setStatus("Loading access sets…")
      try {
        const loaded = await profileGroups.list()
        if (!loaded.some(({ name }) => name === detailName())) setDetailName(undefined)
        setSets(loaded)
        setLoadError(undefined)
      } catch (error) {
        setLoadError(error instanceof Error ? error.message : String(error))
      }
    })
  }
  onMount(load)

  function showDetail(name: string) {
    setSelectedName(name)
    setSelectedAlias(undefined)
    setDetailName(name)
    setAssumeError(undefined)
  }

  function back() {
    if (busy()) return
    setAssumeError(undefined)
    if (detail()) setDetailName(undefined)
    else route.navigate({ type: "sso-select" })
  }

  async function save(name: string, profiles: ProfileBinding[]) {
    await profileGroups.save(name, profiles)
    setSets((previous) => [
      ...previous.filter((set) => set.name !== name),
      { name, profiles },
    ].sort((left, right) => left.name.localeCompare(right.name)))
  }

  function promptAlias(
    binding: Omit<ProfileBinding, "alias">,
    accountName: string,
    profiles: readonly ProfileBinding[],
    current?: string,
  ) {
    return DialogPrompt.show(dialog, current ? "Rename profile alias" : "Name profile alias", {
      value: current,
      defaultValue: suggestedAlias(accountName, binding.accountId, binding.roleName),
      description: () => <text fg={theme.textMuted}>Use this alias with AWS CLI --profile.</text>,
      validate: async (alias) => {
        await profileSets.resolve([...profiles.filter((profile) => profile.alias !== current), { ...binding, alias }])
      },
    })
  }

  async function pickMember(profiles: readonly ProfileBinding[]): Promise<ProfileBinding | undefined> {
    const selected = await picker.pickBinding(profiles, undefined, setStatus)
    if (!selected) return
    const alias = await promptAlias(selected.binding, selected.accountName, profiles)
    if (alias !== null) return { alias, ...selected.binding }
  }

  async function checkName(name: string) {
    if (await profileGroups.get(name)) throw new Error(`Access set "${name}" already exists.`)
  }

  async function createSet() {
    const name = await DialogPrompt.show(dialog, "Create access set", {
      placeholder: "e.g. engineering",
      description: () => <text fg={theme.textMuted}>Lowercase letters, digits, hyphens and underscores.</text>,
      validate: checkName,
    })
    if (name === null) return
    const member = await pickMember([])
    if (!member) return
    await checkName(name)
    await save(name, [member])
    showDetail(name)
    toast.show({ variant: "success", message: "Access set created" })
  }

  async function readSet(name: string) {
    const set = await profileGroups.get(name)
    if (!set) throw new Error(`Access set "${name}" no longer exists. Refresh the list.`)
    return set
  }

  async function addMember(set: ProfileGroup) {
    const member = await pickMember(set.profiles)
    if (!member) return
    const current = await readSet(set.name)
    await save(set.name, [...current.profiles, member])
    toast.show({ variant: "success", message: `Added ${member.alias}` })
  }

  async function editMember(set: ProfileGroup, member: ProfileBinding) {
    const action = await picker.select<"rename" | "change" | "remove">("Profile actions", [
      { title: "Rename alias", value: "rename" },
      { title: "Change SSO session, account or role", value: "change" },
      { title: "Remove profile", value: "remove" },
    ])
    if (!action) return

    let replacement: ProfileBinding | undefined
    if (action === "rename") {
      const cache = await accounts.get(member.sessionName)
      const name = cache?.accounts.find(({ accountId }) => accountId === member.accountId)?.name ?? member.accountId
      const alias = await promptAlias(member, name, set.profiles, member.alias)
      if (alias === null || alias === member.alias) return
      replacement = { ...member, alias }
    } else if (action === "change") {
      const selected = await picker.pickBinding(set.profiles, member, setStatus)
      if (!selected) return
      replacement = { alias: member.alias, ...selected.binding }
    }
    await updateMember(set, member, replacement)
  }

  async function updateMember(set: ProfileGroup, member: ProfileBinding, replacement?: ProfileBinding) {
    if (!replacement) {
      if (set.profiles.length === 1) throw new Error("An access set needs at least one profile. Delete the set to remove its only profile.")
      if (!await DialogConfirm.show(dialog, {
        title: "Remove profile",
        message: `Remove "${member.alias}" from "${set.name}"?`,
        confirmLabel: "Remove",
        variant: "danger",
      })) return
    }

    const current = await readSet(set.name)
    const existing = current.profiles.find(({ alias }) => alias === member.alias)
    if (!existing || existing.sessionName !== member.sessionName || existing.accountId !== member.accountId
      || existing.roleName !== member.roleName) {
      throw new Error("This profile has changed. Refresh the set and try again.")
    }
    if (!replacement && current.profiles.length === 1) throw new Error("An access set needs at least one profile.")
    await save(set.name, current.profiles.flatMap((profile) => {
      if (profile.alias !== member.alias) return [profile]
      return replacement ? [replacement] : []
    }))
    toast.show({ variant: "success", message: replacement ? "Profile updated" : "Profile removed" })
  }

  async function deleteSet(set: ProfileGroup) {
    if (!await DialogConfirm.show(dialog, {
      title: "Delete access set",
      message: `Delete "${set.name}" and its ${memberCount(set.profiles)}?`,
      confirmLabel: "Delete",
      variant: "danger",
    })) return
    await profileGroups.remove(set.name)
    setDetailName(undefined)
    setSelectedName(undefined)
    setSets((previous) => previous.filter(({ name }) => name !== set.name))
    toast.show({ variant: "success", message: "Access set deleted" })
  }

  async function assumeSet(set: ProfileGroup) {
    setStatus(`Assuming ${set.name}…`)
    try {
      const active = await workflow.assumeAccessSet(set.name)
      await aws.refreshActiveCredentials()
      const latest = active.toSorted((left, right) => Date.parse(right.expiration) - Date.parse(left.expiration))[0]
      if (latest) {
        credentials.set({ ...latest, region: latest.region ?? "" })
      }
      toast.show({ variant: "success", message: `Assumed access set "${set.name}"` })
    } catch (error) {
      setAssumeError(error instanceof Error ? error.message : String(error))
    }
  }

  command.register(() => {
    const current = detail()
    const set = selectedSet()
    const member = current?.profiles.find(({ alias }) => alias === selectedAlias())
    const available = !busy() && !loadError()
    const category = "Access Sets"
    return [
      {
        id: "access-set.back",
        title: current ? "Back to Access Sets" : "Back to Sessions",
        category,
        keybind: "back",
        disabled: busy(),
        onSelect: back,
      },
      {
        id: "access-set.add",
        title: current ? "Add Profile" : "Create Access Set",
        category,
        keybind: "access_set_add",
        disabled: !available,
        onSelect: () => { if (available) void run(current ? () => addMember(current) : createSet) },
      },
      {
        id: "access-set.edit",
        title: "Profile Actions",
        category,
        keybind: "access_set_edit",
        disabled: !current || !member || !available,
        onSelect: () => { if (current && member && available) void run(() => editMember(current, member)) },
      },
      {
        id: "access-set.assume",
        title: "Assume Access Set",
        category,
        keybind: "access_set_open",
        disabled: !set || !available,
        onSelect: () => { if (set && available) void run(() => assumeSet(set)) },
      },
      {
        id: "access-set.delete",
        title: current ? "Remove Selected Profile" : "Delete Access Set",
        category,
        keybind: "access_set_delete",
        disabled: !available || (current ? !member : !set),
        onSelect: () => {
          if (!available || !set) return
          if (!current) void run(() => deleteSet(set))
          else if (member) void run(() => updateMember(current, member))
        },
      },
      {
        id: "access-set.refresh",
        title: "Refresh Access Sets",
        category,
        keybind: "refresh",
        disabled: busy(),
        onSelect: load,
      },
    ]
  })

  const setItems = createMemo((): FilterableListItem<ProfileGroup>[] => sets().map((set) => ({
    id: set.name,
    title: set.name,
    value: set,
    footer: memberCount(set.profiles),
    subtitle: set.profiles.map(({ alias }) => alias).join("  ·  "),
  })))
  const memberItems = createMemo((): FilterableListItem<ProfileBinding>[] => (detail()?.profiles ?? []).map((member) => {
    const name = accountNames()?.get(member.sessionName)?.get(member.accountId)
    const subtitle = [member.alias]
    if (name) subtitle.push(member.accountId)
    subtitle.push(member.roleName, member.sessionName)
    return {
      id: member.alias,
      title: name || `Account ${member.accountId}`,
      value: member,
      subtitle: subtitle.join(" · "),
    }
  }))

  return (
    <Layout
      header={
        <Show when={detail()} fallback={
          <Header title="Access sets" subtitle={sets().length === 1 ? "1 set" : `${sets().length} sets`} showVersion={!compact()} />
        }>
          {(set) => <Header title={`Access sets - ${set().name}`} subtitle={memberCount(set().profiles)} showVersion={!compact()} />}
        </Show>
      }
      footer={
        <Footer showCredentials={false} right={
          <KeybindHint keybind={keybind.print("command_list")} label="More" onClick={() => command.show()} />
        }>
          <KeybindHint keybind={keybind.print("back")} label="Back" onClick={back} />
          <Show when={!loadError()} fallback={
            <KeybindHint keybind={keybind.print("refresh")} label="Retry" onClick={load} />
          }>
            <Show when={selectedSet() && !compact()}>
              <KeybindHint keybind={keybind.print("select")} label={detail() ? "Actions" : "Details"} onClick={() => {
                const set = selectedSet()
                if (detail()) command.trigger("access-set.edit")
                else if (set && !busy()) showDetail(set.name)
              }} />
            </Show>
            <KeybindHint keybind={keybind.print("access_set_add")} label={detail() ? (compact() ? "Add" : "Add profile") : "Create"} onClick={() => command.trigger("access-set.add")} />
            <Show when={selectedSet() && dimensions().width >= 42}>
              <KeybindHint keybind={keybind.print("access_set_open")} label="Assume" onClick={() => command.trigger("access-set.assume")} />
            </Show>
          </Show>
        </Footer>
      }
    >
      <Show when={!loadError()} fallback={
        <box paddingLeft={1} paddingTop={1} paddingRight={1}>
          <text fg={theme.error}>{loadError()}</text>
        </box>
      }>
        <Show when={!status() || sets().length > 0}>
          <Show when={detail()} fallback={
            <Show when={sets().length > 0} fallback={
              <box paddingLeft={1} paddingTop={1} paddingRight={1} gap={1}>
                <text fg={theme.text} attributes={TextAttributes.BOLD}>No access sets yet</text>
                <text fg={theme.textMuted}>Group named AWS profiles to assume together.</text>
                <KeybindHint keybind={keybind.print("access_set_add")} label="Create your first access set" onClick={() => command.trigger("access-set.add")} />
              </box>
            }>
              <FilterableList
                items={setItems()}
                initialId={selectedName()}
                onMove={(item) => setSelectedName(item.id)}
                onEmpty={() => setSelectedName(undefined)}
                onSelect={(item) => { if (!busy()) showDetail(item.id) }}
                filterPlaceholder="Find an access set…"
                emptyMessage="No access sets match your search."
              />
            </Show>
          }>
            {(set) => (
              <FilterableList
                items={memberItems()}
                onMove={(item) => setSelectedAlias(item.id)}
                onEmpty={() => setSelectedAlias(undefined)}
                onSelect={(item) => run(() => editMember(set(), item.value))}
                filterPlaceholder="Search accounts, profiles or roles…"
                emptyMessage="No profiles match your search."
              />
            )}
          </Show>
        </Show>
        <Show when={status()}>
          <box paddingLeft={1} paddingRight={1} flexShrink={0}>
            <text fg={theme.textMuted}>{status()}</text>
          </box>
        </Show>
        <Show when={assumeError()}>
          <box paddingLeft={1} paddingRight={1} flexShrink={0}>
            <text fg={theme.error} wrapMode="word">{assumeError()}</text>
          </box>
        </Show>
      </Show>
    </Layout>
  )
}
