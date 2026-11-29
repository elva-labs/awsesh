import { TextAttributes } from "@opentui/core"
import { useRenderer, useTerminalDimensions } from "@opentui/solid"
import { createMemo, createSignal, onMount, Show } from "solid-js"
import type { ProfileBinding, ProfileGroup } from "@awsesh/core"
import { executeAccessSet } from "../../access-sets"
import { useAccessSetPicker } from "../component/access-set-picker"
import { useAwsesh } from "../context/awsesh"
import { useCommand } from "../context/command"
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

export function AccessSetsScreen() {
  const route = useRoute()
  const command = useCommand()
  const keybind = useKeybind()
  const { theme } = useTheme()
  const { profileGroups, profileSets } = useAwsesh()
  const dialog = useDialog()
  const toast = useToast()
  const picker = useAccessSetPicker()
  const renderer = useRenderer()
  const dimensions = useTerminalDimensions()

  const [sets, setSets] = createSignal<ProfileGroup[]>([])
  const [selectedName, setSelectedName] = createSignal<string>()
  const [detailName, setDetailName] = createSignal<string>()
  const [selectedAlias, setSelectedAlias] = createSignal<string>()
  const [status, setStatus] = createSignal("Loading access sets…")
  const [loadError, setLoadError] = createSignal<string>()
  const [busy, setBusy] = createSignal(false)
  const detail = createMemo(() => sets().find(({ name }) => name === detailName()))
  const selectedSet = () => detail() ?? sets().find(({ name }) => name === selectedName())
  const compact = () => dimensions().width < 58

  async function run(action: () => Promise<void>) {
    if (busy()) return
    setBusy(true)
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
  }

  function back() {
    if (busy()) return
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
    profiles: readonly ProfileBinding[],
    current?: string,
  ) {
    return DialogPrompt.show(dialog, current ? "Rename profile alias" : "Name profile alias", {
      value: current,
      placeholder: "e.g. sandbox-read",
      description: () => <text fg={theme.textMuted}>Use this alias with AWS CLI --profile.</text>,
      validate: async (alias) => {
        await profileSets.resolve([...profiles.filter((profile) => profile.alias !== current), { ...binding, alias }])
      },
    })
  }

  async function pickMember(profiles: readonly ProfileBinding[]): Promise<ProfileBinding | undefined> {
    const binding = await picker.pickBinding(undefined, setStatus)
    if (!binding) return
    const alias = await promptAlias(binding, profiles)
    if (alias !== null) return { alias, ...binding }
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
      const alias = await promptAlias(member, set.profiles, member.alias)
      if (alias === null || alias === member.alias) return
      replacement = { ...member, alias }
    } else if (action === "change") {
      const binding = await picker.pickBinding(member, setStatus)
      if (!binding) return
      replacement = { alias: member.alias, ...binding }
    } else {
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

  async function openShell(set: ProfileGroup) {
    await renderer.suspend()
    let code: number
    try {
      process.stderr.write(`Access set: ${set.name}. Choose an AWS profile with --profile <alias>.\n`)
      code = await executeAccessSet(set.name)
    } finally {
      await renderer.resume()
    }
    if (code !== 0) throw new Error(`Scoped shell exited with status ${code}.`)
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
        id: "access-set.shell",
        title: "Open Scoped Shell",
        category,
        keybind: "access_set_open",
        disabled: !set || !available,
        onSelect: () => { if (set && available) void run(() => openShell(set)) },
      },
      {
        id: "access-set.delete",
        title: "Delete Access Set",
        category,
        keybind: "access_set_delete",
        disabled: !set || !available,
        onSelect: () => { if (set && available) void run(() => deleteSet(set)) },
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
    const roleInFooter = member.roleName.length <= Math.floor(dimensions().width / 3)
    return {
      id: member.alias,
      title: member.alias,
      value: member,
      footer: roleInFooter ? member.roleName : undefined,
      subtitle: `${member.accountId}  ·  ${member.sessionName}${roleInFooter ? "" : `  ·  ${member.roleName}`}`,
    }
  }))

  return (
    <Layout
      header={<Header title="Access sets" subtitle={sets().length === 1 ? "1 set" : `${sets().length} sets`} showVersion={!compact()} />}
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
              <KeybindHint keybind={keybind.print("access_set_open")} label="Shell" onClick={() => command.trigger("access-set.shell")} />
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
                <text fg={theme.textMuted}>Group named AWS profiles for use in a scoped shell.</text>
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
            {(set) => <>
              <box paddingLeft={1} paddingRight={1} paddingTop={1} flexShrink={0}>
                <text fg={theme.accent} attributes={TextAttributes.BOLD} wrapMode="none">{set().name}</text>
                <text fg={theme.textMuted}>{memberCount(set().profiles)} · Shell: --profile &lt;alias&gt;</text>
              </box>
              <FilterableList
                items={memberItems()}
                onMove={(item) => setSelectedAlias(item.id)}
                onEmpty={() => setSelectedAlias(undefined)}
                onSelect={(item) => run(() => editMember(set(), item.value))}
                showFilter={false}
              />
            </>}
          </Show>
        </Show>
        <Show when={status()}>
          <box paddingLeft={1} paddingRight={1} flexShrink={0}>
            <text fg={theme.textMuted}>{status()}</text>
          </box>
        </Show>
      </Show>
    </Layout>
  )
}
